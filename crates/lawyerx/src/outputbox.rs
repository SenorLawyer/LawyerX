//! ShareX's OutputBoxWindow (ShareX.HelpersLib/Presentation/OutputBox): read-only monospace
//! text in a 900 x 650 window with Copy all on the left and Close on the right.
//! Spec: docs/port/common-dialogs-spec.md section 3.

use crate::dlgui::{self, Style};
use crate::sx::Sx;
use egui::{pos2, vec2, Id, Key, Rect};

pub const SIZE: (f32, f32) = (900.0, 650.0);
pub const MIN: (f32, f32) = (520.0, 360.0);

pub struct OutputBox {
    pub title: String,
    pub text: String,
    pub scroll_to_end: bool,
    pub closed: bool,
    /// Copy all was pressed: this text goes to the clipboard.
    pub copy: Option<String>,
    opened: bool,
}

impl OutputBox {
    pub fn new(text: impl Into<String>, title: impl Into<String>, scroll_to_end: bool) -> Self {
        Self { title: title.into(), text: text.into(), scroll_to_end, closed: false, copy: None, opened: false }
    }

    pub fn window_title(&self) -> String {
        format!("LawyerX - {}", self.title)
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, dark: bool) {
        let sx = Sx::of(dark);
        let full = ui.max_rect();
        ui.painter().rect_filled(full, 0.0, sx.bg_main);
        let inner = full.shrink(12.0);
        let ctx = ui.ctx().clone();
        let row_y = inner.max.y - 40.0;
        let text = Rect::from_min_max(inner.min, pos2(inner.max.x, row_y - 10.0));
        // OBW.cs:51-61: focused, the caret at the start (or the end), on the first frame.
        let first = !self.opened;
        self.opened = true;
        dlgui::mono_box(ui, &sx, text, Id::NULL.with("ob-text"), &self.text, (10, 10), self.scroll_to_end, first);
        let copy_w = dlgui::button_w(&ctx, "Copy all", 14.0, 96.0);
        let close_w = dlgui::button_w(&ctx, "Close", 14.0, 96.0);
        let copy = dlgui::button(ui, &sx, Rect::from_min_size(pos2(inner.min.x, row_y), vec2(copy_w, 40.0)), Id::NULL.with("ob-copy"), "Copy all", Style::Normal, true).clicked();
        let close = dlgui::button(ui, &sx, Rect::from_min_size(pos2(inner.max.x - close_w, row_y), vec2(close_w, 40.0)), Id::NULL.with("ob-close"), "Close", Style::Primary, true).clicked();
        if copy && !self.text.is_empty() {
            self.copy = Some(self.text.clone());
        }
        // Close is both the default and the cancel button.
        let (enter, escape) = ui.input(|i| (i.key_pressed(Key::Enter), i.key_pressed(Key::Escape)));
        if close || enter || escape {
            self.closed = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy_all_and_close() {
        let ctx = egui::Context::default();
        let mut b = OutputBox::new("line 1\nline 2", "Result", false);
        assert_eq!(b.window_title(), "LawyerX - Result");
        let screen = Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(SIZE.0, SIZE.1)));
        crate::dlgui::frame(&ctx, egui::RawInput { screen_rect: screen, ..Default::default() }, |ui| b.ui(ui, true));
        // Copy all sits at the bottom left.
        let at = pos2(12.0 + 20.0, SIZE.1 - 12.0 - 20.0);
        for events in [vec![egui::Event::PointerMoved(at)], vec![egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() }], vec![egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: false, modifiers: Default::default() }]] {
            crate::dlgui::frame(&ctx, egui::RawInput { screen_rect: screen, events, ..Default::default() }, |ui| b.ui(ui, true));
        }
        assert_eq!(b.copy.as_deref(), Some("line 1\nline 2"));
        assert!(!b.closed);
        let esc = egui::Event::Key { key: Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() };
        crate::dlgui::frame(&ctx, egui::RawInput { screen_rect: screen, events: vec![esc], ..Default::default() }, |ui| b.ui(ui, true));
        assert!(b.closed);
    }
}
