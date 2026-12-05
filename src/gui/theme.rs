//! Skykeep's design tokens as named constants, one per CSS variable it mirrors.
//! Values copied from `Skykeep/src/styles/tokens.css` (light appearance); the comment on each
//! constant gives the CSS value it stands for.
//!
//! Colours are `gpui::Rgba` via `gpui::rgb`/`gpui::rgba` (alpha in the low byte, `#rrggbbaa`);
//! sizes are CSS px — Skykeep's `rem` type scale resolves at the engine's 16px default,
//! so `--t-13: 0.8125rem` is 13px.
//!
//! The whole table lives here even where the window draws no constant yet (`FILL_PRESS`,
//! `T_15`, `R_FLOAT`, …): one module, one table.
#![allow(dead_code)]

// `gpui::rgb`/`gpui::rgba` are not const, so the same hex maths here.
const fn rgb(hex: u32) -> gpui::Rgba {
    gpui::Rgba {
        r: ((hex >> 16) & 0xff) as f32 / 255.0,
        g: ((hex >> 8) & 0xff) as f32 / 255.0,
        b: (hex & 0xff) as f32 / 255.0,
        a: 1.0,
    }
}

const fn rgba(hex: u32) -> gpui::Rgba {
    gpui::Rgba {
        r: ((hex >> 24) & 0xff) as f32 / 255.0,
        g: ((hex >> 16) & 0xff) as f32 / 255.0,
        b: ((hex >> 8) & 0xff) as f32 / 255.0,
        a: (hex & 0xff) as f32 / 255.0,
    }
}

// ---- colours ------------------------------------------------------------------------------

/// `--bg: #eef2f7` — the window's own colour.
pub const BG: gpui::Rgba = rgb(0xeef2f7);
/// `--sheet: #ffffff` — a sheet: file glyph faces.
pub const SHEET: gpui::Rgba = rgb(0xffffff);
/// `--text: #151a22` — primary text.
pub const TEXT: gpui::Rgba = rgb(0x151a22);
/// `--text-2: #475161` — secondary text (meta cells, count, crumb resting).
pub const TEXT_2: gpui::Rgba = rgb(0x475161);
/// `--text-3: #556070` — tertiary text (column headings, separators, avatar base).
pub const TEXT_3: gpui::Rgba = rgb(0x556070);
/// `--separator: rgba(21, 26, 34, 0.11)` — hairlines between rows.
pub const SEPARATOR: gpui::Rgba = rgba(0x151a221c);
/// `--accent: #2f9bff` — the sky blue: fills, tints, rings.
pub const ACCENT: gpui::Rgba = rgb(0x2f9bff);
/// `--accent-strong: #0068d6` — accent text and glyphs (4.5:1 on the window).
pub const ACCENT_STRONG: gpui::Rgba = rgb(0x0068d6);
/// `--accent-deep: #0068d6` — a filled control under white text.
pub const ACCENT_DEEP: gpui::Rgba = rgb(0x0068d6);
/// `--accent-fill: var(--accent-deep)` — a selection drawn in the accent.
pub const ACCENT_FILL: gpui::Rgba = ACCENT_DEEP;
/// `--on-accent: #fff` — text on a filled accent.
pub const ON_ACCENT: gpui::Rgba = rgb(0xffffff);
/// `--danger: #c1121f` — the text red.
pub const DANGER: gpui::Rgba = rgb(0xc1121f);
/// `--fill: color-mix(in srgb, var(--text) 7%, transparent)` — a control filled at rest.
pub const FILL: gpui::Rgba = rgba(0x151a2212);
/// `--fill-hover: color-mix(in srgb, var(--text) 6%, transparent)` — a row pointed at.
pub const FILL_HOVER: gpui::Rgba = rgba(0x151a220f);
/// `--fill-press: color-mix(in srgb, var(--text) 12%, transparent)` — under a press.
pub const FILL_PRESS: gpui::Rgba = rgba(0x151a221e);
/// `--fill-selected: color-mix(in srgb, var(--text) 11%, transparent)` — the quiet selection.
pub const FILL_SELECTED: gpui::Rgba = rgba(0x151a221c);
/// `--accent-tint: color-mix(in srgb, var(--accent) 14%, transparent)` — a tinted hold-over.
pub const ACCENT_TINT: gpui::Rgba = rgba(0x2f9bff24);
/// `--accent-ring: color-mix(in srgb, var(--accent) 34%, transparent)` — the selection ring.
pub const ACCENT_RING: gpui::Rgba = rgba(0x2f9bff57);
/// `--tool-bg: color-mix(in srgb, var(--sheet) 90%, transparent)` — a toolbar's capsules.
pub const TOOL_BG: gpui::Rgba = rgba(0xffffffe6);
/// `--veil-edge: rgba(21, 26, 34, 0.08)` — the hairline that parts glass from the window.
pub const VEIL_EDGE: gpui::Rgba = rgba(0x151a2214);
/// `.account-avatar` gradient's lower stop `#556070` (top `#6b7787`): gpui takes no
/// linear gradient here, so the monogram disc is the bottom stop.
pub const AVATAR: gpui::Rgba = rgb(0x556070);

// ---- type (rem at the engine's 16px default) ----------------------------------------------

/// `--t-10: 0.625rem` — 10px.
pub const T_10: f32 = 10.0;
/// `--t-11: 0.6875rem` — 11px: `.drive-meta`.
pub const T_11: f32 = 11.0;
/// `--t-12: 0.75rem` — 12px: the avatar's initials.
pub const T_12: f32 = 12.0;
/// `--t-13: 0.8125rem` — 13px: the interface's own size (body, rows, crumbs, tools).
pub const T_13: f32 = 13.0;
/// `--t-15: 0.9375rem` — 15px.
pub const T_15: f32 = 15.0;
/// `--t-17: 1.0625rem` — 17px.
pub const T_17: f32 = 17.0;
/// `--title-size: var(--t-22)` — a pane's title, `1.375rem` = 22px.
pub const T_22: f32 = 22.0;

// ---- layout --------------------------------------------------------------------------------

/// `--pane-top: 18px` — where every screen's first line sits.
pub const PANE_TOP: f32 = 18.0;
/// `.content { padding: var(--pane-top) 34px 28px … }` — the pane's right padding.
pub const PANE_PAD_RIGHT: f32 = 34.0;
/// `.content { … 28px … }` — the pane's bottom padding.
pub const PANE_PAD_BOTTOM: f32 = 28.0;
/// "The content begins 16px past the sidebar's card" — left gutter beside `.dx-side`.
pub const PANE_PAD_LEFT: f32 = 16.0;
/// `--source-w: 236px` — every app's sidebar width.
pub const SOURCE_W: f32 = 236.0;
/// `--source-pad: 2px 12px 12px` — a source list's inset.
pub const SOURCE_PAD_TOP: f32 = 2.0;
pub const SOURCE_PAD_X: f32 = 12.0;
pub const SOURCE_PAD_BOTTOM: f32 = 12.0;
/// `--h-row: 30px` — a row of a source list.
pub const H_ROW: f32 = 30.0;
/// `--h-control: 28px` — a button, field or pop-up.
pub const H_CONTROL: f32 = 28.0;
/// `--h-tool: 32px` — a toolbar capsule.
pub const H_TOOL: f32 = 32.0;
/// `--h-mini: 24px` — the smallest target (WCAG 2.2 2.5.8).
pub const H_MINI: f32 = 24.0;
/// `.drive-row-hit` grid: `40px minmax(0,1fr) minmax(0,170px) 80px 120px`.
pub const COL_BADGE: f32 = 40.0;
pub const COL_KIND: f32 = 170.0;
pub const COL_SIZE: f32 = 80.0;
pub const COL_DATE: f32 = 120.0;
/// `.drive-rows.is-grid`: `repeat(auto-fill, minmax(112px, 1fr))` — its tile's minimum width.
pub const GRID_TILE: f32 = 112.0;

// ---- radii (concentric: inner = outer − gap) ----------------------------------------------

/// `--r-window: 12px` — windows have 12px corners.
pub const R_WINDOW: f32 = 12.0;
/// `--r-field: 7px` — a field, and a list row's highlight (`.drive-row`).
pub const R_FIELD: f32 = 7.0;
/// `--r-row: 7px` — a row of a list or a sidebar.
pub const R_ROW: f32 = 7.0;
/// `--r-float: 12px` — menus, popovers, toasts.
pub const R_FLOAT: f32 = 12.0;
/// `--r-pill: 999px` — buttons, chips, segments: capsules.
pub const R_PILL: f32 = 999.0;

// ---- line & weight ------------------------------------------------------------------------

/// `--hairline: 1px` — one device pixel, for separators and rims.
pub const HAIRLINE: f32 = 1.0;
/// `--title-weight: 700`.
pub const TITLE_WEIGHT: u16 = 700;
/// `--row-weight: 400`.
pub const ROW_WEIGHT: u16 = 400;
/// `--focus-ring: 2px solid var(--accent-strong)`.
pub const FOCUS_RING: f32 = 2.0;

#[cfg(test)]
mod tests {
    use super::*;

    /// The token table from the PR, kept executable: Skykeep CSS var → constant → value.
    #[test]
    fn tokens_mirror_skykeep_css() {
        assert_eq!(BG, rgb(0xeef2f7)); // --bg: #eef2f7
        assert_eq!(SHEET, rgb(0xffffff)); // --sheet: #fff
        assert_eq!(TEXT, rgb(0x151a22)); // --text: #151a22
        assert_eq!(TEXT_2, rgb(0x475161)); // --text-2: #475161
        assert_eq!(SEPARATOR, rgba(0x151a221c)); // --separator: rgba(21,26,34,.11)
        assert_eq!(ACCENT, rgb(0x2f9bff)); // --accent: #2f9bff
        assert_eq!(ACCENT_DEEP, rgb(0x0068d6)); // --accent-deep: #0068d6
        assert_eq!(ON_ACCENT, rgb(0xffffff)); // --on-accent: #fff
        assert_eq!(DANGER, rgb(0xc1121f)); // --danger: #c1121f
        assert_eq!(FILL_HOVER, rgba(0x151a220f)); // --fill-hover: text 6%
        assert_eq!(FILL_SELECTED, rgba(0x151a221c)); // --fill-selected: text 11%
        assert_eq!(T_13, 13.0); // --t-13: 0.8125rem
        assert_eq!(T_22, 22.0); // --title-size: --t-22: 1.375rem
        assert_eq!(SOURCE_W, 236.0); // --source-w: 236px
        assert_eq!(H_ROW, 30.0); // --h-row: 30px
        assert_eq!(R_ROW, 7.0); // --r-row: 7px
        assert_eq!(HAIRLINE, 1.0); // --hairline: 1px
    }
}
