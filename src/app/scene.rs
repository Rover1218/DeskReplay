//! What the main window draws itself rather than with controls: the background, the side
//! menu's name and footer, the white cards behind the settings with their titles and notes,
//! the state card on Home, and the bar that offers to apply changes.
//!
//! It lives apart from the app's state, so painting never waits on that. Changing it only
//! marks the part of the window that changed; Windows asks for the paint later.

use std::cell::RefCell;

use deskreplay::paint::{Area, Canvas};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, HDC, InvalidateRect, PAINTSTRUCT};
use windows::Win32::UI::Controls::DRAWITEMSTRUCT;

use super::look::{self, Fonts, scale};

/// A rectangle in 96-dpi units: left, top, width, height.
pub type Rect = (i32, i32, i32, i32);
/// A settings row: page, card, row.
pub type At = (usize, usize, usize);

pub const WIDTH: i32 = 940;
pub const HEIGHT: i32 = 640;
pub const NAV_W: i32 = 232;
/// The pages' column.
pub const X: i32 = 256;
pub const W: i32 = WIDTH - X - 28;
pub const TOP: i32 = 78;
pub const ROW_H: i32 = 58;
pub const HEADING_H: i32 = 30;
pub const CARD_GAP: i32 = 20;
pub const PAD: i32 = 16;

/// Home: the state card, its button column, and the clips card.
pub const HERO: Rect = (X, TOP, W, 172);
pub const SIDE_W: i32 = 196;
pub const SIDE_X: i32 = X + W - 24 - SIDE_W;
const BAR_W: i32 = SIDE_X - 24 - (X + 24);
const DOT: (i32, i32) = (X + 30, TOP + 38);
const HERO_TITLE: Rect = (X + 52, TOP + 20, BAR_W - 28, 36);
const HERO_DETAIL: Rect = (X + 52, TOP + 56, BAR_W - 28, 20);
const REPLAY: Rect = (X + 24, TOP + 94, BAR_W, 22);
const REPLAY_BAR: Rect = (X + 24, TOP + 122, BAR_W, 6);
const HINT: Rect = (X + 24, TOP + 136, BAR_W, 34);
pub const CLIPS_HEADING: Rect = (X, 268, W, 32);
pub const CLIPS: Rect = (X, 306, W, 310);
pub const LIST: Rect = (X + 1, CLIPS.1 + 1, W - 2, 248);
pub const CLIP_BUTTONS_Y: i32 = CLIPS.1 + CLIPS.3 - 14 - 34;
/// The bar that offers to apply changes, and the side menu's footer.
pub const BAR: Rect = (X, HEIGHT - 60, W, 48);
const MEMORY: Rect = (22, HEIGHT - 104, NAV_W - 36, 40);

/// One setting: a title and a note at the left, its control at the right.
pub struct Row {
    pub top: i32,
    pub title: String,
    pub note: String,
    /// Where the words must stop, before the control.
    pub text_right: i32,
    pub enabled: bool,
    /// A box drawn around a control that has none of its own.
    pub field: Option<Rect>,
    /// The note is a folder, shortened in the middle when long.
    pub path: bool,
}

impl Row {
    pub fn new(top: i32, title: &str, note: &str) -> Self {
        Self {
            top,
            title: title.into(),
            note: note.into(),
            text_right: X + W - PAD,
            enabled: true,
            field: None,
            path: false,
        }
    }
}

/// A white card, with a heading above it and rows in it.
pub struct Card {
    pub heading: Option<(String, i32)>,
    pub area: Rect,
    pub rows: Vec<Row>,
}

/// Words under a page's cards.
pub struct Footer {
    pub area: Rect,
    pub text: String,
    pub warning: bool,
}

pub struct Page {
    pub title: &'static str,
    pub cards: Vec<Card>,
    pub footer: Option<Footer>,
    /// Holds settings, so the bar to apply changes shows on it.
    pub settings: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tone {
    Recording,
    #[default]
    Quiet,
    Problem,
}

/// The state card on Home.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    pub tone: Tone,
    pub title: String,
    pub detail: String,
    /// The words over the bar, at its left and right.
    pub label: String,
    pub amount: String,
    /// How full the bar is, from 0 to 1.
    pub filled: f32,
    pub hint: String,
}

pub struct Scene {
    hwnd: HWND,
    dpi: u32,
    fonts: Fonts,
    /// The app's icon in the side menu, drawn at its size in pixels.
    icon: (u32, Vec<u32>),
    page: usize,
    pages: Vec<Page>,
    status: Status,
    memory: String,
    dirty: bool,
    clips_empty: bool,
}

pub const HOME: usize = 0;

impl Scene {
    pub fn new(hwnd: HWND, dpi: u32, fonts: Fonts, pages: Vec<Page>) -> Self {
        let size = scale(24, dpi) as u32;
        Self {
            hwnd,
            dpi,
            fonts,
            icon: (size, deskreplay::icon::pixels(size, deskreplay::icon::RED)),
            page: HOME,
            pages,
            status: Status {
                title: "Starting…".into(),
                ..Status::default()
            },
            memory: String::new(),
            dirty: false,
            clips_empty: true,
        }
    }

    fn px(&self, value: i32) -> i32 {
        scale(value, self.dpi)
    }

    fn s(&self, value: f32) -> f32 {
        value * self.dpi as f32 / 96.0
    }

    fn rect(&self, (x, y, w, h): Rect) -> RECT {
        RECT {
            left: self.px(x),
            top: self.px(y),
            right: self.px(x + w),
            bottom: self.px(y + h),
        }
    }

    fn area(&self, rect: Rect) -> Area {
        let r = self.rect(rect);
        Area::new(
            r.left as f32,
            r.top as f32,
            (r.right - r.left) as f32,
            (r.bottom - r.top) as f32,
        )
    }

    fn invalidate(&self, rect: Rect) {
        let _ = unsafe { InvalidateRect(Some(self.hwnd), Some(&self.rect(rect)), false) };
    }

    fn bar_shown(&self) -> bool {
        self.dirty && self.pages.get(self.page).is_some_and(|p| p.settings)
    }

    fn row_mut(&mut self, (page, card, row): At) -> Option<&mut Row> {
        self.pages
            .get_mut(page)?
            .cards
            .get_mut(card)?
            .rows
            .get_mut(row)
    }

    // ---- Painting ----

    fn shapes(&self, c: &mut Canvas) {
        c.fill(look::PAGE);
        c.picture(self.px(20), self.px(22), self.icon.0, &self.icon.1);
        let page = &self.pages[self.page];
        for card in &page.cards {
            self.card_shapes(c, card);
        }
        if self.page == HOME {
            self.home_shapes(c);
        }
        if self.bar_shown() {
            c.framed(self.area(BAR), self.s(6.0), look::CARD, look::CARD_BORDER);
        }
    }

    fn line(&self, c: &mut Canvas, (x, y, w): (i32, i32, i32)) {
        let a = self.area((x, y, w, 1));
        c.rounded(Area::new(a.x, a.y, a.w, 1.0), 0.0, look::DIVIDER);
    }

    fn card_shapes(&self, c: &mut Canvas, card: &Card) {
        c.framed(
            self.area(card.area),
            self.s(6.0),
            look::CARD,
            look::CARD_BORDER,
        );
        for row in card.rows.iter().skip(1) {
            self.line(c, (X + PAD, row.top, W - 2 * PAD));
        }
        for field in card.rows.iter().filter_map(|r| r.field) {
            let a = self.area(field);
            c.framed(a, self.s(4.0), look::CARD, look::FIELD_BORDER);
            let inset = self.s(4.0);
            let line = Area::new(a.x + inset, a.y + a.h - 1.0, a.w - 2.0 * inset, 1.0);
            c.rounded(line, 0.0, look::FIELD_LINE);
        }
    }

    fn home_shapes(&self, c: &mut Canvas) {
        let (tint, colour) = match self.status.tone {
            Tone::Recording => (look::RED_TINT, look::RED),
            Tone::Quiet => (look::GREY_TINT, look::GREY),
            Tone::Problem => (look::AMBER_TINT, look::AMBER),
        };
        let (cx, cy) = (self.px(DOT.0) as f32, self.px(DOT.1) as f32);
        c.circle(cx, cy, self.s(12.0), tint);
        c.circle(cx, cy, self.s(6.0), colour);
        let track = self.area(REPLAY_BAR);
        let round = track.h / 2.0;
        c.rounded(track, round, look::TRACK);
        let filled = self.status.filled.clamp(0.0, 1.0);
        if filled > 0.0 {
            let width = (track.w * filled).max(track.h);
            c.rounded(Area { w: width, ..track }, round, colour);
        }
        self.line(c, (X + 1, LIST.1 + LIST.3, W - 2));
    }

    fn texts(&self, dc: HDC) {
        let f = &self.fonts;
        let name = self.rect((52, 20, NAV_W - 64, 30));
        look::text(dc, f.strong, look::TEXT, name, "DeskReplay", look::LEFT);
        let memory = self.rect(MEMORY);
        look::text(
            dc,
            f.small,
            look::TEXT_SOFT,
            memory,
            &self.memory,
            look::WRAP,
        );
        let page = &self.pages[self.page];
        let title = self.rect((X, 20, W, 44));
        look::text(dc, f.title, look::TEXT, title, page.title, look::LEFT);
        for card in &page.cards {
            self.card_texts(dc, card);
        }
        if let Some(footer) = &page.footer {
            let colour = if footer.warning {
                look::AMBER_TEXT
            } else {
                look::TEXT_SOFT
            };
            let area = self.rect(footer.area);
            look::text(dc, f.small, colour, area, &footer.text, look::WRAP);
        }
        if self.page == HOME {
            self.home_texts(dc);
        }
        if self.bar_shown() {
            let words = self.rect((BAR.0 + PAD, BAR.1, W / 2, BAR.3));
            let text = "Your changes are not applied yet.";
            look::text(dc, f.body, look::TEXT, words, text, look::LEFT);
        }
    }

    fn card_texts(&self, dc: HDC, card: &Card) {
        let f = &self.fonts;
        if let Some((heading, y)) = &card.heading {
            let area = self.rect((X + 2, *y, W, HEADING_H - 8));
            look::text(dc, f.strong, look::TEXT, area, heading, look::LEFT);
        }
        for row in &card.rows {
            let (title, note) = if row.enabled {
                (look::TEXT, look::TEXT_SOFT)
            } else {
                (look::TEXT_OFF, look::TEXT_OFF)
            };
            let width = row.text_right - (X + PAD);
            if row.note.is_empty() {
                let area = self.rect((X + PAD, row.top, width, ROW_H));
                look::text(dc, f.body, title, area, &row.title, look::LEFT);
                continue;
            }
            let area = self.rect((X + PAD, row.top + 9, width, 20));
            look::text(dc, f.body, title, area, &row.title, look::LEFT);
            let area = self.rect((X + PAD, row.top + 30, width, 18));
            let format = if row.path { look::PATH } else { look::LEFT };
            look::text(dc, f.small, note, area, &row.note, format);
        }
    }

    fn home_texts(&self, dc: HDC) {
        let (f, st) = (&self.fonts, &self.status);
        let colour = match st.tone {
            Tone::Recording => look::RED,
            Tone::Quiet => look::TEXT,
            Tone::Problem => look::AMBER_TEXT,
        };
        let soft = look::TEXT_SOFT;
        look::text(
            dc,
            f.hero,
            colour,
            self.rect(HERO_TITLE),
            &st.title,
            look::LEFT,
        );
        look::text(
            dc,
            f.body,
            soft,
            self.rect(HERO_DETAIL),
            &st.detail,
            look::LEFT,
        );
        look::text(
            dc,
            f.strong,
            look::TEXT,
            self.rect(REPLAY),
            &st.label,
            look::LEFT,
        );
        look::text(
            dc,
            f.small,
            soft,
            self.rect(REPLAY),
            &st.amount,
            look::RIGHT,
        );
        look::text(dc, f.small, soft, self.rect(HINT), &st.hint, look::WRAP);
        let heading = self.rect((X + 2, CLIPS_HEADING.1, 200, CLIPS_HEADING.3));
        look::text(dc, f.strong, look::TEXT, heading, "Clips", look::LEFT);
        if self.clips_empty {
            let (x, y, w, _) = LIST;
            let title = self.rect((x, y + 90, w, 24));
            look::text(
                dc,
                f.strong,
                look::TEXT,
                title,
                "No clips yet",
                look::CENTRE,
            );
            let note = self.rect((x, y + 116, w, 20));
            let text = "Press the red Save button above, or the save hotkey in any game.";
            look::text(dc, f.small, soft, note, text, look::CENTRE);
        }
    }
}

thread_local! {
    static SCENE: RefCell<Option<Scene>> = const { RefCell::new(None) };
}

/// Puts the window's scene in place, or takes it away (with its fonts) when the window goes.
pub fn install(scene: Option<Scene>) {
    let old = SCENE.with(|cell| cell.replace(scene));
    drop(old);
}

fn with<R>(f: impl FnOnce(&mut Scene) -> R) -> Option<R> {
    SCENE.with(|cell| cell.try_borrow_mut().ok()?.as_mut().map(f))
}

fn busy() -> bool {
    SCENE.with(|cell| cell.try_borrow_mut().is_err())
}

/// For WM_PAINT.
pub fn paint(hwnd: HWND) {
    let mut ps = PAINTSTRUCT::default();
    let dc = unsafe { BeginPaint(hwnd, &mut ps) };
    let area = ps.rcPaint;
    let drawn = with(|scene| {
        look::off_screen(dc, area, |c| scene.shapes(c), |dc| scene.texts(dc));
    });
    let _ = unsafe { EndPaint(hwnd, &ps) };
    if drawn.is_none() && busy() {
        // Changed while being painted: paint again when it is done.
        let _ = unsafe { InvalidateRect(Some(hwnd), Some(&area), false) };
    }
}

/// For WM_DRAWITEM.
pub fn draw_item(item: &DRAWITEMSTRUCT) {
    let drawn = with(|scene| look::draw_button(item, &scene.fonts, scene.dpi));
    if drawn.is_none() && busy() {
        let _ = unsafe { InvalidateRect(Some(item.hwndItem), None, false) };
    }
}

pub fn page() -> usize {
    with(|s| s.page).unwrap_or(HOME)
}

pub fn set_page(page: usize) {
    with(|s| {
        if s.page != page && page < s.pages.len() {
            s.page = page;
            s.invalidate((0, 0, WIDTH, HEIGHT));
        }
    });
}

pub fn set_status(status: Status) {
    with(|s| {
        if s.status != status {
            s.status = status;
            if s.page == HOME {
                s.invalidate(HERO);
            }
        }
    });
}

pub fn set_memory(memory: String) {
    with(|s| {
        if s.memory != memory {
            s.memory = memory;
            s.invalidate(MEMORY);
        }
    });
}

/// Changes a row's note, or whether it looks usable.
pub fn set_row(at: At, note: Option<&str>, enabled: Option<bool>) {
    with(|s| {
        let Some(row) = s.row_mut(at) else { return };
        let mut changed = false;
        if let Some(note) = note.filter(|n| *n != row.note) {
            row.note = note.to_string();
            changed = true;
        }
        if let Some(enabled) = enabled.filter(|e| *e != row.enabled) {
            row.enabled = enabled;
            changed = true;
        }
        let top = row.top;
        if changed && s.page == at.0 {
            s.invalidate((X, top, W, ROW_H));
        }
    });
}

pub fn set_footer(page: usize, text: &str, warning: bool) {
    with(|s| {
        let Some(footer) = s.pages.get_mut(page).and_then(|p| p.footer.as_mut()) else {
            return;
        };
        if footer.text != text || footer.warning != warning {
            footer.text = text.to_string();
            footer.warning = warning;
            let area = footer.area;
            if s.page == page {
                s.invalidate(area);
            }
        }
    });
}

/// Notes whether there are changes to apply; returns whether the bar shows now.
pub fn set_dirty(dirty: bool) -> bool {
    with(|s| {
        if s.dirty != dirty {
            s.dirty = dirty;
            s.invalidate(BAR);
        }
        s.bar_shown()
    })
    .unwrap_or(false)
}

pub fn bar_shown() -> bool {
    with(|s| s.bar_shown()).unwrap_or(false)
}

pub fn set_clips_empty(empty: bool) {
    with(|s| {
        if s.clips_empty != empty {
            s.clips_empty = empty;
            if s.page == HOME {
                s.invalidate(LIST);
            }
        }
    });
}
