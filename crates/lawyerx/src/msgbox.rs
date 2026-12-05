//! ShareX's MessageBox (ShareX.Avalonia/Controls/MessageBox.axaml): a 480 px window as tall as
//! its content, the icon in a 48 px tile beside the selectable message, and a footer with an
//! optional check box ("Don't remind me again") and the buttons, right aligned.
//! Spec: docs/port/common-dialogs-spec.md section 1.

use crate::dlgui::{self, Style};
use crate::sx::{self, Sx};
use crate::theme;
use egui::{pos2, vec2, Color32, Id, Key, Rect};

/// The window's width, and the most its message area grows before it scrolls (MB.axaml:5, 15).
pub const WIDTH: f32 = 480.0;
pub const MAX_BODY_H: f32 = 420.0;
/// The footer: 12 + 36 px buttons + 12, under a 1 px line.
pub const FOOTER_H: f32 = 1.0 + 12.0 + 36.0 + 12.0;

/// ShareX's MessageBoxButtons, the sets LawyerX asks with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Buttons {
    Ok,
    YesNoCancel,
    YesNo,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    None,
    Error,
    Question,
    Warning,
    Information,
}

/// ShareX's DialogResult.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Ok,
    Cancel,
    Yes,
    No,
}

impl Buttons {
    /// MB.cs:352-388.
    pub fn list(self) -> &'static [(Answer, &'static str)] {
        use Answer as A;
        match self {
            Buttons::Ok => &[(A::Ok, "OK")],
            Buttons::YesNoCancel => &[(A::Yes, "Yes"), (A::No, "No"), (A::Cancel, "Cancel")],
            Buttons::YesNo => &[(A::Yes, "Yes"), (A::No, "No")],
        }
    }

    /// What closing the window (X, Alt+F4, Escape) answers; `None` means it cannot be closed
    /// that way (MB.cs:390-396, 404-419).
    pub fn cancel(self) -> Option<Answer> {
        match self {
            Buttons::Ok => Some(Answer::Ok),
            Buttons::YesNoCancel => Some(Answer::Cancel),
            Buttons::YesNo => None,
        }
    }
}

pub struct MsgBox {
    pub text: String,
    pub caption: String,
    pub buttons: Buttons,
    pub icon: Icon,
    /// Index of the default button (MessageBoxDefaultButton), clamped to the buttons there are.
    pub default: usize,
    /// The check box under the message, and whether it is ticked.
    pub check: Option<(String, bool)>,
    pub result: Option<Answer>,
    focus: usize,
    /// Tab was used: the focused button shows its ring.
    keyboard: bool,
}

impl MsgBox {
    pub fn new(text: impl Into<String>, caption: impl Into<String>, buttons: Buttons, icon: Icon) -> Self {
        Self { text: text.into(), caption: caption.into(), buttons, icon, default: 0, check: None, result: None, focus: 0, keyboard: false }
    }

    pub fn with_check(mut self, text: impl Into<String>) -> Self {
        self.check = Some((text.into(), false));
        self
    }

    pub fn checked(&self) -> bool {
        self.check.as_ref().is_some_and(|c| c.1)
    }

    /// The window was asked to close without a button: true if it may (and then it answers the
    /// cancel result), false to keep it open.
    pub fn try_close(&mut self) -> bool {
        if self.result.is_some() {
            return true;
        }
        match self.buttons.cancel() {
            Some(a) => {
                self.result = Some(a);
                true
            }
            None => false,
        }
    }

    /// The window's height for this message (SizeToContent="Height").
    pub fn height(&self, ctx: &egui::Context) -> f32 {
        self.body_h(ctx).min(MAX_BODY_H) + FOOTER_H
    }

    fn text_w(&self) -> f32 {
        WIDTH - 22.0 - 22.0 - if self.icon == Icon::None { 0.0 } else { 48.0 + 16.0 }
    }

    fn body_h(&self, ctx: &egui::Context) -> f32 {
        let text_h = dlgui::wrapped_h(ctx, &self.text, &theme::ui(14.0), self.text_w());
        let icon_h = if self.icon == Icon::None { 0.0 } else { 48.0 };
        22.0 + text_h.max(icon_h) + 20.0
    }

    fn icon_of(&self, sx: &Sx) -> Option<(&'static str, Color32)> {
        // MB.cs:309-333.
        match self.icon {
            Icon::None => None,
            Icon::Error => Some(("circle-x", Color32::from_rgb(0xEF, 0x44, 0x44))),
            Icon::Question => Some(("help", sx.accent_icon)),
            Icon::Warning => Some(("warning", Color32::from_rgb(0xF5, 0x9E, 0x0B))),
            Icon::Information => Some(("info", sx.accent_icon)),
        }
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, dark: bool) {
        let sx = Sx::of(dark);
        let full = ui.max_rect();
        let p = ui.painter().clone();
        p.rect_filled(full, 0.0, sx.bg_main);
        let ctx = ui.ctx().clone();

        // Message area, scrolling past 420 px.
        let body = Rect::from_min_max(full.min, pos2(full.max.x, full.max.y - FOOTER_H));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(body));
        child.set_clip_rect(body);
        let content_h = self.body_h(&ctx);
        let icon = self.icon_of(&sx);
        let text_w = self.text_w();
        let text = self.text.clone();
        egui::ScrollArea::vertical().id_salt("mb-scroll").auto_shrink([false, false]).show(&mut child, |ui| {
            let (r, _) = ui.allocate_exact_size(vec2(body.width(), content_h), egui::Sense::hover());
            let mut x = r.min.x + 22.0;
            if let Some((key, ink)) = icon {
                let tile = Rect::from_min_size(pos2(x, r.min.y + 22.0), vec2(48.0, 48.0));
                dlgui::icon_tile(ui.painter(), tile, 8, sx.bg_panel, key, 24.0, ink);
                x = tile.max.x + 16.0;
            }
            // Vertically centred in the row (the icon sits at its top).
            let row_h = content_h - 42.0;
            let text_h = dlgui::wrapped_h(ui.ctx(), &text, &theme::ui(14.0), text_w);
            let at = pos2(x, r.min.y + 22.0 + (row_h - text_h) / 2.0);
            let mut tc = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_size(at, vec2(text_w, text_h + 2.0))));
            let mut shown: &str = &text;
            egui::TextEdit::multiline(&mut shown)
                .id(Id::NULL.with("mb-text"))
                .font(theme::ui(14.0))
                .text_color(sx.text)
                .frame(egui::Frame::NONE)
                .margin(egui::Margin::ZERO)
                .desired_width(text_w)
                .desired_rows(1)
                .show(&mut tc);
        });

        // Footer.
        let foot = Rect::from_min_max(pos2(full.min.x, full.max.y - FOOTER_H), full.max);
        p.rect_filled(foot, 0.0, sx.bg_toolbar);
        p.hline(foot.x_range(), foot.min.y + 0.5, egui::Stroke::new(1.0, sx.border));
        let list = self.buttons.list();
        let font = theme::ui(sx::FONT);
        let widths: Vec<f32> = list.iter().map(|(_, l)| dlgui::button_w(&ctx, l, 10.0, 88.0)).collect();
        let total: f32 = widths.iter().sum::<f32>() + 8.0 * (list.len() as f32 - 1.0);
        let y = foot.min.y + 1.0 + 12.0;
        let mut x = foot.max.x - 14.0 - total;
        let mut clicked = None;
        for (i, ((answer, label), w)) in list.iter().zip(&widths).enumerate() {
            let rect = Rect::from_min_size(pos2(x, y), vec2(*w, 36.0));
            let style = if i == self.default { Style::Primary } else { Style::Normal };
            if dlgui::button(ui, &sx, rect, Id::NULL.with(("mb-btn", i)), label, style, true).clicked() {
                clicked = Some(*answer);
            }
            if self.keyboard && i == self.focus {
                p.rect_stroke(rect.expand(2.0), egui::CornerRadius::same(6), egui::Stroke::new(2.0, sx.text), egui::StrokeKind::Inside);
            }
            x += w + 8.0;
        }
        let check_w = foot.width() - 14.0 - 8.0 - total - 12.0 - 14.0;
        if let Some((label, on)) = self.check.as_mut() {
            dlgui::check_box(ui, &sx, pos2(foot.min.x + 14.0 + 8.0, y + 18.0), check_w, label, on, true);
        }
        let _ = font;

        // Keys: Tab moves between buttons; Enter and Space press the focused one; Escape is
        // the cancel button; Alt+first letter presses a button (MB.cs:339-350).
        let (tab, back, enter, escape, alt_keys) = ui.input(|i| {
            let alt: Vec<Key> = if i.modifiers.alt { i.events.iter().filter_map(|e| if let egui::Event::Key { key, pressed: true, .. } = e { Some(*key) } else { None }).collect() } else { Vec::new() };
            (i.key_pressed(Key::Tab) && !i.modifiers.shift, i.key_pressed(Key::Tab) && i.modifiers.shift, i.key_pressed(Key::Enter) || i.key_pressed(Key::Space), i.key_pressed(Key::Escape), alt)
        });
        if tab || back {
            // Tab walks the buttons, never into the (read-only) message.
            ui.memory_mut(|m| m.surrender_focus(Id::NULL.with("mb-text")));
            self.keyboard = true;
            let n = list.len();
            self.focus = if tab { (self.focus + 1) % n } else { (self.focus + n - 1) % n };
        }
        if clicked.is_none() && enter {
            clicked = Some(list[self.focus].0);
        }
        for k in alt_keys {
            let name = k.name().to_ascii_lowercase();
            if let Some((a, _)) = list.iter().find(|(_, l)| access_key(l).is_some_and(|c| c.to_string() == name)) {
                clicked = Some(*a);
            } else if let Some((label, on)) = self.check.as_mut() {
                if access_key(label).is_some_and(|c| c.to_string() == name) {
                    *on = !*on;
                }
            }
        }
        if escape && clicked.is_none() {
            if let Some(a) = self.buttons.cancel() {
                clicked = Some(a);
            }
        }
        if let Some(a) = clicked {
            self.result = Some(a);
        }
    }
}

/// The letter Alt presses for a label: its first letter or digit (MB.cs:340-350).
pub fn access_key(label: &str) -> Option<char> {
    label.chars().find(|c| c.is_alphanumeric()).map(|c| c.to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buttons_and_their_close_result() {
        assert_eq!(Buttons::YesNoCancel.list().iter().map(|b| b.1).collect::<Vec<_>>(), ["Yes", "No", "Cancel"]);
        assert_eq!(Buttons::Ok.cancel(), Some(Answer::Ok));
        assert_eq!(Buttons::YesNoCancel.cancel(), Some(Answer::Cancel));
        assert_eq!(Buttons::YesNo.cancel(), None);
    }

    #[test]
    fn closing_without_a_button() {
        let mut m = MsgBox::new("Delete?", "LawyerX", Buttons::YesNo, Icon::Question);
        assert!(!m.try_close(), "Yes/No cannot be closed with the title bar");
        assert_eq!(m.result, None);
        let mut m = MsgBox::new("Save?", "LawyerX", Buttons::YesNoCancel, Icon::None);
        assert!(m.try_close());
        assert_eq!(m.result, Some(Answer::Cancel));
        // A button answer stays.
        let mut m = MsgBox::new("x", "", Buttons::YesNo, Icon::None);
        m.result = Some(Answer::Yes);
        assert!(m.try_close());
        assert_eq!(m.result, Some(Answer::Yes));
    }

    #[test]
    fn access_keys() {
        assert_eq!(access_key("Try again"), Some('t'));
        assert_eq!(access_key("...OK"), Some('o'));
        assert_eq!(access_key("--"), None);
    }

    /// Drives the window headlessly: Enter presses the default button, Escape the cancel one.
    #[test]
    fn keys_answer() {
        let ctx = egui::Context::default();
        let run = |m: &mut MsgBox, key: Key| {
            for k in [Some(key), None] {
                let events = k.map(|key| vec![egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }]).unwrap_or_default();
                let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(480.0, 200.0))), events, ..Default::default() };
                crate::dlgui::frame(&ctx, input, |ui| m.ui(ui, true));
            }
        };
        let mut m = MsgBox::new("Delete this file?", "LawyerX", Buttons::YesNo, Icon::Question);
        run(&mut m, Key::Enter);
        assert_eq!(m.result, Some(Answer::Yes));
        let mut m = MsgBox::new("x", "", Buttons::YesNo, Icon::None);
        run(&mut m, Key::Escape);
        assert_eq!(m.result, None, "no cancel button: Escape does nothing");
        let mut m = MsgBox::new("x", "", Buttons::YesNoCancel, Icon::Error);
        run(&mut m, Key::Escape);
        assert_eq!(m.result, Some(Answer::Cancel));
        let mut m = MsgBox::new("x", "", Buttons::YesNoCancel, Icon::None);
        run(&mut m, Key::Tab);
        run(&mut m, Key::Enter);
        assert_eq!(m.result, Some(Answer::No));
    }

    #[test]
    fn height_fits_the_message() {
        let ctx = egui::Context::default();
        crate::dlgui::frame(&ctx, Default::default(), |_| {});
        let short = MsgBox::new("Hi", "", Buttons::Ok, Icon::Information);
        // 22 + 48 (icon) + 20 + footer.
        assert!((short.height(&ctx) - (90.0 + FOOTER_H)).abs() < 0.5, "{}", short.height(&ctx));
        let long = MsgBox::new("word ".repeat(2000), "", Buttons::Ok, Icon::None);
        assert_eq!(long.height(&ctx), MAX_BODY_H + FOOTER_H);
    }
}
