//! ShareX's Video player (ShareX.Tools/Tools/VideoPlayer): Media Foundation playback filling the
//! window, with ShareX's overlay bar (seek, open, step, play, time, mute, volume, fullscreen)
//! that hides while playing. Spec: docs/port/video-tools-spec.md section 6.

use crate::commands::Dialog;
use crate::sx::Sx;
use crate::vtkit::{self as k, Pick, PickKind, VtRequest};
use egui::{pos2, vec2, Align2, Color32, CornerRadius, Key, Rect as ERect, Sense};
use lx_platform::os::player::Player;
use std::path::{Path, PathBuf};

/// VideoPlayerViewModel.FormatTime: `mm:ss`, or `h:mm:ss` from an hour.
pub fn format_time(seconds: f64) -> String {
    let t = seconds.max(0.0) as u64;
    if t >= 3600 {
        format!("{}:{:02}:{:02}", t / 3600, t % 3600 / 60, t % 60)
    } else {
        format!("{:02}:{:02}", t / 60, t % 60)
    }
}

pub struct VideoPlayerWin {
    pub requests: Vec<VtRequest>,
    player: Option<Player>,
    input: String,
    status: String,
    loading: bool,
    duration: f64,
    position: f64,
    playing: bool,
    volume: f64,
    muted: bool,
    /// The seek slider is held: the position follows the pointer, not the player.
    seeking: bool,
    resume_after_seek: bool,
    texture: Option<egui::TextureHandle>,
    serial: u64,
    last_interaction: f64,
    last_pointer: Option<egui::Pos2>,
    pub fullscreen: bool,
    fullscreen_sent: bool,
    title_sent: String,
    pending_open: Option<PathBuf>,
    /// Tests: no sound.
    pub test_muted: bool,
}

impl Default for VideoPlayerWin {
    fn default() -> Self {
        Self { requests: Vec::new(), player: None, input: String::new(), status: "Open or drop a video to begin".into(), loading: false, duration: 0.0, position: 0.0, playing: false, volume: 1.0, muted: false, seeking: false, resume_after_seek: false, texture: None, serial: 0, last_interaction: 0.0, last_pointer: None, fullscreen: false, fullscreen_sent: false, title_sent: String::new(), pending_open: None, test_muted: false }
    }
}

impl VideoPlayerWin {
    fn has_video(&self) -> bool {
        self.duration > 0.0
    }

    fn sound_off(&self) -> bool {
        self.muted || self.volume == 0.0
    }

    /// The window title (VideoPlayerViewModel.WindowTitle).
    pub fn title(&self) -> String {
        let base = "LawyerX - Video player";
        match Path::new(&self.input).file_name() {
            Some(n) if !self.input.is_empty() => format!("{} - {base}", n.to_string_lossy()),
            _ => base.into(),
        }
    }

    /// The title and fullscreen state when they changed since last asked (for the app's window).
    pub fn window_change(&mut self) -> (Option<String>, Option<bool>) {
        let t = self.title();
        let title = (t != self.title_sent).then(|| {
            self.title_sent = t.clone();
            t
        });
        let fs = (self.fullscreen != self.fullscreen_sent).then(|| {
            self.fullscreen_sent = self.fullscreen;
            self.fullscreen
        });
        (title, fs)
    }

    pub fn picked(&mut self, slot: &str, paths: Vec<PathBuf>) {
        if slot == "open" {
            self.pending_open = paths.into_iter().next();
        }
    }

    /// LoadInputAsync (VPVM:83-118).
    pub fn load(&mut self, path: PathBuf, ctx: &egui::Context) {
        self.player = None;
        self.seeking = false;
        self.resume_after_seek = false;
        self.duration = 0.0;
        self.position = 0.0;
        self.playing = false;
        self.texture = None;
        self.input = path.to_string_lossy().into_owned();
        self.status = "Loading video...".into();
        self.loading = true;
        if !path.is_file() {
            return self.failed("Select a video with a known, finite duration.");
        }
        let ctx = ctx.clone();
        self.player = Some(Player::open(&path, self.volume, self.muted || self.test_muted, move || ctx.request_repaint()));
    }

    fn failed(&mut self, e: &str) {
        self.player = None;
        self.seeking = false;
        self.resume_after_seek = false;
        self.duration = 0.0;
        self.position = 0.0;
        self.loading = false;
        self.texture = None;
        self.status = format!("Windows could not play this video. Check that Windows supports its format and that the Windows media components are installed. {e}");
    }

    /// ShareX's IsPlaybackRequested: playing, or about to play again after a seek.
    fn requested(&self) -> bool {
        self.player.as_ref().is_some_and(|p| p.peek(|s| s.play_requested))
    }

    fn toggle_play(&mut self) {
        if !self.has_video() {
            return;
        }
        let requested = self.requested();
        let Some(p) = &self.player else { return };
        if requested {
            p.pause();
            self.playing = false;
        } else {
            p.play();
        }
    }

    /// Position setter (VPVM:164-171): a seek that keeps playing if playback was asked for.
    fn seek_to(&mut self, t: f64) {
        let resume = !self.seeking && self.requested();
        let Some(p) = &self.player else { return };
        self.position = t.clamp(0.0, self.duration);
        p.seek(self.position);
        if resume {
            p.play();
        }
    }

    fn toggle_mute(&mut self) {
        if self.sound_off() {
            if self.volume == 0.0 {
                self.volume = 1.0;
            }
            self.muted = false;
        } else {
            self.muted = true;
        }
        if let Some(p) = &self.player {
            p.set_volume(self.volume);
            p.set_muted(self.muted || self.test_muted);
        }
    }

    fn sync(&mut self, ctx: &egui::Context) {
        let Some(p) = &self.player else { return };
        let (loaded, duration, position, playing, error, serial) = p.peek(|s| (s.loaded, s.duration, s.position, s.playing, s.error.clone(), s.frame_serial));
        if let Some(e) = error {
            return self.failed(&e);
        }
        if loaded && self.loading {
            self.loading = false;
            self.duration = duration;
            self.status.clear();
            // The player starts playing once it has opened.
            p.play();
        }
        // The engine's position, or the one asked for while a seek is on its way.
        if !self.seeking && loaded {
            self.position = position;
        }
        if loaded {
            self.playing = playing;
        }
        if serial != self.serial {
            self.serial = serial;
            if let Some(b) = p.peek(|s| s.frame.clone()) {
                let img = egui::ColorImage::from_rgba_unmultiplied([b.width() as usize, b.height() as usize], &b.to_rgba());
                match &mut self.texture {
                    Some(t) if t.resolution() == [b.width() as usize, b.height() as usize] => t.set(img, egui::TextureOptions::LINEAR),
                    _ => self.texture = Some(crate::gfx::load_texture(ctx, "video-player-frame", img, egui::TextureOptions::LINEAR)),
                }
            }
        }
    }

    pub fn show(&mut self, ui: &mut egui::Ui, dark: bool) {
        let sx = Sx::of(dark);
        let ctx = ui.ctx().clone();
        let now = ui.input(|i| i.time);
        if let Some(p) = self.pending_open.take() {
            self.load(p, &ctx);
        }
        if let Some(p) = k::dropped(ui).into_iter().next() {
            self.load(p, &ctx);
        }
        self.sync(&ctx);
        // While playing the bar's timer needs frames; otherwise the engine asks when something changes.
        if self.player.is_some() && self.playing {
            ctx.request_repaint_after(std::time::Duration::from_millis(16));
        }
        let full = ui.max_rect();
        let p = ui.painter().clone();
        p.rect_filled(full, 0.0, if self.has_video() { Color32::BLACK } else { sx.bg_main });

        // The video, letter-boxed (click toggles play, as ShareX's VideoClicked).
        let video = ui.interact(full, ui.scope_id().with("vp-video"), Sense::click());
        if let Some(t) = &self.texture {
            let s = t.resolution_vec2();
            let scale = (full.width() / s.x).min(full.height() / s.y);
            let r = ERect::from_center_size(full.center(), s * scale);
            p.image(t.id(), r, ERect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        }
        if !self.has_video() {
            let area = ERect::from_min_max(pos2(full.min.x + 32.0, full.min.y + 32.0), pos2(full.max.x - 32.0, full.max.y - 100.0));
            let w = area.width().min(640.0);
            let g = p.layout(self.status.clone(), k::normal(13.0), sx.text_secondary, w);
            let h = 40.0 + 16.0 + g.size().y + if self.loading { 16.0 + 4.0 } else { 0.0 };
            let top = area.center().y - h / 2.0;
            k::icon(ui, "film", pos2(area.center().x, top + 20.0), 40.0, sx.text_secondary);
            let gw = g.size().x;
            p.galley(pos2(area.center().x - gw / 2.0, top + 56.0), g.clone(), sx.text_secondary);
            if self.loading {
                k::progress(ui, &sx, ERect::from_center_size(pos2(area.center().x, top + 56.0 + g.size().y + 18.0), vec2(160.0, 4.0)), None);
            }
        }

        // The bar.
        let bw = (full.width() - 24.0).clamp(0.0, 500.0);
        let bar = ERect::from_min_size(pos2(full.center().x - bw / 2.0, full.max.y - 12.0 - 72.0), vec2(bw, 72.0));
        let pointer = ui.input(|i| i.pointer.hover_pos());
        if pointer != self.last_pointer {
            if pointer.is_some_and(|pt| full.contains(pt)) {
                self.last_interaction = now;
            }
            self.last_pointer = pointer;
        }
        let over_bar = pointer.is_some_and(|pt| bar.contains(pt));
        let focused = ui.input(|i| i.focused);
        let show_bar = focused && (!self.playing || self.seeking || over_bar || now - self.last_interaction < 3.0);
        if self.playing && !show_bar {
            // Nothing to draw; the timer below brings it back.
        } else if self.playing {
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
        }
        if video.clicked() && !over_bar && self.has_video() && !(show_bar && over_bar) {
            self.last_interaction = now;
            self.toggle_play();
        }
        if show_bar {
            self.bar(ui, &sx, bar, now);
        }

        // Keys (VPW.cs:215-242).
        if !ctx.text_edit_focused() {
            let (ctrl_o, f11, alt_enter, esc, space, left, right, up, down, m, none) = ui.input(|i| {
                let m = i.modifiers;
                (m.command && i.key_pressed(Key::O), i.key_pressed(Key::F11), m.alt && i.key_pressed(Key::Enter), i.key_pressed(Key::Escape), i.key_pressed(Key::Space), i.key_pressed(Key::ArrowLeft), i.key_pressed(Key::ArrowRight), i.key_pressed(Key::ArrowUp), i.key_pressed(Key::ArrowDown), i.key_pressed(Key::M), m.is_none())
            });
            let mut any = true;
            if ctrl_o {
                self.browse();
            } else if f11 || alt_enter {
                self.fullscreen = !self.fullscreen;
            } else if esc && self.fullscreen {
                self.fullscreen = false;
            } else if none && space {
                self.toggle_play();
            } else if none && (left || right) && self.has_video() {
                let t = self.position + if left { -5.0 } else { 5.0 };
                self.seek_to(t);
            } else if none && (up || down) {
                self.volume = (self.volume + if up { 0.05 } else { -0.05 }).clamp(0.0, 1.0);
                if let Some(p) = &self.player {
                    p.set_volume(self.volume);
                }
            } else if none && m {
                self.toggle_mute();
            } else {
                any = false;
            }
            if any {
                self.last_interaction = now;
            }
        }
    }

    fn browse(&mut self) {
        self.requests.push(VtRequest::Pick(Pick::new(Dialog::VideoPlayer, "open", PickKind::File, "Open video\u{2026}").filter("Video files", "*.mp4;*.mkv;*.webm;*.mov;*.avi;*.m4v;*.wmv;*.ts;*.mts;*.m2ts")));
    }

    fn bar(&mut self, ui: &mut egui::Ui, sx: &Sx, bar: ERect, now: f64) {
        let p = ui.painter().clone();
        // Catch clicks on the bar so they don't reach the video below.
        ui.interact(bar, ui.scope_id().with("vp-bar"), Sense::click());
        p.rect_filled(bar, CornerRadius::same(6), Color32::from_black_alpha(0x80));
        let inner = ERect::from_min_max(pos2(bar.min.x + 8.0, bar.min.y + 4.0), pos2(bar.max.x - 8.0, bar.max.y - 4.0));
        let has = self.has_video();
        // Seek slider (padding 5,0).
        let seek_r = ERect::from_min_max(pos2(inner.min.x + 5.0, inner.min.y), pos2(inner.max.x - 5.0, inner.min.y + 30.0));
        let mut pos = self.position;
        let resp = k::slider(ui, sx, seek_r, "vp-seek", &mut pos, 0.0, self.duration.max(0.001), 0.0, has);
        let resp = resp.on_hover_text("Playback position");
        if resp.clicked() && !self.seeking && has {
            // A click without a drag: one seek there.
            self.seek_to(pos);
            self.last_interaction = now;
        } else if resp.drag_started() || (resp.is_pointer_button_down_on() && !self.seeking && has) {
            // BeginSeek: pause, and play again afterwards if playback was asked for.
            self.resume_after_seek = self.requested();
            self.seeking = true;
            if let Some(pl) = &self.player {
                pl.pause();
            }
            self.playing = false;
        }
        if self.seeking {
            // The picture follows the drag (OnPositionChanged seeks while seeking).
            if (pos - self.position).abs() > 1e-6 {
                if let Some(pl) = &self.player {
                    pl.seek(pos);
                }
            }
            self.position = pos;
            self.last_interaction = now;
            if !ui.input(|i| i.pointer.primary_down()) {
                // EndSeek.
                self.seeking = false;
                if let Some(pl) = &self.player {
                    pl.seek(self.position);
                    if self.resume_after_seek {
                        pl.play();
                    }
                }
                self.resume_after_seek = false;
            }
        }
        let row = ERect::from_min_max(pos2(inner.min.x, seek_r.max.y + 2.0), inner.max);
        let button = |ui: &mut egui::Ui, x: f32, id: &str, icon: &str, en: bool, tip: &str| -> bool {
            let r = ERect::from_min_size(pos2(x, row.center().y - 16.0), vec2(32.0, 32.0));
            let resp = ui.interact(r, ui.scope_id().with(("vp-btn", id)), if en { Sense::click() } else { Sense::hover() });
            let p = ui.painter();
            if en && resp.is_pointer_button_down_on() {
                p.rect_filled(r, CornerRadius::same(4), Color32::from_white_alpha(0x55));
            } else if en && resp.hovered() {
                p.rect_filled(r, CornerRadius::same(4), Color32::from_white_alpha(0x30));
            }
            crate::icons::modern(p, icon, r, 13.0, if en { Color32::WHITE } else { Color32::WHITE.gamma_multiply(0.35) });
            resp.on_hover_text(tip).clicked()
        };
        let mut x = row.min.x;
        let mut acts = Vec::new();
        if button(ui, x, "open", "folder-open", true, "Open video\u{2026}") {
            acts.push("open");
        }
        x += 34.0;
        if button(ui, x, "back", "step-back", has, "Previous frame") {
            acts.push("back");
        }
        x += 34.0;
        if button(ui, x, "play", if self.playing { "pause" } else { "play" }, has, if self.playing { "Pause" } else { "Play" }) {
            acts.push("play");
        }
        x += 34.0;
        if button(ui, x, "fwd", "step-forward", has, "Next frame") {
            acts.push("fwd");
        }
        x += 34.0;
        let mut rx = row.max.x - 32.0;
        if button(ui, rx, "fullscreen", if self.fullscreen { "shrink" } else { "expand" }, true, if self.fullscreen { "Exit fullscreen" } else { "Fullscreen" }) {
            acts.push("fullscreen");
        }
        rx -= 2.0 + 60.0;
        let mut v = self.volume;
        let vr = ERect::from_min_size(pos2(rx, row.center().y - 18.0), vec2(60.0, 36.0));
        if k::slider(ui, sx, vr, "vp-volume", &mut v, 0.0, 1.0, 0.0, true).on_hover_text("Playback volume").changed() || (v - self.volume).abs() > 1e-9 {
            self.volume = v;
            if let Some(pl) = &self.player {
                pl.set_volume(v);
            }
        }
        rx -= 2.0 + 32.0;
        if button(ui, rx, "mute", if self.sound_off() { "mute" } else { "volume" }, true, if self.sound_off() { "Unmute" } else { "Mute" }) {
            acts.push("mute");
        }
        let t = format!("{} / {}", format_time(self.position), format_time(self.duration));
        let mid = ERect::from_min_max(pos2(x + 6.0, row.min.y), pos2(rx - 2.0 - 6.0, row.max.y));
        p.text(mid.center(), Align2::CENTER_CENTER, t, k::normal(13.0), Color32::WHITE);
        for a in acts {
            self.last_interaction = now;
            match a {
                "open" => self.browse(),
                "back" | "fwd" => {
                    if let Some(pl) = &self.player {
                        pl.step(a == "fwd");
                        self.playing = false;
                    }
                }
                "play" => self.toggle_play(),
                "fullscreen" => self.fullscreen = !self.fullscreen,
                "mute" => self.toggle_mute(),
                _ => {}
            }
        }
    }

    #[cfg(test)]
    pub fn wait_loaded(&mut self, ctx: &egui::Context) -> bool {
        let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while std::time::Instant::now() < until {
            self.sync(ctx);
            if self.player.as_ref().is_some_and(|p| p.peek(|s| s.frame.is_some())) && !self.loading || self.player.is_none() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        self.sync(ctx);
        self.has_video()
    }

    #[cfg(test)]
    pub fn pause_for_test(&mut self) {
        if let Some(p) = &self.player {
            p.pause();
            p.seek(1.0);
        }
        self.playing = false;
        std::thread::sleep(std::time::Duration::from_millis(400));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_and_titles() {
        assert_eq!(format_time(65.9), "01:05");
        assert_eq!(format_time(3725.0), "1:02:05");
        let mut w = VideoPlayerWin::default();
        assert_eq!(w.title(), "LawyerX - Video player");
        w.input = r"C:\v\clip.mp4".into();
        assert_eq!(w.title(), "clip.mp4 - LawyerX - Video player");
        assert_eq!(w.window_change(), (Some("clip.mp4 - LawyerX - Video player".into()), None));
        assert_eq!(w.window_change(), (None, None));
        w.fullscreen = true;
        assert_eq!(w.window_change(), (None, Some(true)));
    }

    #[test]
    fn mute_toggle_follows_sharex() {
        let mut w = VideoPlayerWin::default();
        w.toggle_mute();
        assert!(w.muted);
        w.toggle_mute();
        assert!(!w.muted);
        w.volume = 0.0;
        w.toggle_mute();
        assert_eq!((w.volume, w.muted), (1.0, false));
    }

    #[test]
    fn a_missing_file_says_why() {
        let mut w = VideoPlayerWin::default();
        w.load(PathBuf::from(r"Z:\no\such.mp4"), &egui::Context::default());
        assert!(w.status.starts_with("Windows could not play this video."));
        assert!(!w.has_video());
    }
}
