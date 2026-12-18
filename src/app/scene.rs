//! What the main window draws itself rather than with controls: the background, the side
//! menu's footer, the cards behind the settings with their titles and notes, the
//! state card on Home, the cards of This PC, and the bar that offers to apply changes.
//!
//! It lives apart from the app's state, so painting never waits on that. Changing it only
//! marks the part of the window that changed; Windows asks for the paint later.

use std::cell::RefCell;

use deskreplay::paint::{Area, Canvas};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, DT_CALCRECT, DrawTextW, EndPaint, GetDC, HDC, IntersectClipRect, InvalidateRect,
    PAINTSTRUCT, ReleaseDC, SelectClipRgn, SelectObject,
};
use windows::Win32::UI::Controls::DRAWITEMSTRUCT;

use super::look::{self, Fonts, scale};
use super::report::Section;
use super::theme::{self, Theme};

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
pub const HERO: Rect = (X, TOP, W, 148);
pub const SIDE_W: i32 = 196;
pub const SIDE_X: i32 = X + W - 24 - SIDE_W;
const DOT: (i32, i32) = (X + 30, TOP + 36);
const HERO_X: i32 = X + 52;
const HERO_W: i32 = SIDE_X - 20 - HERO_X;
const HERO_TITLE: Rect = (HERO_X, TOP + 18, HERO_W, 36);
/// Two lines, with the hint under them; a problem, which has no hint, takes its room too.
const HERO_DETAIL: Rect = (HERO_X, TOP + 56, HERO_W, 40);
const HERO_PROBLEM: Rect = (HERO_X, TOP + 56, HERO_W, 80);
const HINT: Rect = (HERO_X, TOP + 102, HERO_W, 34);
pub const CLIPS_HEADING: Rect = (X, 244, W, 32);
pub const CLIPS: Rect = (X, 282, W, 334);
pub const LIST: Rect = (X + 1, CLIPS.1 + 1, W - 2, CLIPS.3 - 2);
/// This PC's part that scrolls, under its title.
const SCROLLED: Rect = (X - 8, TOP - 6, W + 36, HEIGHT - TOP + 6);
/// The bar that offers to apply changes, and the side menu's footer.
pub const BAR: Rect = (X, HEIGHT - 60, W, 48);
const MEMORY: Rect = (22, HEIGHT - 84, NAV_W - 36, 20);
/// Above that, when there is a newer version.
pub const UPDATE: Rect = (14, HEIGHT - 130, NAV_W - 28, 34);

/// One setting: a title and a note at the left, its control at the right.
pub struct Row {
    pub top: i32,
    pub title: String,
    pub note: String,
    /// Where the words must stop, before the control.
    pub text_right: i32,
    pub height: i32,
    pub enabled: bool,
    /// The note is something to look at, such as a hotkey that is taken.
    pub warning: bool,
    /// The note is a folder, shortened in the middle when long.
    pub path: bool,
    /// A long note goes over several lines.
    pub wrap: bool,
}

impl Row {
    pub fn new(top: i32, title: &str, note: &str) -> Self {
        Self {
            top,
            title: title.into(),
            note: note.into(),
            text_right: X + W - PAD,
            height: ROW_H,
            enabled: true,
            warning: false,
            path: false,
            wrap: false,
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
}

pub struct Page {
    pub title: &'static str,
    pub cards: Vec<Card>,
    pub footer: Option<Footer>,
    /// Holds settings, so the bar to apply changes shows on it.
    pub settings: bool,
    /// Its cards scroll when they do not all fit.
    pub scrolls: bool,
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
    pub hint: String,
}

pub struct Scene {
    hwnd: HWND,
    dpi: u32,
    fonts: Fonts,
    page: usize,
    pages: Vec<Page>,
    status: Status,
    memory: String,
    dirty: bool,
    clips_empty: bool,
    /// How far This PC is scrolled, and how tall its cards are, in 96-dpi units.
    scroll: i32,
    content: i32,
}

pub const HOME: usize = 0;

impl Scene {
    pub fn new(hwnd: HWND, dpi: u32, fonts: Fonts, pages: Vec<Page>) -> Self {
        Self {
            hwnd,
            dpi,
            fonts,
            page: HOME,
            pages,
            status: Status {
                title: "Starting…".into(),
                ..Status::default()
            },
            memory: String::new(),
            dirty: false,
            clips_empty: true,
            scroll: 0,
            content: 0,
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

    /// The page's cards, moved up by how far the page is scrolled.
    fn moved(&self, (x, y, w, h): Rect) -> Rect {
        (x, y - self.scroll_now(), w, h)
    }

    fn scroll_now(&self) -> i32 {
        let scrolls = self.pages.get(self.page).is_some_and(|p| p.scrolls);
        if scrolls { self.scroll } else { 0 }
    }

    fn shapes(&self, c: &mut Canvas) {
        let t = theme::current();
        c.fill(t.page);
        let Some(page) = self.pages.get(self.page) else {
            return;
        };
        for card in &page.cards {
            self.card_shapes(c, card, &t);
        }
        if page.scrolls {
            // The title stays; the cards pass under it.
            let band = self.area((X - 8, 0, W + 36, TOP - 6));
            c.rounded(band, 0.0, t.page);
            self.scroll_bar(c, &t);
        }
        if self.page == HOME {
            self.home_shapes(c, &t);
        }
        if self.bar_shown() {
            let bar = self.area(BAR);
            c.framed(bar, self.s(6.0), t.card, t.card_border);
        }
    }

    fn scroll_bar(&self, c: &mut Canvas, t: &Theme) {
        let view = HEIGHT - TOP - 16;
        if self.content <= view {
            return;
        }
        let length = (view * view / self.content).max(24);
        let most = self.content - view;
        let top = TOP + (view - length) * self.scroll / most.max(1);
        let a = self.area((X + W + 10, top, 3, length));
        c.rounded(a, a.w / 2.0, t.strong);
    }

    fn card_shapes(&self, c: &mut Canvas, card: &Card, t: &Theme) {
        let area = self.area(self.moved(card.area));
        c.framed(area, self.s(6.0), t.card, t.card_border);
        for row in card.rows.iter().skip(1) {
            let line = self.area(self.moved((X + 1, row.top, W - 2, 1)));
            c.rounded(Area { h: 1.0, ..line }, 0.0, t.divider);
        }
    }

    fn home_shapes(&self, c: &mut Canvas, t: &Theme) {
        let (halo, colour) = match self.status.tone {
            Tone::Recording => (t.red_tint, t.red),
            Tone::Quiet => (t.control, t.text_soft),
            Tone::Problem => (t.caution_tint, t.caution),
        };
        let (cx, cy) = (self.px(DOT.0) as f32, self.px(DOT.1) as f32);
        c.circle(cx, cy, self.s(12.0), halo);
        c.circle(cx, cy, self.s(6.0), colour);
    }

    fn texts(&self, dc: HDC) {
        let (f, t) = (&self.fonts, theme::current());
        let memory = self.rect(MEMORY);
        look::text(dc, f.small, t.text_soft, memory, &self.memory, look::WRAP);
        let Some(page) = self.pages.get(self.page) else {
            return;
        };
        if page.scrolls {
            // The rows' words stop at the title as their cards do.
            let r = self.rect(SCROLLED);
            let _ = unsafe { IntersectClipRect(dc, r.left, r.top, r.right, r.bottom) };
        }
        for card in &page.cards {
            self.card_texts(dc, card, &t);
        }
        let _ = unsafe { SelectClipRgn(dc, None) };
        let title = self.rect((X, 20, W, 44));
        look::text(dc, f.title, t.text, title, page.title, look::LEFT);
        if let Some(footer) = &page.footer {
            let area = self.rect(footer.area);
            look::text(dc, f.small, t.text_soft, area, &footer.text, look::WRAP);
        }
        if self.page == HOME {
            self.home_texts(dc, &t);
        }
        if self.bar_shown() {
            let words = self.rect((BAR.0 + PAD, BAR.1, W / 2, BAR.3));
            let text = "Your changes are not applied yet.";
            look::text(dc, f.body, t.text, words, text, look::LEFT);
        }
    }

    fn card_texts(&self, dc: HDC, card: &Card, t: &Theme) {
        let f = &self.fonts;
        let place = |rect: Rect| self.rect(self.moved(rect));
        if let Some((heading, y)) = &card.heading {
            let area = place((X + 2, *y, W, HEADING_H - 8));
            look::text(dc, f.strong, t.text, area, heading, look::LEFT);
        }
        for row in &card.rows {
            let (title, note) = match row {
                Row { enabled: false, .. } => (t.text_off, t.text_off),
                Row { warning: true, .. } => (t.text, t.caution_text),
                _ => (t.text, t.text_soft),
            };
            let width = row.text_right - (X + PAD);
            if row.note.is_empty() {
                let area = place((X + PAD, row.top, width, row.height));
                look::text(dc, f.body, title, area, &row.title, look::LEFT);
                continue;
            }
            let area = place((X + PAD, row.top + 9, width, 20));
            look::text(dc, f.body, title, area, &row.title, look::LEFT);
            let area = place((X + PAD, row.top + 30, width, row.height - 30 - 8));
            let format = match row {
                Row { path: true, .. } => look::PATH,
                Row { wrap: true, .. } => look::WRAP,
                _ => look::LEFT,
            };
            look::text(dc, f.small, note, area, &row.note, format);
        }
    }

    fn home_texts(&self, dc: HDC, t: &Theme) {
        let (f, st) = (&self.fonts, &self.status);
        let title = if st.tone == Tone::Problem {
            t.caution_text
        } else {
            t.text
        };
        let left = look::LEFT;
        let put = |font, colour, rect, text: &str, format| {
            look::text(dc, font, colour, self.rect(rect), text, format);
        };
        put(f.hero, title, HERO_TITLE, &st.title, left);
        let detail = if st.hint.is_empty() {
            HERO_PROBLEM
        } else {
            HERO_DETAIL
        };
        put(f.body, t.text_soft, detail, &st.detail, look::WRAP);
        put(f.small, t.text_soft, HINT, &st.hint, look::WRAP);
        let heading = (X + 2, CLIPS_HEADING.1, 120, CLIPS_HEADING.3);
        put(f.strong, t.text, heading, "Clips", left);
        if self.clips_empty {
            let (x, y, w, h) = LIST;
            let middle = y + h / 2;
            put(
                f.strong,
                t.text,
                (x, middle - 24, w, 24),
                "No clips yet",
                look::CENTRE,
            );
            let text = "Press Save above, or the save hotkey in any game.";
            put(
                f.small,
                t.text_soft,
                (x, middle + 2, w, 20),
                text,
                look::CENTRE,
            );
        }
    }

    // ---- This PC ----

    /// How tall `text` is in the small font when it may take several lines, in 96-dpi units.
    fn note_height(&self, text: &str, width: i32) -> i32 {
        let mut wide: Vec<u16> = text.encode_utf16().collect();
        let mut rect = RECT {
            right: self.px(width),
            ..Default::default()
        };
        unsafe {
            let dc = GetDC(Some(self.hwnd));
            let old = SelectObject(dc, self.fonts.small.into());
            DrawTextW(dc, &mut wide, &mut rect, look::WRAP | DT_CALCRECT);
            SelectObject(dc, old);
            ReleaseDC(Some(self.hwnd), dc);
        }
        (rect.bottom * 96 / self.dpi.max(1) as i32) + 1
    }

    /// Lays out what was found on the PC as cards; returns them and their height.
    fn report_cards(&self, sections: &[Section]) -> (Vec<Card>, i32) {
        let width = W - 2 * PAD;
        let mut y = TOP;
        let mut cards = Vec::new();
        for section in sections {
            if !cards.is_empty() {
                y += CARD_GAP;
            }
            let heading = Some((section.heading.clone(), y));
            y += HEADING_H;
            let top = y;
            let mut rows = Vec::new();
            for line in &section.lines {
                let mut row = Row::new(y, &line.title, &line.note);
                if !line.note.is_empty() {
                    row.wrap = true;
                    row.height = row
                        .height
                        .max(30 + self.note_height(&line.note, width) + 10);
                }
                y += row.height;
                rows.push(row);
            }
            cards.push(Card {
                heading,
                area: (X, top, W, y - top),
                rows,
            });
        }
        (cards, y - TOP)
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

/// Asks for another paint of `hwnd`, when the scene was in use and so nothing was drawn.
pub fn paint_again_if_busy(hwnd: HWND, drawn: bool) {
    if !drawn && busy() {
        let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
    }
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

/// Lends the window's fonts and dpi, for the parts drawn elsewhere.
pub fn with_fonts<R>(f: impl FnOnce(&Fonts, u32) -> R) -> Option<R> {
    with(|s| f(&s.fonts, s.dpi))
}

/// Draws everything again, after the colours change.
pub fn retheme() {
    with(|s| s.invalidate((0, 0, WIDTH, HEIGHT)));
}

/// Shows what was found on the PC, on page `page`.
pub fn set_report(page: usize, sections: &[Section]) {
    with(|s| {
        let (cards, content) = s.report_cards(sections);
        let Some(target) = s.pages.get_mut(page) else {
            return;
        };
        target.cards = cards;
        s.content = content;
        s.scroll = s.scroll.clamp(0, most_scroll(content));
        if s.page == page {
            s.invalidate(SCROLLED);
        }
    });
}

fn most_scroll(content: i32) -> i32 {
    (content - (HEIGHT - TOP - 16)).max(0)
}

/// Scrolls the page shown by `by` (96-dpi units), when it scrolls; returns whether it does.
pub fn scroll(by: i32) -> bool {
    with(|s| {
        if !s.pages.get(s.page).is_some_and(|p| p.scrolls) {
            return false;
        }
        let to = (s.scroll + by).clamp(0, most_scroll(s.content));
        if to != s.scroll {
            s.scroll = to;
            s.invalidate((X - 8, 0, W + 36, HEIGHT));
        }
        true
    })
    .unwrap_or(false)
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
            s.scroll = 0;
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

/// Changes a row's note, marking it as something to look at when `warning`.
pub fn warn_row(at: At, note: &str, warning: bool) {
    with(|s| {
        let Some(row) = s.row_mut(at) else { return };
        let changed = row.note != note || row.warning != warning;
        row.note = note.to_string();
        row.warning = warning;
        let top = row.top;
        if changed && s.page == at.0 {
            s.invalidate((X, top, W, ROW_H));
        }
    });
}

pub fn set_footer(page: usize, text: &str) {
    with(|s| {
        let Some(footer) = s.pages.get_mut(page).and_then(|p| p.footer.as_mut()) else {
            return;
        };
        if footer.text != text {
            footer.text = text.to_string();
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
