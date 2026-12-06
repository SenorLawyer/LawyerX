//! ShareX 22.5's look: the colours of its two themes (ShareX.Avalonia/Theming/ShareXTheme.axaml)
//! and the sizes its windows use (ControlStyles.axaml, MainWindow.axaml), so LawyerX's
//! windows can be drawn to the same measurements.

use egui::Color32;

/// The colours of one ShareX theme ("ShareXDark" or "ShareXLight").
// Every colour of the theme is listed, as ShareX defines them; windows not yet ported use the rest.
#[derive(Clone, Copy, Debug)]
pub struct Sx {
    pub dark: bool,
    pub accent: Color32,
    pub accent_end: Color32,
    /// Text and glyphs drawn on an accent fill.
    pub on_accent: Color32,
    pub accent_text: Color32,
    pub accent_border: Color32,
    pub accent_icon: Color32,
    pub link: Color32,
    pub text: Color32,
    pub text_secondary: Color32,
    pub success: Color32,
    pub error: Color32,
    pub bg_main: Color32,
    pub bg_panel: Color32,
    pub bg_popup: Color32,
    pub bg_menu: Color32,
    pub bg_toolbar: Color32,
    pub border: Color32,
    pub control: Color32,
    pub control_hover: Color32,
    pub control_border: Color32,
    pub control_disabled: Color32,
    pub separator: Color32,
    pub overlay_modal: Color32,
    /// The two squares of the transparency checkerboard.
    pub checker: (Color32, Color32),
}

const fn hex(rgb: u32) -> Color32 {
    Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}

impl Sx {
    /// The theme's colours, with the accent chosen in Application settings > Theme.
    pub fn of(dark: bool) -> Self {
        let mut s = Self::base(dark);
        if let Some(p) = crate::accent::current(dark) {
            let c = |x: [u8; 3]| Color32::from_rgb(x[0], x[1], x[2]);
            s.accent = c(p.fill_start);
            s.accent_end = c(p.fill_end);
            s.on_accent = c(p.on_fill);
            s.accent_text = c(p.text);
            s.link = c(p.text);
            s.accent_border = c(p.border);
            s.accent_icon = c(p.accent);
        }
        s
    }

    fn base(dark: bool) -> Self {
        if dark {
            Self {
                dark,
                accent: hex(0x09AAFF),
                accent_end: hex(0x0899E6),
                on_accent: hex(0x111111),
                accent_text: hex(0x0EACFF),
                accent_border: hex(0x09AAFF),
                accent_icon: hex(0x09AAFF),
                link: hex(0x0EACFF),
                text: hex(0xD8DADB),
                text_secondary: hex(0xD8DADB),
                success: hex(0x79B58A),
                error: hex(0xD07C7C),
                bg_main: hex(0x272727),
                bg_panel: hex(0x242424),
                bg_popup: hex(0x2E2E2E),
                bg_menu: hex(0x2B2B2B),
                bg_toolbar: hex(0x222222),
                border: hex(0x1F1F1F),
                control: hex(0x2E2E2E),
                control_hover: hex(0x3A3A3A),
                control_border: hex(0x1F1F1F),
                control_disabled: hex(0x383838),
                separator: hex(0x333333),
                overlay_modal: Color32::from_black_alpha(0x80),
                checker: (hex(0x272727), hex(0x2E2E2E)),
            }
        } else {
            Self {
                dark,
                accent: hex(0x09AAFF),
                accent_end: hex(0x0899E6),
                on_accent: hex(0x111111),
                accent_text: hex(0x0670A8),
                accent_border: hex(0x078DD4),
                accent_icon: hex(0x09AAFF),
                link: hex(0x0670A8),
                text: hex(0x4E4E4E),
                text_secondary: hex(0x4E4E4E),
                success: hex(0x4F8A63),
                error: hex(0xB85F66),
                bg_main: hex(0xF5F5F7),
                bg_panel: hex(0xFDFDFD),
                bg_popup: hex(0xFDFDFD),
                bg_menu: hex(0xF2F2F2),
                bg_toolbar: hex(0xFDFDFD),
                border: hex(0xE5E5E8),
                control: hex(0xF5F5F7),
                control_hover: hex(0xEBEBEF),
                control_border: hex(0xDBDBDF),
                control_disabled: hex(0xAEAEB2),
                separator: hex(0xE3E3E3),
                overlay_modal: Color32::from_black_alpha(0x80),
                checker: (hex(0xFFFFFF), hex(0xEBEBEB)),
            }
        }
    }
}

/// ShareX's default font size, in points.
pub const FONT: f32 = 13.0;
/// The failed-status red used in the task list and the hotkey tips.
pub const FAILED: Color32 = hex(0xC65F5F);
/// The close button's hover and pressed fills.
pub const CLOSE_HOVER: Color32 = hex(0xC42B1C);
pub const CLOSE_PRESSED: Color32 = hex(0xA51D12);

/// Main window title bar.
pub const TITLE_BAR_H: f32 = 38.0;
pub const CAPTION_BUTTON_W: f32 = 46.0;
/// Left navigation (ShareX.Density.Nav.*, default and compact, by the Sidebar spacing).
pub fn nav_min_w() -> f32 { sp(Sidebar, 180.0, 210.0) }
pub fn nav_margin() -> f32 { sp(Sidebar, 4.0, 6.0) }
pub fn nav_button_h() -> f32 { sp(Sidebar, 24.0, 30.0) }
pub fn nav_pad_x() -> f32 { sp(Sidebar, 6.0, 8.0) }
pub fn nav_label_gap() -> f32 { sp(Sidebar, 5.0, 7.0) }
/// Menus (ShareX.Density.Menu.*, by the Menus spacing).
pub fn menu_item_h() -> f32 { sp(Menus, 22.0, 28.0) }
pub fn menu_item_pad_x() -> f32 { sp(Menus, 5.0, 7.0) }
pub fn menu_pad() -> (f32, f32) { (sp(Menus, 2.0, 6.0), 2.0) }
use crate::spacing::{px as sp, Area::{Menus, Sidebar}};
/// Thumbnail cards: 4 px padding, 4 px margin, 6 px corners; the preview 4 px corners.
pub const CARD_PAD: f32 = 4.0;
pub const CARD_MARGIN: f32 = 4.0;
pub const CARD_RADIUS: u8 = 6;
/// Task list rows and header.
pub const TASK_ROW_H: f32 = 22.0;
pub const TASK_HEADER_H: f32 = 24.0;
