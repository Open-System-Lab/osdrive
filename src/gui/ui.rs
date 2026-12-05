//! The window's elements: `.dx` sidebar + `.dx-main` pane, `.crumbs`, list/grid rows —
//! every row is a real `Provider` item; the trail lives in `nav`.
//! Reference: `Skykeep/src/screens/DriveView.tsx` + `styles/app.css`, `styles/kit.css`.

use super::nav::{self, Nav};
use super::theme as t;
use crate::provider::{ItemKind, Provider, RemoteFile};
use crate::store::Store;
use gpui::*;
use std::process::ExitCode;

/// The sidebar's three rows, as `DriveView`'s `frame()`.
const SECTIONS: [&str; 3] = ["iCloud Drive", "Recents", "Recently Deleted"];

/// The trail's first crumb: the provider root, as `iCloud Drive`.
const ROOT_NAME: &str = "iCloud Drive";

pub struct Root {
    section: usize,
    nav: Nav,
    items: Vec<RemoteFile>,
    grid: bool,
    notice: Option<String>,
    focus: FocusHandle,
    provider: Box<dyn Provider>,
    store: Store,
}

impl Root {
    pub fn new(provider: Box<dyn Provider>, store: Store, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        let mut this = Self {
            section: 0,
            nav: Nav::new(ROOT_NAME),
            items: Vec::new(),
            grid: false,
            notice: None,
            focus,
            provider,
            store,
        };
        this.reload();
        this
    }

    /// Reload the list for the folder the trail points at: folders first, then name.
    fn reload(&mut self) {
        let folder = self.nav.folder();
        match self.provider.list(folder.as_ref()) {
            Ok(mut items) => {
                items.sort_by(|a, b| {
                    let (af, bf) = (a.kind == ItemKind::Folder, b.kind == ItemKind::Folder);
                    bf.cmp(&af).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                });
                self.items = items;
                self.notice = None;
            }
            Err(e) => {
                self.items.clear();
                self.notice = Some(e.to_string());
            }
        }
    }

    /// Double-click / Enter: a folder navigates, a file downloads then opens.
    fn activate(&mut self, index: usize) {
        if self.nav.enter(&self.items, index) {
            self.reload();
            return;
        }
        let Some(item) = self.items.get(index).cloned() else { return };
        let store = &self.store;
        let provider = self.provider.as_ref();
        self.notice = nav::open_item(
            &item,
            |id, dest| {
                let dest = dest.display().to_string();
                let job = store.create(crate::store::Kind::Download, &id.0, &dest, item.size)?;
                crate::transfer::run_job(store, provider, &job)
            },
            &mut nav::Desktop,
        )
        .err();
    }

    /// Up / Down / Enter / Escape / Backspace, as `DriveView`'s key handler.
    fn on_key(&mut self, key: &str) -> bool {
        match key {
            "down" => self.nav.step(1, self.items.len()),
            "up" => self.nav.step(-1, self.items.len()),
            "enter" => {
                if let Some(i) = self.nav.selected {
                    self.activate(i);
                }
            }
            // Escape first clears a failure notice, then the selection.
            "escape" => {
                if self.notice.take().is_none() {
                    self.nav.clear();
                }
            }
            "backspace" => {
                self.nav.up();
                self.reload();
            }
            _ => return false,
        }
        true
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

fn badge(item: &RemoteFile, big: bool) -> Div {
    let folder = item.kind == ItemKind::Folder;
    let (w, h) = match (big, folder) {
        (true, true) => (40.0, 32.0),
        (true, false) => (34.0, 42.0),
        (false, true) => (18.0, 14.0),
        (false, false) => (14.0, 17.0),
    };
    div().flex().items_center().justify_center()
        .child(if folder { folder_glyph(w, h) } else { file_glyph(w, h) })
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
            this.nav.clear();
            cx.notify();
        }));
    if active {
        row = row.bg(t::FILL_SELECTED);
    } else {
        row = row.hover(|s| s.bg(t::FILL_HOVER));
    }
    row
}

fn meta_cell(width: f32, text: String) -> Div {
    div().w(px(width)).overflow_hidden().whitespace_nowrap()
        .text_size(px(t::T_11)).text_color(t::TEXT_2)
        .child(text)
}

/// The row's meta cells, quiet as `.drive-meta`.
fn meta_cells(item: &RemoteFile) -> [Div; 3] {
    [
        meta_cell(t::COL_KIND, kind_label(item)),
        meta_cell(t::COL_SIZE, size_label(item)),
        meta_cell(t::COL_DATE, date_label(item)),
    ]
}

/// `.drive-row` in list mode: badge | name | kind | size | date.
/// Click selects, double-click opens (folder in, file out).
fn list_row(index: usize, item: &RemoteFile, selected: bool, cx: &mut Context<Root>) -> Stateful<Div> {
    let mut row = div()
        .id(("row", index))
        .flex().items_center().gap(px(12.)).w_full().h(px(t::H_ROW)).px(px(10.))
        .text_color(t::TEXT).text_size(px(t::T_13))
        .child(badge(item, false))
        .child(
            div().flex_1().min_w(px(0.)).overflow_hidden().whitespace_nowrap()
                .text_color(if selected { t::ACCENT_STRONG } else { t::TEXT })
                .child(item.name.clone()),
        )
        .children(meta_cells(item))
        .on_click(cx.listener(move |this, _, _, cx| {
            // One click selects; a second on the same row inside the window opens.
            if this.nav.click(index, std::time::Instant::now()) {
                this.activate(index);
            }
            cx.notify();
        }));
    if selected {
        // The selection ring: `--fill-selected` under `--accent-ring`.
        row = row.bg(t::FILL_SELECTED).border_1().border_color(t::ACCENT_RING);
    } else {
        row = row.border_b_1().border_color(t::SEPARATOR).hover(|s| s.bg(t::FILL_HOVER));
    }
    row
}

/// `.drive-rows.is-grid` tile: click selects, double-click opens, as the list row.
fn grid_tile(index: usize, item: &RemoteFile, selected: bool, cx: &mut Context<Root>) -> Stateful<Div> {
    let mut tile = div()
        .id(("tile", index))
        .flex().flex_col().items_center().gap(px(8.))
        .w(px(t::GRID_TILE)).pt(px(14.)).pb(px(10.)).px(px(8.))
        .rounded(px(t::R_FIELD))
        .text_color(t::TEXT).text_size(px(t::T_13)).text_center()
        .child(badge(item, true))
        .child(div().w_full().overflow_hidden().text_center().child(item.name.clone()))
        .on_click(cx.listener(move |this, _, _, cx| {
            // One click selects; a second on the same row inside the window opens.
            if this.nav.click(index, std::time::Instant::now()) {
                this.activate(index);
            }
            cx.notify();
        }));
    if selected {
        tile = tile.bg(t::FILL_SELECTED).border_1().border_color(t::ACCENT_RING);
    } else {
        tile = tile.hover(|s| s.bg(t::FILL_HOVER));
    }
    tile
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

/// `.crumbs` + `.pane-title`: the path back above the folder's name, the count under it.
/// Every crumb before the current folder is a button back to that level.
fn pane_title(nav: &Nav, count: usize, cx: &mut Context<Root>) -> Div {
    let last = nav.trail.len() - 1;
    let mut crumbs = div().flex().items_center().gap(px(2.)).ml(px(-4.));
    for (i, crumb) in nav.trail[..last].iter().enumerate() {
        if i > 0 {
            crumbs = crumbs.child(div().px(px(1.)).text_color(t::TEXT_3).child("\u{203a}"));
        }
        let depth = i;
        crumbs = crumbs.child(
            div().id(("crumb", i)).px(px(4.)).rounded(px(5.))
                .text_color(t::TEXT_2).text_size(px(t::T_13))
                .child(crumb.name.clone())
                .hover(|s| s.bg(t::FILL).text_color(t::TEXT))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.nav.go_to(depth);
                    this.reload();
                    cx.notify();
                })),
        );
    }
    div().flex().flex_col().gap(px(1.)).flex_1().min_w(px(0.))
        .child(crumbs)
        .child(
            div().text_size(px(t::T_22)).font_weight(gpui::FontWeight::BOLD)
                .text_color(t::TEXT)
                .child(nav.trail[last].name.clone()),
        )
        .child(div().text_size(px(t::T_13)).text_color(t::TEXT_2).child(format!("{count} items")))
}

/// What the Kind column reads, from the mime type.
fn kind_label(item: &RemoteFile) -> String {
    if item.kind == ItemKind::Folder {
        return "Folder".into();
    }
    match item.mime_type.as_deref().unwrap_or("") {
        "application/pdf" => "PDF Document".into(),
        "text/csv" | "application/vnd.ms-excel"
        | "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet" => "Spreadsheet".into(),
        "text/plain" => "Plain Text".into(),
        m if m.starts_with("image/") => "Image".into(),
        m if m.starts_with("video/") => "Video".into(),
        "" => "Document".into(),
        m => m.to_string(),
    }
}

fn size_label(item: &RemoteFile) -> String {
    match item.size {
        None => String::new(),
        Some(b) if b < 1024 => format!("{b} B"),
        Some(b) if b < 1024 * 1024 => format!("{} KB", b / 1024),
        Some(b) => format!("{:.1} MB", b as f64 / (1024.0 * 1024.0)),
    }
}

fn date_label(item: &RemoteFile) -> String {
    item.modified_at.map(|d| d.format("%b %-d, %Y").to_string()).unwrap_or_default()
}

impl Render for Root {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The pane holds focus so Up/Down/Enter/Escape/Backspace reach `on_key`.
        let focus = self.focus.clone();
        focus.focus(window);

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
            for (i, item) in self.items.iter().enumerate() {
                g = g.child(grid_tile(i, item, self.nav.selected == Some(i), cx));
            }
            g
        } else {
            let mut l = div().flex().flex_col().mt(px(8.));
            l = l.child(list_head());
            for (i, item) in self.items.iter().enumerate() {
                l = l.child(list_row(i, item, self.nav.selected == Some(i), cx));
            }
            l
        };

        // A failed list or open surfaces here, in-window, never a panic.
        let notice = self.notice.clone().map(|msg| {
            div().mt(px(8.)).px(px(10.)).py(px(6.))
                .rounded(px(t::R_FIELD)).bg(t::ACCENT_TINT).border_1().border_color(t::ACCENT_RING)
                .text_size(px(t::T_13)).text_color(t::DANGER)
                .child(msg)
        });
        let empty = (self.items.is_empty() && self.notice.is_none()).then(|| {
            div().mt(px(16.)).text_size(px(t::T_13)).text_color(t::TEXT_3).child("This folder is empty")
        });

        div().size_full().flex().track_focus(&focus)
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                if this.on_key(&ev.keystroke.key) {
                    cx.notify();
                }
            }))
            .bg(t::BG).text_color(t::TEXT).text_size(px(t::T_13))
            .child(side)
            .child(
                div().flex_1().flex().flex_col().min_w(px(0.)).overflow_hidden()
                    .pt(px(t::PANE_TOP)).pr(px(t::PANE_PAD_RIGHT))
                    .pb(px(t::PANE_PAD_BOTTOM)).pl(px(t::PANE_PAD_LEFT))
                    .child(
                        div().flex().items_start().justify_between().gap(px(10.)).mb(px(10.))
                            .child(pane_title(&self.nav, self.items.len(), cx))
                            .child(toolbar(cx, self.grid)),
                    )
                    .children(notice)
                    .child(body)
                    .children(empty),
            )
    }
}

/// Open the window: 1180×760, `--r-window` corners by the compositor.
pub fn open() -> ExitCode {
    let provider = match crate::backends::active(crate::auth::TokenStore::from_opt_file(None)) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("osdrive: {e}");
            eprintln!("osdrive: run `osdrive auth login` first, or pass --token-file/--cred-file");
            return ExitCode::FAILURE;
        }
    };
    let store = match Store::open_default() {
        Ok(s) => s,
        Err(e) => {
            eprintln!("osdrive: {e}");
            return ExitCode::FAILURE;
        }
    };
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
        if cx.open_window(options, move |_window, cx| {
            cx.new(move |cx| Root::new(provider, store, cx))
        })
        .is_err()
        {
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


