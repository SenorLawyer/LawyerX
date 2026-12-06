//! ShareX's InputBoxWindow (ShareX.HelpersLib/Presentation/InputBox): one text box and OK /
//! Cancel, 520 x 120, only its width resizable, always on top. OK hands back the text; Cancel,
//! Escape or closing hands back nothing. Spec: docs/port/common-dialogs-spec.md section 2.

use crate::dlgui::{self, Style};
use crate::sx::Sx;
use egui::{pos2, vec2, Id, Key, Rect};

pub const SIZE: (f32, f32) = (520.0, 120.0);
pub const MIN_W: f32 = 384.0;
pub const MAX_W: f32 = 1000.0;

pub struct InputBox {
    /// What the caller named the input ("ShareX - {0}" becomes "LawyerX - {0}").
    pub title: String,
    pub text: String,
    pub ok: String,
    pub cancel: String,
    /// `Some(text)` after OK, `Some(None)` after Cancel or closing.
    pub result: Option<Option<String>>,
    opened: bool,
}

impl InputBox {
    /// IBW.cs:47-66: empty button texts fall back to OK and Cancel.
    pub fn new(title: impl Into<String>, text: Option<&str>, ok: Option<&str>, cancel: Option<&str>) -> Self {
        let pick = |s: Option<&str>, d: &str| s.filter(|s| !s.is_empty()).unwrap_or(d).to_string();
        Self { title: title.into(), text: text.unwrap_or_default().to_string(), ok: pick(ok, "OK"), cancel: pick(cancel, "Cancel"), result: None, opened: false }
    }

    pub fn window_title(&self) -> String {
        format!("LawyerX - {}", self.title)
    }

    #[cfg(test)]
    pub fn close(&mut self) {
        if self.result.is_none() {
            self.result = Some(None);
        }
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, dark: bool) {
        let sx = Sx::of(dark);
        let full = ui.max_rect();
        ui.painter().rect_filled(full, 0.0, sx.bg_main);
        let inner = full.shrink(16.0);
        let id = Id::NULL.with("ib-text");
        let field = Rect::from_min_size(inner.min, vec2(inner.width(), 36.0));
        let out = dlgui::text_box(ui, &sx, field, id, &mut self.text);
        if !self.opened {
            // IBW.cs:69-74: focus the box with all of its text selected.
            self.opened = true;
            let mut st = out.state.clone();
            st.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(self.text.chars().count()))));
            st.store(ui.ctx(), id);
            ui.memory_mut(|m| m.request_focus(id));
        }
        let ctx = ui.ctx().clone();
        let ok_w = dlgui::button_w(&ctx, &self.ok, 14.0, 96.0);
        let cancel_w = dlgui::button_w(&ctx, &self.cancel, 14.0, 96.0);
        let y = field.max.y + 12.0;
        let cancel_r = Rect::from_min_size(pos2(inner.max.x - cancel_w, y), vec2(cancel_w, 40.0));
        let ok_r = Rect::from_min_size(pos2(cancel_r.min.x - 7.0 - ok_w, y), vec2(ok_w, 40.0));
        let ok = dlgui::button(ui, &sx, ok_r, Id::NULL.with("ib-ok"), &self.ok, Style::Primary, true).clicked();
        let cancel = dlgui::button(ui, &sx, cancel_r, Id::NULL.with("ib-cancel"), &self.cancel, Style::Normal, true).clicked();
        let (enter, escape) = ui.input(|i| (i.key_pressed(Key::Enter), i.key_pressed(Key::Escape)));
        if ok || enter {
            self.result = Some(Some(self.text.clone()));
        } else if cancel || escape {
            self.result = Some(None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(ctx: &egui::Context, b: &mut InputBox, events: Vec<egui::Event>) {
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(SIZE.0, SIZE.1))), events, ..Default::default() };
        crate::dlgui::frame(ctx, input, |ui| b.ui(ui, true));
    }

    fn key(key: Key) -> egui::Event {
        egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }
    }

    #[test]
    fn defaults_and_title() {
        let b = InputBox::new("Subdomain", Some("i"), Some(""), None);
        assert_eq!((b.ok.as_str(), b.cancel.as_str(), b.text.as_str()), ("OK", "Cancel", "i"));
        assert_eq!(b.window_title(), "LawyerX - Subdomain");
    }

    #[test]
    fn typing_replaces_the_selected_text_and_enter_submits() {
        let ctx = egui::Context::default();
        let mut b = InputBox::new("Name", Some("old"), None, None);
        frame(&ctx, &mut b, vec![]);
        frame(&ctx, &mut b, vec![egui::Event::Text("new".into())]);
        frame(&ctx, &mut b, vec![key(Key::Enter)]);
        assert_eq!(b.result, Some(Some("new".to_string())));
    }

    #[test]
    fn escape_and_closing_give_nothing() {
        let ctx = egui::Context::default();
        let mut b = InputBox::new("Name", None, None, None);
        frame(&ctx, &mut b, vec![]);
        frame(&ctx, &mut b, vec![key(Key::Escape)]);
        assert_eq!(b.result, Some(None));
        let mut b = InputBox::new("Name", None, None, None);
        b.close();
        assert_eq!(b.result, Some(None));
    }
}
