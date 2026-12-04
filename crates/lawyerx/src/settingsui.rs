//! ShareX's settings windows (Task settings, Application settings, Destination settings): a
//! navigation tree with "Search settings" on the left (ShareX.Avalonia/Controls/
//! SettingsNavigation.axaml) and the selected page on the right, built from the same pieces as
//! TaskSettingsPageBuilder: a page title, cards with a section title, rows with a 210 px label,
//! check boxes, text and number boxes, drop-downs, buttons and hints. Sizes are ShareX's default
//! spacing (ShareX.Density.Settings.*, CompactMode off).
//!
//! Pages are immediate mode: a page is a function that adds its cards every frame. Search runs
//! the same function in a mode that only collects the text it would show, so a card is listed
//! when its words match, as ShareX's SettingsSearch does.

use crate::icons;
use crate::menus::{self, Entry as MenuEntry, Popup};
use crate::mainwin::truncate;
use crate::sx::{self, Sx};
use crate::theme;
use egui::{pos2, vec2, Align2, Color32, CornerRadius, FontId, Id, Rect, Sense, Stroke, StrokeKind};

/// ShareX.Density.Settings.* at its default spacing.
pub mod density {
    use crate::spacing::{px, text_px, Area::SettingsWindows as S};
    pub const NAV_W: f32 = 220.0;
    pub const NAV_PAD: f32 = 8.0;
    pub const NAV_INDENT: f32 = 16.0;
    pub const CARD_SPACING: f32 = 4.0;
    pub const NUMBER_W: f32 = 130.0;
    pub const COMBO_MIN_W: f32 = 250.0;
    pub const TEXT_MIN_W: f32 = 300.0;
    pub const ROW_LABEL_W: f32 = 210.0;
    pub const ROW_GAP: f32 = 8.0;
    // ShareX.Density.Settings.* between CompactMode.axaml's size and the default, by the
    // Settings windows spacing.
    pub fn nav_spacing() -> f32 { px(S, 6.0, 10.0) }
    pub fn nav_item_min_h() -> f32 { px(S, 24.0, 32.0) }
    pub fn nav_item_margin() -> (f32, f32) { (2.0, px(S, 1.0, 3.0)) }
    pub fn search_pad() -> (f32, f32, f32, f32) { (30.0, px(S, 4.0, 8.0), 8.0, px(S, 4.0, 8.0)) }
    pub fn page_margin() -> (f32, f32, f32, f32) { (px(S, 18.0, 28.0), px(S, 12.0, 24.0), px(S, 18.0, 28.0), px(S, 16.0, 32.0)) }
    pub fn page_title_gap() -> f32 { px(S, 8.0, 14.0) }
    pub fn page_title_size() -> f32 { text_px(S, 19.0, 24.0) }
    pub fn page_title_icon() -> f32 { text_px(S, 18.0, 22.0) }
    pub fn section_title_size() -> f32 { text_px(S, 14.0, 15.0) }
    /// CardPadding: 12 (compact 10,6), as (horizontal, vertical).
    pub fn card_pad() -> (f32, f32) { (px(S, 10.0, 12.0), px(S, 6.0, 12.0)) }
    pub fn card_gap() -> f32 { px(S, 6.0, 8.0) }
    pub fn check_h() -> f32 { px(S, 24.0, 32.0) }
    pub fn control_h() -> f32 { px(S, 26.0, 32.0) }
    pub fn control_pad() -> (f32, f32) { (px(S, 6.0, 8.0), px(S, 2.0, 4.0)) }
    pub fn number_h() -> f32 { px(S, 26.0, 40.0) }
    pub fn button_pad() -> (f32, f32) { (px(S, 8.0, 10.0), px(S, 2.0, 4.0)) }
}
use density as d;

/// One entry of the navigation tree.
#[derive(Clone, Debug)]
pub struct NavItem {
    pub id: &'static str,
    pub title: String,
    pub icon: &'static str,
    pub children: Vec<NavItem>,
}

impl NavItem {
    pub fn new(id: &'static str, title: impl Into<String>, icon: &'static str) -> Self {
        Self { id, title: title.into(), icon, children: Vec::new() }
    }

    pub fn with(mut self, children: Vec<NavItem>) -> Self {
        self.children = children;
        self
    }
}

/// Whether text matches a search: every word appears, ignoring case (SettingsSearch.Matches).
pub fn matches(text: &str, query: &str) -> bool {
    let text = text.to_lowercase();
    query.split_whitespace().all(|t| text.contains(&t.to_lowercase()))
}

/// The state a settings window keeps between frames.
pub struct SettingsUi {
    pub search: String,
    pub selected: &'static str,
    collapsed: std::collections::HashSet<&'static str>,
    /// An open drop-down: its popup, the control it belongs to, and the choice made.
    combo: Option<(Popup, Id)>,
    chosen: Option<(Id, usize)>,
    /// A colour swatch clicked this frame (see `PageUi::pick`), for the window to answer.
    pub pick: Option<(String, [u8; 4])>,
    /// The status line above the page (ApplicationSettingsWindow's StatusMessage), and whether
    /// work is going on (its spinner).
    pub status: Option<(String, bool)>,
}

impl SettingsUi {
    /// A drop-down list is open (an Escape then closes it, not the window).
    pub fn popup_open(&self) -> bool {
        self.combo.is_some()
    }

    pub fn new(first: &'static str) -> Self {
        Self { search: String::new(), selected: first, collapsed: Default::default(), combo: None, chosen: None, pick: None, status: None }
    }

    /// Draws the window: navigation on the left, the selected page on the right.
    /// `page(id, ui)` adds that page's cards; `texts` gives a page's searchable words.
    pub fn show(&mut self, ui: &mut egui::Ui, sx: &Sx, nav: &[NavItem], mut page: impl FnMut(&'static str, &mut PageUi)) {
        let full = ui.max_rect();
        ui.painter().rect_filled(full, 0.0, sx.bg_main);
        // Which pages match the search (their title, or any card's words).
        let query = self.search.trim().to_string();
        let mut visible: std::collections::HashMap<&'static str, bool> = std::collections::HashMap::new();
        fn walk<'a>(items: &'a [NavItem], out: &mut Vec<&'a NavItem>) {
            for i in items {
                out.push(i);
                walk(&i.children, out);
            }
        }
        let mut flat = Vec::new();
        walk(nav, &mut flat);
        if !query.is_empty() {
            for item in &flat {
                let mut p = PageUi::collect(sx);
                page(item.id, &mut p);
                visible.insert(item.id, matches(&format!("{} {}", item.title, p.texts.join(" ")), &query));
            }
        }
        // A parent stays when a child matches.
        fn shown(item: &NavItem, visible: &std::collections::HashMap<&'static str, bool>, query: &str) -> bool {
            query.is_empty() || visible.get(item.id).copied().unwrap_or(false) || item.children.iter().any(|c| shown(c, visible, query))
        }

        // Navigation column.
        let nav_rect = Rect::from_min_size(full.min, vec2(d::NAV_W, full.height()));
        ui.painter().rect_filled(nav_rect, 0.0, sx.bg_toolbar);
        ui.painter().vline(nav_rect.max.x - 0.5, nav_rect.y_range(), Stroke::new(1.0, sx.border));
        let inner = nav_rect.shrink(d::NAV_PAD).with_max_x(nav_rect.max.x - 1.0 - d::NAV_PAD);
        let font = theme::ui(sx::FONT);
        let line_h = ui.painter().layout_no_wrap("Ag".into(), font.clone(), Color32::WHITE).size().y;
        let search_h = (d::search_pad().1 + line_h + d::search_pad().3 + 2.0).round();
        let search = Rect::from_min_size(inner.min, vec2(inner.width(), search_h));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(search));
        let edit = egui::TextEdit::singleline(&mut self.search)
            .hint_text(egui::RichText::new("Search settings").color(sx.text_secondary))
            .font(font.clone())
            .text_color(sx.text)
            .frame(egui::Frame::NONE.inner_margin(egui::Margin { left: d::search_pad().0 as i8, right: d::search_pad().2 as i8, top: d::search_pad().1 as i8, bottom: d::search_pad().3 as i8 }))
            .desired_width(search.width());
        let focused = child.memory(|m| m.focused()) == Some(child.next_auto_id());
        ui.painter().rect_filled(search, CornerRadius::same(4), sx.control);
        ui.painter().rect_stroke(search, CornerRadius::same(4), Stroke::new(1.0, if focused { sx.accent_border } else { sx.control_border }), StrokeKind::Inside);
        child.add(edit);
        icons::modern(ui.painter(), "search", Rect::from_min_size(pos2(search.min.x + 8.0, search.min.y), vec2(16.0, search.height())), 16.0, sx.text);

        let tree = Rect::from_min_max(pos2(inner.min.x, search.max.y + d::nav_spacing()), inner.max);
        let mut tchild = ui.new_child(egui::UiBuilder::new().max_rect(tree));
        tchild.set_clip_rect(tree);
        let mut clicked: Option<&'static str> = None;
        let mut toggled: Option<&'static str> = None;
        egui::ScrollArea::vertical().id_salt("settings-nav").auto_shrink([false, false]).show(&mut tchild, |ui| {
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
            fn rows(ui: &mut egui::Ui, sx: &Sx, items: &[NavItem], depth: usize, st: &SettingsUi, visible: &std::collections::HashMap<&'static str, bool>, query: &str, clicked: &mut Option<&'static str>, toggled: &mut Option<&'static str>) {
                let font = theme::ui(sx::FONT);
                for item in items.iter().filter(|i| shown(i, visible, query)) {
                    ui.add_space(1.0);
                    let (row, r) = ui.allocate_exact_size(vec2(ui.available_width(), d::nav_item_min_h()), Sense::click());
                    let selected = st.selected == item.id;
                    let painter = ui.painter();
                    if selected {
                        painter.rect_filled(row, CornerRadius::same(4), sx.accent);
                    } else if r.hovered() {
                        painter.rect_filled(row, CornerRadius::same(4), sx.control_hover);
                    }
                    let ink = if selected { sx.on_accent } else { sx.text };
                    let mut x = row.min.x + d::nav_item_margin().0 + depth as f32 * d::NAV_INDENT;
                    // The expander, for items with children.
                    let open = !item.children.is_empty() && (!query.is_empty() || !st.collapsed.contains(item.id));
                    if !item.children.is_empty() {
                        let chevron = Rect::from_min_size(pos2(x, row.min.y), vec2(16.0, row.height()));
                        icons::modern(painter, if open { "chevron-down" } else { "chevron-right" }, chevron, 12.0, ink);
                        if r.clicked() && ui.input(|i| i.pointer.interact_pos()).is_some_and(|p| chevron.contains(p)) {
                            *toggled = Some(item.id);
                        }
                    }
                    x += 16.0;
                    if !item.icon.is_empty() {
                        icons::modern(painter, item.icon, Rect::from_min_size(pos2(x, row.min.y), vec2(20.0, row.height())), 16.0, if selected { sx.on_accent } else { sx.accent_icon });
                        x += 20.0 + 6.0;
                    }
                    let title = truncate(painter, &item.title, font.clone(), row.max.x - x - 4.0);
                    painter.text(pos2(x, row.center().y), Align2::LEFT_CENTER, title, font.clone(), ink);
                    if r.clicked() && toggled.is_none() {
                        *clicked = Some(item.id);
                    }
                    ui.add_space(1.0);
                    if open {
                        rows(ui, sx, &item.children, depth + 1, st, visible, query, clicked, toggled);
                    }
                }
            }
            rows(ui, sx, nav, 0, self, &visible, &query, &mut clicked, &mut toggled);
        });
        if let Some(id) = toggled {
            if !self.collapsed.remove(id) {
                self.collapsed.insert(id);
            }
        }
        if let Some(id) = clicked {
            self.selected = id;
        }
        // A search that hides the selected page moves to the first page it shows.
        if !query.is_empty() && !visible.get(self.selected).copied().unwrap_or(false) {
            if let Some(first) = flat.iter().find(|i| visible.get(i.id).copied().unwrap_or(false)) {
                self.selected = first.id;
            }
        }

        // The page, under the status line when there is one (margin 20,10,20,0; padding 12,8).
        let mut area = Rect::from_min_max(pos2(nav_rect.max.x, full.min.y), full.max);
        if let Some((text, busy)) = &self.status {
            let font = theme::ui(sx::FONT);
            let inner_w = area.width() - 40.0 - 24.0 - if *busy { 26.0 } else { 0.0 };
            let galley = ui.painter().layout(text.clone(), font, sx.text, inner_w.max(40.0));
            let b = Rect::from_min_size(pos2(area.min.x + 20.0, area.min.y + 10.0), vec2(area.width() - 40.0, galley.size().y.max(18.0) + 16.0));
            let p = ui.painter();
            p.rect_filled(b, CornerRadius::same(5), sx.control);
            p.rect_stroke(b, CornerRadius::same(5), Stroke::new(1.0, sx.border), StrokeKind::Inside);
            let mut x = b.min.x + 12.0;
            if *busy {
                let c = pos2(x + 9.0, b.center().y);
                let t = ui.input(|i| i.time) as f32;
                let start = t * 5.0;
                let pts: Vec<_> = (0..=20).map(|i| {
                    let a = start + i as f32 / 20.0 * 4.0;
                    c + vec2(a.cos(), a.sin()) * 7.0
                }).collect();
                p.add(egui::Shape::line(pts, Stroke::new(2.0, sx.accent_icon)));
                ui.ctx().request_repaint();
                x += 26.0;
            }
            p.galley(pos2(x, b.min.y + 8.0), galley, sx.text);
            area.min.y = b.max.y;
        }
        let mut pchild = ui.new_child(egui::UiBuilder::new().max_rect(area));
        pchild.set_clip_rect(area);
        let selected = self.selected;
        let item = flat.iter().find(|i| i.id == selected).copied();
        let chosen = self.chosen.take();
        let mut opened: Option<(Popup, Id)> = None;
        let mut pick = None;
        egui::ScrollArea::vertical().id_salt(("settings-page", selected)).auto_shrink([false, false]).show(&mut pchild, |ui| {
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
            let m = d::page_margin();
            ui.add_space(m.1);
            let w = ui.available_width() - m.0 - m.2;
            ui.horizontal(|ui| {
                ui.add_space(m.0);
                ui.vertical(|ui| {
                    ui.set_width(w);
                    if let Some(item) = item {
                        let title_font = theme::semibold(d::page_title_size());
                        let th = ui.painter().layout_no_wrap(item.title.clone(), title_font.clone(), sx.accent_text).size().y.max(d::page_title_icon());
                        let (r, _) = ui.allocate_exact_size(vec2(w, th), Sense::hover());
                        // A page without an icon of its own shows its category's (Destination settings).
                        let icon = if item.icon.is_empty() { nav.iter().find(|c| c.children.iter().any(|ch| ch.id == item.id)).map(|c| c.icon).unwrap_or("") } else { item.icon };
                        if !icon.is_empty() {
                            icons::modern(ui.painter(), icon, Rect::from_min_size(r.min, vec2(d::page_title_icon(), th)), d::page_title_icon(), sx.accent_icon);
                        }
                        ui.painter().text(pos2(r.min.x + d::page_title_icon() + 9.0, r.center().y), Align2::LEFT_CENTER, &item.title, title_font, sx.accent_text);
                        ui.add_space(d::page_title_gap());
                        let mut p = PageUi { mode: Mode::Draw, sx: *sx, texts: Vec::new(), query: query.clone(), page_title: item.title.clone(), enabled: true, chosen, opened: None, ui: Some(ui), pick: None };
                        page(item.id, &mut p);
                        opened = p.opened.take();
                        pick = p.pick.take();
                    }
                });
            });
            ui.add_space(m.3);
        });
        if let Some(o) = opened {
            self.combo = Some(o);
        }
        if pick.is_some() {
            self.pick = pick;
        }
        self.combo_popup(ui, sx);
    }

    /// One page's cards in `area`, without navigation or a title (a tool window that shows a
    /// settings page as its body, such as the Mouse highlighter).
    pub fn single(&mut self, ui: &mut egui::Ui, sx: &Sx, area: Rect, page: impl FnOnce(&mut PageUi)) {
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(area));
        child.set_clip_rect(area);
        let chosen = self.chosen.take();
        let mut opened: Option<(Popup, Id)> = None;
        let mut pick = None;
        egui::ScrollArea::vertical().id_salt("settings-single").auto_shrink([false, false]).show(&mut child, |ui| {
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
            let w = ui.available_width() - 8.0;
            ui.vertical(|ui| {
                ui.set_width(w);
                let mut p = PageUi { mode: Mode::Draw, sx: *sx, texts: Vec::new(), query: String::new(), page_title: String::new(), enabled: true, chosen, opened: None, ui: Some(ui), pick: None };
                page(&mut p);
                opened = p.opened.take();
                pick = p.pick.take();
            });
        });
        if pick.is_some() {
            self.pick = pick;
        }
        if let Some(o) = opened {
            self.combo = Some(o);
        }
        self.combo_popup(ui, sx);
    }

    fn combo_popup(&mut self, ui: &mut egui::Ui, sx: &Sx) {
        if let Some((popup, id)) = self.combo.as_mut() {
            match menus::show(ui.ctx(), popup, sx.dark) {
                menus::Outcome::Open => {}
                menus::Outcome::Dismissed => self.combo = None,
                menus::Outcome::Chose(a) => {
                    self.chosen = Some((*id, a as usize));
                    self.combo = None;
                    ui.ctx().request_repaint();
                }
            }
        }
    }
}

enum Mode {
    Draw,
    /// Only gathers the words the page would show, for search.
    Collect,
}

/// Adds a page's cards and controls (TaskSettingsPageBuilder's Card, Row, Check, Text, ...).
pub struct PageUi<'a> {
    mode: Mode,
    pub sx: Sx,
    texts: Vec<String>,
    query: String,
    page_title: String,
    enabled: bool,
    chosen: Option<(Id, usize)>,
    opened: Option<(Popup, Id)>,
    ui: Option<&'a mut egui::Ui>,
    /// A colour swatch was clicked: the field and its colour (the window opens the picker).
    pub pick: Option<(String, [u8; 4])>,
}

impl<'a> PageUi<'a> {
    pub(crate) fn collect(sx: &Sx) -> PageUi<'static> {
        PageUi { mode: Mode::Collect, sx: *sx, texts: Vec::new(), query: String::new(), page_title: String::new(), enabled: true, chosen: None, opened: None, ui: None, pick: None }
    }

    fn drawing(&self) -> bool {
        matches!(self.mode, Mode::Draw)
    }

    fn word(&mut self, t: &str) {
        if !self.drawing() {
            self.texts.push(t.to_string());
        }
    }

    /// A card: a section title, then its controls 4 px apart. Hidden when a search leaves it out.
    pub fn card(&mut self, title: &str, add: impl FnMut(&mut PageUi)) {
        self.card_enabled(true, title, add)
    }

    /// A card that is greyed out unless `enabled` (EnabledCard).
    pub fn card_enabled(&mut self, enabled: bool, title: &str, mut add: impl FnMut(&mut PageUi)) {
        if !self.drawing() {
            self.word(title);
            add(self);
            return;
        }
        if !self.query.trim().is_empty() {
            let mut probe = PageUi::collect(&self.sx);
            probe.word(title);
            add(&mut probe);
            if !matches(&format!("{} {}", self.page_title, probe.texts.join(" ")), &self.query) {
                return;
            }
        }
        let sx = self.sx;
        let was = self.enabled;
        self.enabled = was && enabled;
        let ui = self.ui.take().unwrap();
        let frame = egui::Frame::new().fill(sx.bg_panel).stroke(Stroke::new(1.0, sx.border)).corner_radius(CornerRadius::same(6)).inner_margin(egui::Margin::symmetric(d::card_pad().0 as i8, d::card_pad().1 as i8));
        frame.show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing = vec2(0.0, d::CARD_SPACING);
            if !title.trim().is_empty() {
                ui.add_space(1.0);
                ui.label(egui::RichText::new(title).font(theme::semibold(d::section_title_size())).color(sx.text));
                ui.add_space(3.0);
            }
            self.nested(ui, &mut add);
        });
        self.ui = Some(ui);
        self.ui.as_mut().unwrap().add_space(d::card_gap());
        self.enabled = was;
    }

    /// The "use these settings instead of the defaults" card at the top of a hotkey's page
    /// (OverrideCard): an accent-bordered card with one check box.
    pub fn override_card(&mut self, value: &mut bool, text: &str) -> bool {
        if !self.drawing() {
            self.word(text);
            return false;
        }
        if !self.query.trim().is_empty() && !matches(&format!("{} {text}", self.page_title), &self.query) {
            return false;
        }
        let sx = self.sx;
        let mut changed = false;
        let ui = self.ui.take().unwrap();
        egui::Frame::new().fill(sx.bg_panel).stroke(Stroke::new(1.0, sx.accent_border)).corner_radius(CornerRadius::same(6)).inner_margin(egui::Margin::symmetric(12, 8)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            changed = check_box(ui, &sx, text, value, true);
        });
        ui.add_space(8.0);
        self.ui = Some(ui);
        changed
    }

    /// Runs `add` on a child ui (a card's inside, a row's editor), carrying this page's state.
    fn nested(&mut self, ui: &mut egui::Ui, add: &mut dyn FnMut(&mut PageUi)) {
        let mut child = PageUi { mode: Mode::Draw, sx: self.sx, texts: Vec::new(), query: self.query.clone(), page_title: self.page_title.clone(), enabled: self.enabled, chosen: self.chosen, opened: None, ui: Some(ui), pick: None };
        add(&mut child);
        if child.opened.is_some() {
            self.opened = child.opened.take();
        }
        if child.pick.is_some() {
            self.pick = child.pick.take();
        }
    }

    fn ui(&mut self) -> &mut egui::Ui {
        self.ui.as_mut().unwrap()
    }

    /// A check box (CheckBox.setting: 32 px high, normal weight).
    pub fn check(&mut self, text: &str, value: &mut bool) -> bool {
        self.word(text);
        if !self.drawing() {
            return false;
        }
        let (sx, en) = (self.sx, self.enabled);
        check_box(self.ui(), &sx, text, value, en)
    }

    /// A ShareX option LawyerX does not have yet: shown in place, greyed out, unchangeable.
    pub fn check_soon(&mut self, text: &str, value: bool) {
        self.word(text);
        if !self.drawing() {
            return;
        }
        let sx = self.sx;
        let mut v = value;
        let r = check_box_response(self.ui(), &sx, text, &mut v, false);
        r.on_hover_text(NOT_YET);
    }

    /// A plain line of text (Label).
    pub fn label(&mut self, text: &str) {
        self.word(text);
        if self.drawing() {
            let sx = self.sx;
            let ink = if self.enabled { sx.text } else { dim(sx.text) };
            self.ui().label(egui::RichText::new(text).font(theme::ui(sx::FONT)).color(ink));
        }
    }

    /// A hint under a control (TextBlock.hint: 12 px, secondary, wrapped, 4 px above and below).
    pub fn hint(&mut self, text: &str) {
        self.word(text);
        if self.drawing() {
            let sx = self.sx;
            let ui = self.ui();
            ui.add_space(4.0);
            ui.add(egui::Label::new(egui::RichText::new(text).font(theme::ui(12.0)).color(sx.text_secondary)).wrap());
            ui.add_space(4.0);
        }
    }

    /// A row: a 210 px label, 8 px, then the editor (Row).
    pub fn row<R>(&mut self, label: &str, tooltip: Option<&str>, editor: impl FnOnce(&mut PageUi) -> R) -> Option<R> {
        self.row_w(label, d::ROW_LABEL_W, tooltip, editor)
    }

    /// A row with a label column of `label_w` (Application settings varies it per card).
    pub fn row_w<R>(&mut self, label: &str, label_w: f32, tooltip: Option<&str>, editor: impl FnOnce(&mut PageUi) -> R) -> Option<R> {
        self.word(label);
        if let Some(t) = tooltip {
            self.word(t);
        }
        if !self.drawing() {
            // Search sees what the row holds too (check boxes, choices, buttons).
            return Some(editor(self));
        }
        let sx = self.sx;
        let en = self.enabled;
        let ui = self.ui.take().unwrap();
        let mut out = None;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing = vec2(d::ROW_GAP, 0.0);
            let (r, resp) = ui.allocate_exact_size(vec2(label_w, d::control_h()), Sense::hover());
            let label_text = truncate(ui.painter(), label, theme::ui(sx::FONT), label_w);
            ui.painter().text(pos2(r.min.x, r.center().y), Align2::LEFT_CENTER, label_text, theme::ui(sx::FONT), if en { sx.text } else { dim(sx.text) });
            if let Some(t) = tooltip {
                resp.on_hover_text(t);
            }
            let mut editor = Some(editor);
            self.nested(ui, &mut |p: &mut PageUi| out = editor.take().map(|e| e(p)));
        });
        self.ui = Some(ui);
        out
    }

    /// A text box (TextBox.form-control: at least 300 px, 32 px high, stretches).
    pub fn text(&mut self, value: &mut String) -> bool {
        if !self.drawing() {
            return false;
        }
        let sx = self.sx;
        let en = self.enabled;
        let ui = self.ui();
        let w = ui.available_width().max(d::TEXT_MIN_W);
        text_box(ui, &sx, value, w, en)
    }

    /// A PasswordBox: the text shown as dots.
    pub fn password(&mut self, value: &mut String) -> bool {
        if !self.drawing() {
            return false;
        }
        let sx = self.sx;
        let en = self.enabled;
        let ui = self.ui();
        let w = ui.available_width().max(d::TEXT_MIN_W);
        text_box_impl(ui, &sx, value, w, en, true).changed()
    }

    /// A text box that fills the line, with buttons after it (InputWithButton: columns *,
    /// Auto). `buttons` are (text, enabled). Returns whether the text changed, and the button
    /// clicked.
    pub fn text_with_buttons(&mut self, value: &mut String, buttons: &[(&str, bool)]) -> (bool, Option<usize>) {
        for (b, _) in buttons {
            self.word(b);
        }
        if !self.drawing() {
            return (false, None);
        }
        let sx = self.sx;
        let en = self.enabled;
        let ui = self.ui.take().unwrap();
        let font = theme::semibold(sx::FONT);
        let widths: Vec<f32> = buttons.iter().map(|(t, _)| ui.painter().layout_no_wrap(t.to_string(), font.clone(), Color32::WHITE).size().x + 2.0 * d::button_pad().0).collect();
        let reserve: f32 = widths.iter().map(|w| w + 8.0).sum();
        let mut changed = false;
        let mut clicked = None;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 0.0);
            let w = (ui.available_width() - reserve).max(120.0);
            changed = text_box(ui, &sx, value, w, en);
            for (i, (t, ok)) in buttons.iter().enumerate() {
                if button(ui, &sx, t, en && *ok).on_hover_text(if *ok { "" } else { NOT_YET }).clicked() {
                    clicked = Some(i);
                }
            }
        });
        self.ui = Some(ui);
        (changed, clicked)
    }

    /// A number box (NumericUpDown.form-control: 130 px wide, 40 px high, with up and down).
    pub fn number(&mut self, value: &mut f64, min: f64, max: f64, step: f64, decimals: usize) -> bool {
        if !self.drawing() {
            return false;
        }
        let sx = self.sx;
        let en = self.enabled;
        number_box(self.ui(), &sx, value, min, max, step, decimals, en)
    }

    #[cfg(test)]
    /// An integer number box.
    pub fn number_i(&mut self, value: &mut i64, min: i64, max: i64, step: i64) -> bool {
        let mut v = *value as f64;
        let changed = self.number(&mut v, min as f64, max as f64, step as f64, 0);
        if changed {
            *value = v.round() as i64;
        }
        changed
    }

    /// A drop-down of choices (ComboBox.form-control: at least 250 px). `enabled[i]` false greys
    /// a choice out (a ShareX option LawyerX lacks).
    pub fn combo(&mut self, id: impl std::hash::Hash + std::fmt::Debug, selected: &mut usize, options: &[&str], available: &[bool]) -> bool {
        for o in options {
            self.word(o);
        }
        if !self.drawing() {
            return false;
        }
        let sx = self.sx;
        let en = self.enabled;
        let id = Id::NULL.with(("settings-combo", id));
        let mut changed = false;
        if let Some((cid, i)) = self.chosen {
            if cid == id && i < options.len() && *selected != i {
                *selected = i;
                changed = true;
            }
        }
        let ui = self.ui();
        let font = theme::ui(sx::FONT);
        let text_w = options.iter().map(|o| ui.painter().layout_no_wrap(o.to_string(), font.clone(), Color32::WHITE).size().x).fold(0.0f32, f32::max);
        let w = (d::control_pad().0 + text_w + 8.0 + 12.0 + 12.0).max(d::COMBO_MIN_W).min(ui.available_width().max(d::COMBO_MIN_W));
        let (r, resp) = ui.allocate_exact_size(vec2(w, d::control_h()), if en { Sense::click() } else { Sense::hover() });
        let p = ui.painter();
        p.rect_filled(r, CornerRadius::same(4), if en && resp.hovered() { sx.control_hover } else { sx.control });
        p.rect_stroke(r, CornerRadius::same(4), Stroke::new(1.0, sx.control_border), StrokeKind::Inside);
        let ink = if en { sx.text } else { dim(sx.text) };
        let shown = options.get(*selected).copied().unwrap_or("");
        p.text(pos2(r.min.x + d::control_pad().0 + 4.0, r.center().y), Align2::LEFT_CENTER, truncate(p, shown, font.clone(), r.width() - 40.0), font, ink);
        icons::modern(p, "chevron-down", Rect::from_min_size(pos2(r.max.x - 12.0 - 12.0, r.min.y), vec2(12.0, r.height())), 12.0, ink);
        if resp.clicked() {
            let entries = options
                .iter()
                .enumerate()
                .map(|(i, o)| {
                    let ok = available.get(i).copied().unwrap_or(true);
                    MenuEntry::Item { icon: None, label: if ok { o.to_string() } else { format!("{o}  (not in LawyerX yet)") }, shortcut: String::new(), checked: Some(i == *selected), enabled: ok, action: i as u32 }
                })
                .collect();
            self.opened = Some((Popup::new(id.with("popup"), r.left_bottom(), entries), id));
        }
        changed
    }

    /// A menu button (TaskMenu, TaskFlagsMenu, DestinationMenu): an accent icon, its text and a
    /// chevron; a click opens `entries` below it. Returns the action of the entry chosen.
    #[allow(clippy::too_many_arguments)]
    pub fn menu_button(&mut self, id: impl std::hash::Hash + std::fmt::Debug, icon: &'static str, text: &str, min_w: f32, stretch: bool, entries: impl FnOnce() -> Vec<MenuEntry>) -> Option<u32> {
        self.word(text);
        if !self.drawing() {
            return None;
        }
        let sx = self.sx;
        let en = self.enabled;
        let id = Id::NULL.with(("settings-menu-button", id));
        let chosen = self.chosen.filter(|(c, _)| *c == id).map(|(_, a)| a as u32);
        let ui = self.ui();
        let font = theme::ui(sx::FONT);
        let tw = ui.painter().layout_no_wrap(text.to_string(), font.clone(), Color32::WHITE).size().x;
        let natural = 8.0 + 16.0 + 7.0 + tw + 7.0 + 14.0 + 8.0;
        let w = if stretch { ui.available_width().max(min_w) } else { natural.max(min_w).min(ui.available_width().max(min_w)) };
        let (r, resp) = ui.allocate_exact_size(vec2(w, d::control_h()), if en { Sense::click() } else { Sense::hover() });
        let p = ui.painter();
        p.rect_filled(r, CornerRadius::same(4), if en && resp.hovered() { sx.control_hover } else { sx.control });
        p.rect_stroke(r, CornerRadius::same(4), Stroke::new(1.0, sx.control_border), StrokeKind::Inside);
        let ink = if en { sx.text } else { dim(sx.text) };
        if !icon.is_empty() {
            icons::modern(p, icon, Rect::from_min_size(pos2(r.min.x + 8.0, r.min.y), vec2(16.0, r.height())), 16.0, if en { sx.accent_icon } else { dim(sx.accent_icon) });
        }
        p.text(pos2(r.min.x + 8.0 + 16.0 + 7.0, r.center().y), Align2::LEFT_CENTER, truncate(p, text, font.clone(), r.width() - 8.0 - 16.0 - 7.0 - 7.0 - 14.0 - 8.0), font, ink);
        icons::modern(p, "chevron-down", Rect::from_min_size(pos2(r.max.x - 8.0 - 14.0, r.min.y), vec2(14.0, r.height())), 14.0, ink);
        if resp.clicked() {
            self.opened = Some((Popup::new(id.with("popup"), r.left_bottom(), entries()), id));
        }
        chosen
    }

    /// A button (Button.compact: 32 px high, 10 px padding). Returns true when clicked.
    pub fn button(&mut self, text: &str) -> bool {
        self.word(text);
        if !self.drawing() {
            return false;
        }
        let sx = self.sx;
        let en = self.enabled;
        button(self.ui(), &sx, text, en).clicked()
    }

    /// A colour button (ShareX's ColorButton: the colour in a small framed swatch); true when
    /// clicked. `rgba` is [r, g, b, a].
    pub fn color_button(&mut self, rgba: [u8; 4]) -> bool {
        if !self.drawing() {
            return false;
        }
        let sx = self.sx;
        let en = self.enabled;
        let ui = self.ui();
        let (r, resp) = ui.allocate_exact_size(vec2(64.0, d::control_h()), if en { Sense::click() } else { Sense::hover() });
        let p = ui.painter();
        p.rect_filled(r, CornerRadius::same(4), if en && resp.hovered() { sx.control_hover } else { sx.control });
        p.rect_stroke(r, CornerRadius::same(4), Stroke::new(1.0, sx.control_border), StrokeKind::Inside);
        let sw = Rect::from_center_size(r.center(), vec2(28.0, 20.0));
        // A checkerboard behind, so see-through colours show as such.
        for (i, cell) in [(0.0, 0.0), (14.0, 0.0), (0.0, 10.0), (14.0, 10.0)].into_iter().enumerate() {
            let c = if i == 0 || i == 3 { Color32::from_gray(200) } else { Color32::WHITE };
            p.rect_filled(Rect::from_min_size(sw.min + vec2(cell.0, cell.1), vec2(14.0, 10.0)), 0.0, c);
        }
        p.rect_filled(sw, 0.0, Color32::from_rgba_unmultiplied(rgba[0], rgba[1], rgba[2], rgba[3]));
        p.rect_stroke(sw, 0.0, Stroke::new(1.0, Color32::GRAY), StrokeKind::Inside);
        en && resp.clicked()
    }

    /// Controls side by side (ButtonRow, InputWithButton), 8 px apart.
    pub fn line(&mut self, add: impl FnOnce(&mut PageUi)) {
        if !self.drawing() {
            add(self);
            return;
        }
        let ui = self.ui.take().unwrap();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 0.0);
            let mut add = Some(add);
            self.nested(ui, &mut |p: &mut PageUi| {
                if let Some(a) = add.take() {
                    a(p)
                }
            });
        });
        self.ui = Some(ui);
    }

    /// Greys out everything added inside unless `enabled` (BindEnabled).
    pub fn enabled<R>(&mut self, enabled: bool, add: impl FnOnce(&mut PageUi) -> R) -> R {
        let was = self.enabled;
        self.enabled = was && enabled;
        let r = add(self);
        self.enabled = was;
        r
    }

    /// A labelled slider (Grid 190,*,80: label, slider, value text). Returns the value while it
    /// is being dragged or clicked.
    pub fn slider(&mut self, label: &str, label_w: f32, value: f64, range: (f64, f64), text: &str) -> Option<f64> {
        self.word(label);
        if !self.drawing() {
            return None;
        }
        let sx = self.sx;
        let en = self.enabled;
        let ui = self.ui();
        let mut out = None;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 0.0);
            let h = d::control_h();
            let (r, _) = ui.allocate_exact_size(vec2(label_w, h), Sense::hover());
            let font = theme::ui(sx::FONT);
            ui.painter().text(pos2(r.min.x, r.center().y), Align2::LEFT_CENTER, truncate(ui.painter(), label, font.clone(), label_w), font.clone(), if en { sx.text } else { dim(sx.text) });
            let w = (ui.available_width() - 80.0 - 8.0).max(60.0);
            let (track, resp) = ui.allocate_exact_size(vec2(w, h), if en { Sense::click_and_drag() } else { Sense::hover() });
            let t = ((value - range.0) / (range.1 - range.0)).clamp(0.0, 1.0) as f32;
            let (x0, x1) = (track.min.x + 10.0, track.max.x - 10.0);
            let knob = pos2(x0 + (x1 - x0) * t, track.center().y);
            let p = ui.painter();
            let line = Rect::from_min_max(pos2(x0, knob.y - 2.0), pos2(x1, knob.y + 2.0));
            p.rect_filled(line, CornerRadius::same(2), if en { sx.control_border } else { dim(sx.control_border) });
            p.rect_filled(Rect::from_min_max(line.min, pos2(knob.x, line.max.y)), CornerRadius::same(2), if en { sx.accent } else { dim(sx.accent) });
            p.circle_filled(knob, 10.0, sx.control);
            p.circle_stroke(knob, 10.0, Stroke::new(1.0, sx.control_border));
            p.circle_filled(knob, if resp.hovered() || resp.dragged() { 7.0 } else { 6.0 }, if en { sx.accent } else { dim(sx.accent) });
            if en && (resp.dragged() || resp.clicked()) {
                if let Some(pos) = resp.interact_pointer_pos() {
                    let f = ((pos.x - x0) / (x1 - x0)).clamp(0.0, 1.0) as f64;
                    out = Some(range.0 + f * (range.1 - range.0));
                }
            }
            let (tr, _) = ui.allocate_exact_size(vec2(80.0, h), Sense::hover());
            ui.painter().text(pos2(tr.min.x, tr.center().y), Align2::LEFT_CENTER, text, font, if en { sx.text } else { dim(sx.text) });
        });
        out
    }

    /// Room for something drawn by the caller with egui directly (lists, previews).
    pub fn custom(&mut self, words: &[&str], add: impl FnOnce(&mut egui::Ui, &Sx, bool)) {
        for w in words {
            self.word(w);
        }
        if self.drawing() {
            let (sx, en) = (self.sx, self.enabled);
            add(self.ui(), &sx, en);
        }
    }
}

const NOT_YET: &str = "Not in LawyerX yet";

fn dim(c: Color32) -> Color32 {
    c.gamma_multiply(0.45)
}

fn check_box(ui: &mut egui::Ui, sx: &Sx, text: &str, value: &mut bool, enabled: bool) -> bool {
    let before = *value;
    check_box_response(ui, sx, text, value, enabled);
    before != *value
}

/// A Fluent check box: a 20 px box with 4 px corners, accent filled with a check when on.
pub(crate) fn check_box_response(ui: &mut egui::Ui, sx: &Sx, text: &str, value: &mut bool, enabled: bool) -> egui::Response {
    let font = theme::ui(sx::FONT);
    let tw = ui.painter().layout_no_wrap(text.to_string(), font.clone(), Color32::WHITE).size().x;
    let (r, resp) = ui.allocate_exact_size(vec2((20.0 + 8.0 + tw).min(ui.available_width()), d::check_h()), if enabled { Sense::click() } else { Sense::hover() });
    if resp.clicked() {
        *value = !*value;
    }
    let p = ui.painter();
    let b = Rect::from_center_size(pos2(r.min.x + 10.0, r.center().y), vec2(20.0, 20.0));
    let hover = enabled && resp.hovered();
    if *value {
        let fill = if enabled { if hover { sx.accent_end } else { sx.accent } } else { dim(sx.accent) };
        p.rect_filled(b, CornerRadius::same(4), fill);
        icons::modern(p, "check", b, 14.0, sx.on_accent);
    } else {
        p.rect_filled(b, CornerRadius::same(4), if hover { sx.control_hover } else { sx.control });
        p.rect_stroke(b, CornerRadius::same(4), Stroke::new(1.0, if enabled { sx.text_secondary.gamma_multiply(0.8) } else { dim(sx.text_secondary) }), StrokeKind::Inside);
    }
    if text.is_empty() {
        return resp;
    }
    let label = truncate(p, text, font.clone(), r.width() - 28.0);
    p.text(pos2(b.max.x + 8.0, r.center().y), Align2::LEFT_CENTER, label, font, if enabled { sx.text } else { dim(sx.text) });
    resp
}

pub(crate) fn text_box(ui: &mut egui::Ui, sx: &Sx, value: &mut String, w: f32, enabled: bool) -> bool {
    text_box_response(ui, sx, value, w, enabled).changed()
}

pub(crate) fn text_box_response(ui: &mut egui::Ui, sx: &Sx, value: &mut String, w: f32, enabled: bool) -> egui::Response {
    text_box_impl(ui, sx, value, w, enabled, false)
}

fn text_box_impl(ui: &mut egui::Ui, sx: &Sx, value: &mut String, w: f32, enabled: bool, password: bool) -> egui::Response {
    let (r, _) = ui.allocate_exact_size(vec2(w, d::control_h()), Sense::hover());
    let edit = egui::TextEdit::singleline(value)
        .password(password)
        .font(theme::ui(sx::FONT))
        .text_color(if enabled { sx.text } else { dim(sx.text) })
        .frame(egui::Frame::NONE.inner_margin(egui::Margin::symmetric(d::control_pad().0 as i8, d::control_pad().1 as i8)))
        .align(Align2::LEFT_CENTER)
        .desired_width(w);
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(r));
    let focused_id = child.next_auto_id();
    let focused = child.memory(|m| m.focused()) == Some(focused_id);
    ui.painter().rect_filled(r, CornerRadius::same(4), sx.control);
    ui.painter().rect_stroke(r, CornerRadius::same(4), Stroke::new(1.0, if focused { sx.accent_border } else { sx.control_border }), StrokeKind::Inside);
    child.add_enabled(enabled, edit.min_size(r.size()))
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn number_box(ui: &mut egui::Ui, sx: &Sx, value: &mut f64, min: f64, max: f64, step: f64, decimals: usize, enabled: bool) -> bool {
    let (r, _) = ui.allocate_exact_size(vec2(d::NUMBER_W, d::number_h()), Sense::hover());
    let p = ui.painter().clone();
    p.rect_filled(r, CornerRadius::same(4), sx.control);
    p.rect_stroke(r, CornerRadius::same(4), Stroke::new(1.0, sx.control_border), StrokeKind::Inside);
    let spin_w = 28.0;
    let field = Rect::from_min_max(r.min, pos2(r.max.x - spin_w, r.max.y));
    let before = *value;
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(field.shrink2(vec2(6.0, 4.0))).layout(egui::Layout::left_to_right(egui::Align::Center)));
    child.visuals_mut().widgets.inactive.bg_fill = Color32::TRANSPARENT;
    child.visuals_mut().widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
    child.visuals_mut().widgets.hovered.weak_bg_fill = Color32::TRANSPARENT;
    child.visuals_mut().widgets.inactive.fg_stroke = Stroke::new(1.0, sx.text);
    // The box is drawn above; the value itself has no frame of its own.
    let wv = &mut child.visuals_mut().widgets;
    for w in [&mut wv.inactive, &mut wv.hovered, &mut wv.active] {
        w.bg_stroke = Stroke::NONE;
        w.bg_fill = Color32::TRANSPARENT;
        w.weak_bg_fill = Color32::TRANSPARENT;
    }
    child.visuals_mut().widgets.hovered.fg_stroke = Stroke::new(1.0, sx.text);
    child.visuals_mut().widgets.active.fg_stroke = Stroke::new(1.0, sx.text);
    if !enabled {
        // Greyed like the other controls (egui's own fading is too light on these colours).
        let ink = Stroke::new(1.0, dim(sx.text));
        let wv = &mut child.visuals_mut().widgets;
        wv.noninteractive.fg_stroke = ink;
        wv.inactive.fg_stroke = ink;
        child.visuals_mut().override_text_color = Some(dim(sx.text));
    }
    child.add_enabled(enabled, egui::DragValue::new(value).range(min..=max).speed(step).max_decimals(decimals).min_decimals(0));
    let up = Rect::from_min_max(pos2(r.max.x - spin_w, r.min.y + 1.0), pos2(r.max.x - 1.0, r.center().y));
    let down = Rect::from_min_max(pos2(r.max.x - spin_w, r.center().y), pos2(r.max.x - 1.0, r.max.y - 1.0));
    for (rect, dir, icon) in [(up, 1.0, "chevron-up"), (down, -1.0, "chevron-down")] {
        let resp = ui.interact(rect, Id::NULL.with(("spin", r.min.x as i32, r.min.y as i32, icon)), if enabled { Sense::click() } else { Sense::hover() });
        if enabled && resp.hovered() {
            p.rect_filled(rect, CornerRadius::same(3), sx.control_hover);
        }
        icons::modern(&p, icon, rect, 12.0, if enabled { sx.text } else { dim(sx.text) });
        if resp.clicked() {
            *value = (*value + dir * step).clamp(min, max);
        }
    }
    (*value - before).abs() > f64::EPSILON
}

fn button(ui: &mut egui::Ui, sx: &Sx, text: &str, enabled: bool) -> egui::Response {
    button_min(ui, sx, text, 0.0, enabled)
}

/// A button at least `min_w` wide.
pub(crate) fn button_min(ui: &mut egui::Ui, sx: &Sx, text: &str, min_w: f32, enabled: bool) -> egui::Response {
    let font = theme::semibold(sx::FONT);
    let tw = ui.painter().layout_no_wrap(text.to_string(), font.clone(), Color32::WHITE).size().x;
    let (r, resp) = ui.allocate_exact_size(vec2((tw + 2.0 * d::button_pad().0).max(min_w), d::control_h()), if enabled { Sense::click() } else { Sense::hover() });
    let p = ui.painter();
    p.rect_filled(r, CornerRadius::same(4), if enabled && resp.hovered() { sx.control_hover } else { sx.control });
    p.rect_stroke(r, CornerRadius::same(4), Stroke::new(1.0, sx.control_border), StrokeKind::Inside);
    p.text(r.center(), Align2::CENTER_CENTER, text, font, if enabled { sx.text } else { dim(sx.text) });
    resp
}

/// The font settings windows use for labels.
pub fn label_font() -> FontId {
    theme::ui(sx::FONT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_needs_every_word_in_any_case() {
        assert!(matches("Capture Show cursor in screenshots", "show CURSOR"));
        assert!(!matches("Capture Show cursor", "cursor region"));
        assert!(matches("anything", "  "));
    }
}
