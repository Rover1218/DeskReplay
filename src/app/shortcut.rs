//! Boxes where a hotkey is chosen: click one, then press the keys.
//!
//! While a box is listening, a low-level keyboard hook on this program's own window thread
//! sees every key before Windows hands it to the program that holds it, so keys already in
//! use elsewhere (such as Alt+F10, which NVIDIA's overlay holds) can be seen and chosen. The
//! hook exists only while a box listens. It is taken away as soon as the chosen keys are let
//! go, or the box or the window loses the focus. Nothing is put into any other program.

use std::cell::RefCell;
use std::collections::HashMap;

use deskreplay::settings::Hotkey;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::InvalidateRect;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT,
    RegisterHotKey, UnregisterHotKey, VIRTUAL_KEY, VK_BACK, VK_CONTROL, VK_DELETE, VK_ESCAPE,
    VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_MENU, VK_RCONTROL, VK_RMENU, VK_RSHIFT, VK_RWIN,
    VK_SHIFT, VK_TAB,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, HC_ACTION, HHOOK, KBDLLHOOKSTRUCT, PostMessageW, SetWindowsHookExW,
    UnhookWindowsHookEx, WH_KEYBOARD_LL, WM_APP, WM_KEYDOWN, WM_SYSKEYDOWN,
};

/// Sent to a box to take the hook away once every key it ate is up.
pub const WM_UNHOOK: u32 = WM_APP + 21;
const PROBE_ID: i32 = 0x7F00;

struct Listening {
    box_: HWND,
    hook: HHOOK,
    keys: Pressed,
}

/// The keys that are down while a box listens.
#[derive(Default)]
struct Pressed {
    /// Already down when listening began, such as the Enter that opened the box. Other
    /// programs saw these go down, so they also get to see them come up.
    before: Vec<u32>,
    /// Pressed since, and kept from other programs, releases too.
    held: Vec<u32>,
    /// The keys are chosen; waiting for them to be let go.
    done: bool,
}

/// What to do with a key while a box listens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Use {
    /// Not for the box: the other programs get it.
    Pass,
    /// Kept for the box, which waits for more.
    Keep,
    Choose(Choice),
    /// The last chosen key came up: the hook can go.
    Finish,
}

impl Pressed {
    fn down(&mut self, key: u32) -> Use {
        if self.held.contains(&key) {
            return Use::Keep;
        }
        if self.done {
            return Use::Pass;
        }
        if self.before.contains(&key) {
            // It repeats while held down; nobody pressed it for the box.
            return Use::Keep;
        }
        let all: Vec<u32> = self.before.iter().chain(&self.held).copied().collect();
        // Windows' own shortcuts, and Tab to leave the box, go on working.
        if any(&all, &WINDOWS_KEYS) || any(&[key], &WINDOWS_KEYS) {
            self.before.push(key);
            return Use::Pass;
        }
        if key == u32::from(VK_TAB.0) {
            return Use::Pass;
        }
        self.held.push(key);
        match choice(&[all, vec![key]].concat(), key) {
            Choice::Wait => Use::Keep,
            chosen => {
                self.done = true;
                Use::Choose(chosen)
            }
        }
    }

    fn up(&mut self, key: u32) -> Use {
        self.before.retain(|k| *k != key);
        let Some(at) = self.held.iter().position(|k| *k == key) else {
            return Use::Pass;
        };
        self.held.remove(at);
        if self.done && self.held.is_empty() {
            Use::Finish
        } else {
            Use::Keep
        }
    }
}

const WINDOWS_KEYS: [VIRTUAL_KEY; 2] = [VK_LWIN, VK_RWIN];

/// The keys down right now, without the mouse's buttons and without the names that stand for
/// both a left and a right key.
fn down_now() -> Vec<u32> {
    let either = [VK_SHIFT, VK_CONTROL, VK_MENU].map(|k| u32::from(k.0));
    (u32::from(VK_BACK.0)..0xFF)
        .filter(|key| !either.contains(key))
        // The top bit, which makes the number negative, says the key is down.
        .filter(|key| unsafe { GetAsyncKeyState(*key as i32) } < 0)
        .collect()
}

thread_local! {
    static KEYS: RefCell<HashMap<isize, Hotkey>> = RefCell::new(HashMap::new());
    static LISTENING: RefCell<Option<Listening>> = const { RefCell::new(None) };
}

fn id(hwnd: HWND) -> isize {
    hwnd.0 as isize
}

pub fn set(hwnd: HWND, key: Hotkey) {
    KEYS.with(|k| k.borrow_mut().insert(id(hwnd), key));
    redraw(hwnd);
}

pub fn get(hwnd: HWND) -> Hotkey {
    KEYS.with(|k| k.borrow().get(&id(hwnd)).copied())
        .unwrap_or(Hotkey::NONE)
}

/// What the box shows: its keys, and whether it is listening for new ones.
pub fn face(hwnd: HWND) -> (Hotkey, bool) {
    let listening = LISTENING.with(|l| {
        l.try_borrow()
            .ok()
            .and_then(|l| l.as_ref().map(|l| l.box_ == hwnd && !l.keys.done))
            .unwrap_or(false)
    });
    (get(hwnd), listening)
}

pub fn forget(hwnd: HWND) {
    if listening_box() == Some(hwnd) {
        stop();
    }
    KEYS.with(|k| k.borrow_mut().remove(&id(hwnd)));
}

fn listening_box() -> Option<HWND> {
    LISTENING.with(|l| l.try_borrow().ok()?.as_ref().map(|l| l.box_))
}

pub fn is_listening() -> bool {
    LISTENING.with(|l| {
        l.try_borrow()
            .map(|l| l.as_ref().is_some_and(|l| !l.keys.done))
            .unwrap_or(true)
    })
}

fn redraw(hwnd: HWND) {
    let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
}

/// Starts listening for a box's new keys; a second click stops. False when Windows does not
/// allow it.
pub fn listen(hwnd: HWND) -> bool {
    let was = listening_box();
    stop();
    if was == Some(hwnd) {
        return true;
    }
    // SAFETY: the hook procedure is a static function of this program; a low-level keyboard
    // hook needs no module, and it is taken away in `stop` or on WM_UNHOOK.
    let hook = match unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(key_hook), None, 0) } {
        Ok(hook) => hook,
        Err(e) => {
            super::system::log(&format!("the keyboard could not be listened to: {e}"));
            return false;
        }
    };
    LISTENING.with(|l| {
        *l.borrow_mut() = Some(Listening {
            box_: hwnd,
            hook,
            keys: Pressed {
                before: down_now(),
                ..Pressed::default()
            },
        })
    });
    redraw(hwnd);
    true
}

/// Stops listening without choosing anything.
pub fn stop() {
    let Some(l) = LISTENING.with(|l| l.try_borrow_mut().ok()?.take()) else {
        return;
    };
    let _ = unsafe { UnhookWindowsHookEx(l.hook) };
    redraw(l.box_);
}

/// For WM_UNHOOK: the chosen keys have been let go.
pub fn on_unhook(hwnd: HWND) {
    if listening_box() == Some(hwnd) {
        stop();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Choice {
    /// A modifier: wait for more.
    Wait,
    Cancel,
    Chosen(Hotkey),
}

fn any(held: &[u32], keys: &[VIRTUAL_KEY]) -> bool {
    keys.iter().any(|k| held.contains(&u32::from(k.0)))
}

/// What pressing `key` means while `held` (which includes it) are down.
fn choice(held: &[u32], key: u32) -> Choice {
    let ctrl = any(held, &[VK_CONTROL, VK_LCONTROL, VK_RCONTROL]);
    let shift = any(held, &[VK_SHIFT, VK_LSHIFT, VK_RSHIFT]);
    let alt = any(held, &[VK_MENU, VK_LMENU, VK_RMENU]);
    let modifiers = [
        VK_CONTROL,
        VK_LCONTROL,
        VK_RCONTROL,
        VK_SHIFT,
        VK_LSHIFT,
        VK_RSHIFT,
        VK_MENU,
        VK_LMENU,
        VK_RMENU,
    ];
    let plain = !(ctrl || shift || alt);
    let is = |k: VIRTUAL_KEY| key == u32::from(k.0);
    if modifiers.iter().any(|m| is(*m)) {
        return Choice::Wait;
    }
    if plain && is(VK_ESCAPE) {
        return Choice::Cancel;
    }
    if plain && (is(VK_BACK) || is(VK_DELETE)) {
        return Choice::Chosen(Hotkey::NONE);
    }
    Choice::Chosen(Hotkey {
        ctrl,
        shift,
        alt,
        key: key as u16,
    })
}

/// Sees every key while a box listens. Returning 1 keeps a key from every other program.
unsafe extern "system" fn key_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // SAFETY: for a low-level keyboard hook with HC_ACTION, lparam points at a
        // KBDLLHOOKSTRUCT valid for the duration of this call.
        let key = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) }.vkCode;
        let down = matches!(wparam.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
        if on_key(key, down) {
            return LRESULT(1);
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

/// Returns whether the key was for the box.
fn on_key(key: u32, down: bool) -> bool {
    let Some((box_, what)) = LISTENING.with(|l| {
        let mut l = l.try_borrow_mut().ok()?;
        let l = l.as_mut()?;
        let what = if down {
            l.keys.down(key)
        } else {
            l.keys.up(key)
        };
        Some((l.box_, what))
    }) else {
        return false;
    };
    match what {
        Use::Pass => return false,
        Use::Choose(Choice::Chosen(key)) => {
            set(box_, key);
            super::ui::tell_changed(box_);
        }
        Use::Choose(_) => redraw(box_),
        // Not taken away from inside itself: the box does it once this returns.
        Use::Finish => {
            let _ = unsafe { PostMessageW(Some(box_), WM_UNHOOK, WPARAM(0), LPARAM(0)) };
        }
        Use::Keep => {}
    }
    true
}

/// The modifiers of `key` as RegisterHotKey wants them.
pub fn modifiers(key: Hotkey) -> HOT_KEY_MODIFIERS {
    [
        (key.ctrl, MOD_CONTROL),
        (key.shift, MOD_SHIFT),
        (key.alt, MOD_ALT),
    ]
    .into_iter()
    .filter(|(on, _)| *on)
    .fold(MOD_NOREPEAT, |all, (_, flag)| all | flag)
}

/// Whether Windows would let this program have `key` now: false when another program holds
/// it. The key is let go again right away.
pub fn is_free(key: Hotkey) -> bool {
    unsafe {
        let free = RegisterHotKey(None, PROBE_ID, modifiers(key), u32::from(key.key)).is_ok();
        if free {
            let _ = UnregisterHotKey(None, PROBE_ID);
        }
        free
    }
}

/// NVIDIA's overlay uses these unless they are changed in the NVIDIA app.
fn nvidia_uses(key: Hotkey) -> bool {
    const F1: u16 = 0x70;
    let alt = key.alt && !key.ctrl && !key.shift;
    let alt_shift = key.alt && key.shift && !key.ctrl;
    (alt && matches!(key.key, 0x5A | 0x52 | F1 | 0x71 | 0x72 | 0x78 | 0x79))
        || (alt_shift && key.key == 0x79)
}

/// Why a chosen key does not work.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// A letter or digit alone would stop working everywhere else.
    Alone,
    /// Another hotkey of this app already uses it.
    Twice,
    TakenByNvidia,
    Taken,
}

/// What is wrong with `key`, when the hotkeys in `before` come first. `has_it` tells whether
/// this app holds the key or could; `nvidia` whether the PC has an NVIDIA chip.
pub fn trouble(key: Hotkey, before: &[Hotkey], has_it: bool, nvidia: bool) -> Option<Trouble> {
    if !key.is_set() {
        None
    } else if !key.is_usable() {
        Some(Trouble::Alone)
    } else if before.contains(&key) {
        Some(Trouble::Twice)
    } else if has_it {
        None
    } else if nvidia && nvidia_uses(key) {
        Some(Trouble::TakenByNvidia)
    } else {
        Some(Trouble::Taken)
    }
}

/// Short enough for the line under the hotkey's name.
pub fn note(key: Hotkey, trouble: Trouble) -> String {
    let keys = key.text();
    match trouble {
        Trouble::Alone => format!("{keys} needs Ctrl, Shift or Alt with it."),
        Trouble::Twice => format!("{keys} is already used above."),
        Trouble::TakenByNvidia => format!("{keys} is taken, probably by NVIDIA's overlay."),
        Trouble::Taken => format!("{keys} is taken by another program."),
    }
}

/// What to do about a taken key, for the words under the hotkeys.
pub fn advice(key: Hotkey, trouble: Trouble) -> Option<String> {
    let keys = key.text();
    match trouble {
        Trouble::Alone | Trouble::Twice => None,
        Trouble::TakenByNvidia => Some(format!(
            "Windows gives a key to the program that took it first. To use {keys} here, change \
             or remove it in the shortcuts of NVIDIA's overlay (Alt+Z opens it); DeskReplay then \
             takes it by itself. Or click the box and press other keys."
        )),
        Trouble::Taken => Some(format!(
            "Windows gives a key to the program that took it first. To use {keys} here, change \
             it in that program or close it; DeskReplay then takes it by itself. Or click the \
             box and press other keys."
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALT: u32 = 0xA4;
    const CTRL: u32 = 0xA2;
    const SHIFT: u32 = 0xA0;
    const WIN: u32 = 0x5B;
    const F10: u32 = 0x79;

    #[test]
    fn alt_f10_is_chosen_as_pressed() {
        assert_eq!(choice(&[ALT], ALT), Choice::Wait, "a modifier alone waits");
        let key = Hotkey {
            ctrl: false,
            shift: false,
            alt: true,
            key: F10 as u16,
        };
        assert_eq!(choice(&[ALT, F10], F10), Choice::Chosen(key));
        assert_eq!(key.text(), "Alt+F10");
    }

    #[test]
    fn several_modifiers_are_kept() {
        let chosen = choice(&[CTRL, SHIFT, F10], F10);
        assert_eq!(chosen, Choice::Chosen(Hotkey::ctrl_shift(F10 as u16)));
    }

    #[test]
    fn escape_cancels_and_backspace_clears() {
        assert_eq!(choice(&[0x1B], 0x1B), Choice::Cancel);
        assert_eq!(choice(&[0x08], 0x08), Choice::Chosen(Hotkey::NONE));
        assert_eq!(choice(&[0x2E], 0x2E), Choice::Chosen(Hotkey::NONE));
        // With a modifier, Delete is an ordinary key.
        assert!(matches!(choice(&[CTRL, 0x2E], 0x2E), Choice::Chosen(k) if k.ctrl));
    }

    const ALT_F10: Hotkey = Hotkey {
        ctrl: false,
        shift: false,
        alt: true,
        key: F10 as u16,
    };

    #[test]
    fn the_chosen_keys_are_kept_until_they_come_up_and_then_the_hook_goes() {
        let mut keys = Pressed::default();
        assert_eq!(keys.down(ALT), Use::Keep);
        assert_eq!(keys.down(F10), Use::Choose(Choice::Chosen(ALT_F10)));
        assert_eq!(keys.down(F10), Use::Keep, "it repeats while held");
        assert_eq!(keys.down(0x41), Use::Pass, "a later key is not the box's");
        assert_eq!(keys.up(0x41), Use::Pass);
        assert_eq!(keys.up(F10), Use::Keep);
        assert_eq!(keys.up(ALT), Use::Finish);
    }

    #[test]
    fn a_key_held_before_is_not_chosen_but_a_modifier_held_before_counts() {
        let enter = 0x0D;
        let mut keys = Pressed {
            before: vec![enter, ALT],
            ..Pressed::default()
        };
        assert_eq!(keys.down(enter), Use::Keep, "Enter only repeats");
        assert_eq!(keys.up(enter), Use::Pass, "others saw it go down");
        assert_eq!(keys.down(F10), Use::Choose(Choice::Chosen(ALT_F10)));
        assert_eq!(keys.up(F10), Use::Finish);
    }

    #[test]
    fn windows_shortcuts_and_tab_still_work_while_listening() {
        let mut keys = Pressed::default();
        assert_eq!(keys.down(WIN), Use::Pass);
        assert_eq!(keys.down(0x44), Use::Pass, "Win+D");
        assert_eq!(keys.up(0x44), Use::Pass);
        assert_eq!(keys.up(WIN), Use::Pass);
        assert_eq!(keys.down(0x09), Use::Pass, "Tab leaves the box");
        assert!(!keys.done);
    }

    #[test]
    fn a_taken_key_names_nvidia_only_for_its_own_keys() {
        let other = Hotkey::ctrl_shift(0x41);
        let taken = |key, nvidia| trouble(key, &[], false, nvidia);
        assert_eq!(taken(ALT_F10, true), Some(Trouble::TakenByNvidia));
        assert_eq!(taken(ALT_F10, false), Some(Trouble::Taken));
        assert_eq!(taken(other, true), Some(Trouble::Taken));
        assert!(note(ALT_F10, Trouble::TakenByNvidia).contains("Alt+F10"));
        assert!(advice(ALT_F10, Trouble::TakenByNvidia).is_some_and(|a| a.contains("NVIDIA")));
    }

    #[test]
    fn a_key_this_app_has_or_no_key_is_no_trouble() {
        assert_eq!(trouble(ALT_F10, &[], true, true), None);
        assert_eq!(trouble(Hotkey::NONE, &[Hotkey::NONE], false, true), None);
    }

    #[test]
    fn a_letter_alone_or_a_key_used_twice_is_trouble() {
        let letter = Hotkey {
            key: 0x41,
            ..Hotkey::NONE
        };
        assert_eq!(trouble(letter, &[], true, false), Some(Trouble::Alone));
        assert_eq!(
            trouble(ALT_F10, &[ALT_F10], true, false),
            Some(Trouble::Twice)
        );
        assert_eq!(advice(letter, Trouble::Alone), None);
    }
}
