//! The window's elements: `.dx` sidebar + `.dx-main` pane, `.crumbs`, list/grid rows.
//! Reference: `Skykeep/src/screens/DriveView.tsx` + `styles/app.css`, `styles/kit.css`.

use super::theme as t;
use gpui::*;
use std::process::ExitCode;

/// One listing row. Static sample: this card styles the shell; wiring it to a `Provider`
/// is a later card (`ponytail:` no live data, no scroll, no row actions yet).
pub struct Item {
    pub name: &'static str,
    pub folder: bool,
    pub kind: &'static str,
    pub size: &'static str,
    pub date: &'static str,
}

/// Folders first, as `.drive-rows` shows them.
pub const ITEMS: &[Item] = &[
    Item { name: "Documents", folder: true, kind: "Folder", size: "", date: "Feb 18, 2026" },
    Item { name: "Photos", folder: true, kind: "Folder", size: "", date: "Jan 30, 2026" },
    Item { name: "Projects", folder: true, kind: "Folder", size: "", date: "Mar 2, 2026" },
    Item { name: "brand-guide.pdf", folder: false, kind: "PDF Document", size: "2.4 MB", date: "Mar 4, 2026" },
    Item { name: "budget.csv", folder: false, kind: "Spreadsheet", size: "48 KB", date: "Mar 3, 2026" },
    Item { name: "notes.txt", folder: false, kind: "Plain Text", size: "11 KB", date: "Mar 1, 2026" },
];

/// The sidebar's three rows, as `DriveView`'s `frame()`.
const SECTIONS: [&str; 3] = ["iCloud Drive", "Recents", "Recently Deleted"];

/// The trail: `iCloud Drive` › `Projects` — the folder open is the title (`.pane-title`),
/// the path back sits small above it (`.crumbs`).
const TRAIL: [&str; 2] = ["iCloud Drive", "Projects"];

pub struct Root {
    section: usize,
    selected: Option<usize>,
    grid: bool,
}

impl Root {
    pub fn new() -> Self {
        Self { section: 0, selected: None, grid: false }
    }
}

// ---- glyphs: a folder reads blue, a file a white sheet, as Finder's do ---------------------

fn folder_glyph(w: f32, h: f32) -> Div {
    div().relative().w(px(w)).h(px(h)).children([
        div().absolute().top(px(0.)).left(px(0.))
            .w(px(w * 0.45)).h(px(h * 0.28)).rounded(px(3.)).bg(t::ACCENT_STRONG),
        div().absolute().left(px(0.)).bottom(px(0.))
            .w(px(w)).h(px(h * 0.78)).rounded(px(3.)).bg(t::ACCENT_STRONG),
    ])
}

fn file_glyph(w: f32, h: f32) -> Div {
    div().relative().w(px(w)).h(px(h)).children([
        div().absolute().left(px(0.)).top(px(0.)).w(px(w)).h(px(h))
            .rounded(px(2.)).bg(t::SHEET).border_1().border_color(t::SEPARATOR),
        div().absolute().left(px(3.)).top(px(5.)).w(px(w - 6.)).h(px(1.)).bg(t::TEXT_3),
        div().absolute().left(px(3.)).top(px(9.)).w(px(w - 6.)).h(px(1.)).bg(t::TEXT_3),
    ])
}

fn badge(item: &Item, big: bool) -> Div {
    let (w, h) = match (big, item.folder) {
        (true, true) => (40.0, 32.0),
        (true, false) => (34.0, 42.0),
        (false, true) => (18.0, 14.0),
        (false, false) => (14.0, 17.0),
    };
    div().flex().items_center().justify_center()
        .child(if item.folder { folder_glyph(w, h) } else { file_glyph(w, h) })
}

// ---- sidebar glyphs (16px, accent-strong, as `.dx-glyph`) ---------------------------------

fn glyph_cloud() -> Div {
    div().relative().w(px(16.)).h(px(16.)).children([
        div().absolute().left(px(0.)).top(px(6.)).w(px(9.)).h(px(9.)).rounded_full().bg(t::ACCENT_STRONG),
        div().absolute().left(px(5.)).top(px(2.)).w(px(8.)).h(px(8.)).rounded_full().bg(t::ACCENT_STRONG),
        div().absolute().left(px(7.)).top(px(6.)).w(px(9.)).h(px(9.)).rounded_full().bg(t::ACCENT_STRONG),
        div().absolute().left(px(1.)).top(px(9.)).w(px(14.)).h(px(6.)).rounded_full().bg(t::ACCENT_STRONG),
    ])
}

fn glyph_clock() -> Div {
    div().relative().w(px(16.)).h(px(16.)).children([
        div().absolute().left(px(1.)).top(px(1.)).w(px(14.)).h(px(14.))
            .rounded_full().border_1().border_color(t::ACCENT_STRONG),
        div().absolute().left(px(7.5)).top(px(4.)).w(px(1.)).h(px(4.)).bg(t::ACCENT_STRONG),
        div().absolute().left(px(7.5)).top(px(7.5)).w(px(4.)).h(px(1.)).bg(t::ACCENT_STRONG),
    ])
}

fn glyph_trash() -> Div {
    div().relative().w(px(16.)).h(px(16.)).children([
        div().absolute().left(px(6.)).top(px(0.)).w(px(4.)).h(px(2.)).rounded(px(1.)).bg(t::ACCENT_STRONG),
        div().absolute().left(px(1.)).top(px(2.)).w(px(14.)).h(px(2.)).rounded_full().bg(t::ACCENT_STRONG),
        div().absolute().left(px(3.)).top(px(5.)).w(px(10.)).h(px(9.)).rounded(px(2.)).bg(t::ACCENT_STRONG),
    ])
}

fn section_glyph(i: usize) -> Div {
    match i {
        0 => glyph_cloud(),
        1 => glyph_clock(),
        _ => glyph_trash(),
    }
}

// ---- rows ---------------------------------------------------------------------------------

/// `.source-row`: h `--h-row`, radius `--r-row`, hover `--fill-hover`, current `--fill-selected`.
fn source_row(section: usize, active: bool, cx: &mut Context<Root>) -> Stateful<Div> {
    let mut row = div()
        .id(("source", section))
        .flex().items_center().gap(px(8.)).w_full().h(px(t::H_ROW)).px(px(8.))
        .rounded(px(t::R_ROW))
        .text_color(t::TEXT).text_size(px(t::T_13))
        .child(section_glyph(section))
        .child(div().flex_1().overflow_hidden().whitespace_nowrap().child(SECTIONS[section]))
        .on_click(cx.listener(move |this, _, _, cx| {
            this.section = section;
            this.selected = None;
            cx.notify();
        }));
    if active {
        row = row.bg(t::FILL_SELECTED);
    } else {
        row = row.hover(|s| s.bg(t::FILL_HOVER));
    }
    row
}

fn meta_cell(width: f32, text: &'static str, selected: bool) -> Div {
    div().w(px(width)).overflow_hidden().whitespace_nowrap()
        .text_size(px(t::T_11))
        .text_color(if selected { t::ON_ACCENT } else { t::TEXT_2 })
        .child(text)
}

/// `.drive-row` in list mode: badge | name | kind | size | date; hairline under, inset 10px.
fn list_row(index: usize, item: &Item, selected: bool, cx: &mut Context<Root>) -> Div {
    let hit = div()
        .id(("row", index))
        .flex().items_center().gap(px(12.)).w_full().px(px(10.)).py(px(8.))
        .text_size(px(t::T_13))
        .text_color(if selected { t::ON_ACCENT } else { t::TEXT })
        .child(badge(item, false))
        .child(div().flex_1().overflow_hidden().whitespace_nowrap().child(item.name))
        .child(meta_cell(t::COL_KIND, item.kind, selected))
        .child(meta_cell(t::COL_SIZE, item.size, selected))
        .child(meta_cell(t::COL_DATE, item.date, selected))
        .on_click(cx.listener(move |this, _, _, cx| {
            this.selected = Some(index);
            cx.notify();
        }));
    // `.drive-row`: radius `--r-field`, hover `--fill-hover`, selected `--accent-fill` with
    // white words; the hairline is drawn apart from the row, inset from its rounded ends.
    let body = if selected {
        hit.bg(t::ACCENT_FILL)
    } else {
        hit.hover(|s| s.bg(t::FILL_HOVER))
    };
    div().flex().flex_col().w_full().rounded(px(t::R_FIELD))
        .child(body)
        .child(div().mx(px(10.)).h(px(t::HAIRLINE)).bg(t::SEPARATOR))
}

/// `.drive-rows.is-grid`: a big mark over its name, centred; quiet hover and selection.
fn grid_tile(index: usize, item: &Item, selected: bool, cx: &mut Context<Root>) -> Stateful<Div> {
    let tile = div()
        .id(("tile", index))
        .flex().flex_col().items_center().gap(px(8.))
        .w(px(t::GRID_TILE)).pt(px(14.)).pb(px(10.)).px(px(8.))
        .rounded(px(t::R_FIELD))
        .text_color(t::TEXT).text_size(px(t::T_13)).text_center()
        .child(badge(item, true))
        .child(div().w_full().overflow_hidden().text_center().child(item.name))
        .on_click(cx.listener(move |this, _, _, cx| {
            this.selected = Some(index);
            cx.notify();
        }));
    if selected {
        tile.bg(t::FILL_SELECTED)
    } else {
        tile.hover(|s| s.bg(t::FILL_HOVER))
    }
}

/// `.crumbs` + `.pane-title`: the path back above the folder's name, the count under it.
fn pane_title(section: usize) -> Div {
    let mut title = div().flex().flex_col().gap(px(1.)).flex_1().min_w(px(0.));
    if section == 0 {
        let mut crumbs = div().flex().items_center().gap(px(2.)).ml(px(-4.));
        for (i, name) in TRAIL[..TRAIL.len() - 1].iter().enumerate() {
            if i > 0 {
                crumbs = crumbs.child(div().px(px(1.)).text_color(t::TEXT_3).child("\u{203a}"));
            }
            crumbs = crumbs.child(
                div().id(("crumb", i)).px(px(4.)).rounded(px(5.))
                    .text_color(t::TEXT_2).text_size(px(t::T_13))
                    .child(*name)
                    .hover(|s| s.bg(t::FILL).text_color(t::TEXT)),
            );
        }
        title = title.child(crumbs).child(
            div().text_size(px(t::T_22)).font_weight(gpui::FontWeight::BOLD)
                .text_color(t::TEXT)
                .child(TRAIL[TRAIL.len() - 1]),
        );
    } else {
        title = title.child(
            div().text_size(px(t::T_22)).font_weight(gpui::FontWeight::BOLD)
                .text_color(t::TEXT)
                .child(SECTIONS[section]),
        );
    }
    title.child(div().text_size(px(t::T_13)).text_color(t::TEXT_2)
        .child(format!("{} items", ITEMS.len())))
}

/// `.drive-tools`: list/grid segments in a toolbar capsule (`.toolbar-group.segmented`).
fn toolbar(cx: &mut Context<Root>, grid: bool) -> Div {
    let mut group = div().flex().items_center().h(px(t::H_TOOL)).px(px(2.))
        .rounded(px(t::R_PILL)).bg(t::TOOL_BG).border_1().border_color(t::VEIL_EDGE);
    for (label, on) in [("List", !grid), ("Grid", grid)] {
        let want = label == "Grid";
        let mut seg = div().id(label)
            .flex().items_center().justify_center()
            .h(px(t::H_CONTROL)).px(px(12.)).rounded(px(t::R_PILL))
            .text_color(t::TEXT).text_size(px(t::T_13))
            .child(label)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.grid = want;
                cx.notify();
            }));
        if on {
            seg = seg.bg(t::FILL_SELECTED);
        } else {
            seg = seg.hover(|s| s.bg(t::FILL));
        }
        group = group.child(seg);
    }
    group
}

/// `.drive-head`: the column headings, quiet, hairline under.
fn list_head() -> Div {
    div().flex().items_center().gap(px(12.)).w_full().px(px(10.)).py(px(4.))
        .border_b_1().border_color(t::SEPARATOR)
        .text_size(px(t::T_13)).text_color(t::TEXT_3)
        .child(div().w(px(t::COL_BADGE)))
        .child(div().flex_1().overflow_hidden().whitespace_nowrap()
            .text_color(t::TEXT_2).font_weight(gpui::FontWeight::SEMIBOLD)
            .child("Name \u{2304}"))
        .child(div().w(px(t::COL_KIND)).child("Kind"))
        .child(div().w(px(t::COL_SIZE)).child("Size"))
        .child(div().w(px(t::COL_DATE)).child("Date Modified"))
}

/// `.sidebar-account` at the foot: monogram and how fresh Drive is (`.app-foot`).
fn account_foot() -> Div {
    div().flex().flex_col().gap(px(2.)).w_full().child(
        div().flex().items_center().gap(px(9.)).w_full().min_h(px(44.)).px(px(8.))
            .rounded(px(t::R_ROW))
            .hover(|s| s.bg(t::FILL_HOVER))
            .child(div().flex().items_center().justify_center()
                .w(px(30.)).h(px(30.)).rounded_full().bg(t::AVATAR)
                .text_color(t::ON_ACCENT).text_size(px(t::T_12))
                .font_weight(gpui::FontWeight::BOLD)
                .child("OS"))
            .child(div().flex().flex_col().min_w(px(0.))
                .child(div().overflow_hidden().whitespace_nowrap()
                    .text_size(px(t::T_13)).text_color(t::TEXT)
                    .child("iCloud Account"))
                .child(div().text_size(px(t::T_11)).text_color(t::TEXT_2)
                    .child("Drive updated just now"))),
    )
}

impl Render for Root {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // `.dx-side`: the source list, account at its foot.
        let mut side = div().flex().flex_col().gap(px(1.))
            .w(px(t::SOURCE_W)).min_h(px(0.)).overflow_hidden()
            .pt(px(t::SOURCE_PAD_TOP)).px(px(t::SOURCE_PAD_X)).pb(px(t::SOURCE_PAD_BOTTOM));
        for i in 0..SECTIONS.len() {
            side = side.child(source_row(i, self.section == i, cx));
        }
        side = side.child(div().flex_grow()).child(account_foot());

        // `.drive-rows` (list) or `.drive-rows.is-grid`, folders first either way.
        let body = if self.grid {
            let mut g = div().flex().flex_row().flex_wrap().gap(px(8.)).mt(px(8.));
            for (i, item) in ITEMS.iter().enumerate() {
                g = g.child(grid_tile(i, item, self.selected == Some(i), cx));
            }
            g
        } else {
            let mut l = div().flex().flex_col().mt(px(8.));
            l = l.child(list_head());
            for (i, item) in ITEMS.iter().enumerate() {
                l = l.child(list_row(i, item, self.selected == Some(i), cx));
            }
            l
        };

        div().size_full().flex()
            .bg(t::BG).text_color(t::TEXT).text_size(px(t::T_13))
            .child(side)
            .child(
                div().flex_1().flex().flex_col().min_w(px(0.)).overflow_hidden()
                    .pt(px(t::PANE_TOP)).pr(px(t::PANE_PAD_RIGHT))
                    .pb(px(t::PANE_PAD_BOTTOM)).pl(px(t::PANE_PAD_LEFT))
                    .child(
                        div().flex().items_start().justify_between().gap(px(10.)).mb(px(10.))
                            .child(pane_title(self.section))
                            .child(toolbar(cx, self.grid)),
                    )
                    .child(body),
            )
    }
}

/// Open the window: 1180×760, `--r-window` corners by the compositor.
pub fn open() -> ExitCode {
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds {
            origin: point(px(0.), px(0.)),
            size: size(px(1180.), px(760.)),
        })),
        ..WindowOptions::default()
    };
    let failed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag = std::sync::Arc::clone(&failed);
    Application::new().run(move |cx: &mut App| {
        if cx.open_window(options, |_window, cx| cx.new(|_| Root::new())).is_err() {
            eprintln!("osdrive: could not open a window: no Vulkan renderer or compositor connection");
            eprintln!("osdrive: a Wayland/X11 session with a Vulkan driver is required for the GUI.");
            flag.store(true, std::sync::atomic::Ordering::SeqCst);
        }
    });
    if failed.load(std::sync::atomic::Ordering::SeqCst) {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}
