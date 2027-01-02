// Layout tokens: every spacing and size used by the views lives here; colors live in theme.json.
use std::sync::atomic::{AtomicBool, Ordering};
use windows_reactor::CornerRadius;

static SQUARE: AtomicBool = AtomicBool::new(false);

pub fn set_square(square: bool) {
    SQUARE.store(square, Ordering::Relaxed);
}

pub fn square() -> bool {
    SQUARE.load(Ordering::Relaxed)
}

pub fn radius(base: f64) -> CornerRadius {
    CornerRadius::uniform(if square() { 0.0 } else { base })
}

// a tab rounds only its top corners
pub fn top_radius(base: f64) -> CornerRadius {
    let base = if square() { 0.0 } else { base };
    CornerRadius::new(base, base, 0.0, 0.0)
}

pub const FRAME_WIDTH: f64 = 2.0;
pub const STACK_GAP: f64 = 8.0;
pub const ROW_GAP: f64 = 6.0;
pub const TIGHT_GAP: f64 = 2.0;
pub const COLUMN_GAP: f64 = 12.0;
pub const ROW_TRAILING: f64 = 16.0;
pub const TILE_CELL_WIDTH: f64 = 260.0;
pub const GRID_CELL_WIDTH: f64 = 140.0;
pub const SIZE_WIDTH: f64 = 90.0;
pub const MODIFIED_WIDTH: f64 = 170.0;
pub const CONTENT_MARGIN: f64 = 12.0;
// Inner horizontal padding WinUI gives a button; header labels cancel it to line up with row values.
pub const BUTTON_INSET: f64 = 11.0;
pub const ICON_WIDTH: f64 = 28.0;
pub const DETAILS_LINES: i32 = 6;
pub const PREVIEW_LINES: i32 = 14;
pub const CHECK_WIDTH: f64 = 32.0;
pub const PREVIEW_HEIGHT: f64 = 160.0;
pub const MIN_LIST_WIDTH: f64 = 200.0;
pub const DEFAULT_LIST_WIDTH: f64 = 800.0;
pub const SIDEBAR_DEFAULT_WIDTH: f64 = 220.0;
pub const SIDEBAR_MIN_WIDTH: f64 = 160.0;
pub const SIDEBAR_MAX_WIDTH: f64 = 400.0;
pub const SPLITTER_WIDTH: f64 = 6.0;
pub const SCROLL_ALLOWANCE: f64 = 12.0;
pub const WINDOW_MARGIN: f64 = 8.0;
pub const CONTENT_RADIUS: f64 = 8.0;
pub const GROUP_GAP: f64 = 12.0;
pub const MIN_COLUMN_WIDTH: f64 = 60.0;
pub const MAX_COLUMN_WIDTH: f64 = 300.0;
pub const HANDLE_WIDTH: f64 = 1.0;
pub const HANDLE_INSET: f64 = 6.0;
pub const HANDLE_HIT_WIDTH: f64 = 10.0;
pub const CARD_MARGIN: f64 = 4.0;
pub const CARD_RADIUS: f64 = 6.0;
pub const PANE_WIDTH: f64 = 300.0;
pub const FILTER_WIDTH: f64 = 220.0;
pub const FILTER_COMPACT_WIDTH: f64 = 140.0;
pub const BAR_GAP: f64 = 2.0;
pub const MENU_WIDTH: f64 = 240.0;
pub const MENU_PADDING: f64 = 4.0;
pub const MENU_RADIUS: f64 = 8.0;
pub const MENU_ITEM_HEIGHT: f64 = 36.0;
pub const MENU_DIM: f64 = 0.01;
pub const MENU_SEPARATOR_HEIGHT: f64 = 9.0;
pub const NARROW_BAR_BELOW: f64 = 760.0;
pub const BIN_LOCATION_WIDTH: f64 = 160.0;
pub const DIALOG_WIDTH: f64 = 360.0;
pub const DIALOG_WIDE: f64 = 520.0;
pub const DIALOG_LIST_HEIGHT: f64 = 240.0;
pub const DIALOG_PADDING: f64 = 20.0;
pub const DIALOG_GAP: f64 = 12.0;
pub const DIALOG_DIM: f64 = 0.7;
pub const DIALOG_LINES: i32 = 6;
pub const DIALOG_FOCUS_DELAY_MS: u64 = 120;
pub const DIVIDER: f64 = 1.0;
pub const ACCENT_BAR_WIDTH: f64 = 3.0;
pub const ACCENT_BAR_HEIGHT: f64 = 16.0;
pub const MENU_ANCHOR_Y: f64 = 200.0;
pub const CARD_PADDING: f64 = 8.0;
pub const COMPACT_BELOW: f64 = 560.0;
pub const AUTO_HIDE_PANE_BELOW: f64 = 1000.0;
pub const ICON_SIZE: f64 = 20.0;
pub const ICON_TINT_OPACITY: f64 = 0.28;
pub const ICON_SIZE_SMALL: f64 = 12.0;
pub const ICON_DISABLED_OPACITY: f64 = 0.35;
pub const BAR_DIVIDER_HEIGHT: f64 = 20.0;
pub const BAR_BUTTON_HEIGHT: f64 = 36.0;
pub const TAB_MAX_WIDTH: f64 = 220.0;
pub const FONT_BODY: f64 = 14.0;
pub const FONT_CAPTION: f64 = 12.0;
pub const FONT_TITLE: f64 = 16.0;
pub const FOOTER_GAP: f64 = 6.0;
pub const TAB_CLOSE_SIZE: f64 = 24.0;
pub const TAB_CLOSE_INSET: f64 = 4.0;
pub const TAB_CLOSE_SPACE: f64 = TAB_CLOSE_SIZE + TAB_CLOSE_INSET;
pub const TOGGLE_SIZE: f64 = 24.0;
pub const TOGGLE_INSET: f64 = 6.0;
pub const MENU_CLICK_GUARD: std::time::Duration = std::time::Duration::from_millis(250);
pub const TYPE_AHEAD_WINDOW: std::time::Duration = std::time::Duration::from_millis(900);
pub const PINS_KEY: usize = 10_001;
pub const PIN_PADDING: f64 = 6.0;
pub const PIN_INDENT_TRIM: f64 = 5.0;
pub const PIN_ITEM_INSET: f64 = 16.0;
pub const DEVICES_KEY: usize = 20_000;
pub const DEVICES_HEADER_KEY: usize = 10_003;
pub const DEVICES_RULE_OPACITY: f64 = 0.3;
pub const DEVICES_HEADER_GAP: f64 = 10.0;
pub const DRIVE_RESCAN_DELAY_MS: u64 = 1500;
pub const DRAG_POLL: std::time::Duration = std::time::Duration::from_millis(8);
pub const DRAG_SOURCE_OPACITY: f64 = 0.4;
pub const DRAG_REFRESH_DELAY_MS: u64 = 800;
pub const TITLE_BAR_HEIGHT: f64 = 42.0;
pub const CAPTION_BUTTONS_WIDTH: f64 = 140.0;
pub const ROW_INSET: f64 = 4.0;
pub const DROP_EDGE: f64 = 0.3;
pub const OWN_DROP_WINDOW: std::time::Duration = std::time::Duration::from_millis(1500);
pub const THUMB_GRID_SIZE: f64 = 64.0;
pub const THUMB_TILE_SIZE: f64 = 32.0;
pub const BUTTON_CONTENT_INSET: f64 = 24.0;
pub const GRID_ICON_SIZE: f64 = 48.0;
pub const PLACE_TILE: f64 = 44.0;
pub const PLACES_KEY: usize = 5000;
// the window may not exist yet on the first messages
pub const SHELL_ATTEMPTS: u8 = 20;
