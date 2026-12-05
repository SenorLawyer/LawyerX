//! Where does memory go? A headless probe, run on demand:
//! `cargo test -p lawyerx --release memprobe -- --ignored --nocapture --test-threads=1`

#[cfg(test)]
mod tests {
    use crate::editor::{Editor, Gpu};
    use crate::gfx::Painter;
    use crate::theme;
    use egui::{pos2, vec2, Rect};
    use lx_core::Bitmap;
    use lx_platform::os::Gfx;
    use std::sync::Arc;
    use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX};
    use windows::Win32::System::Threading::GetCurrentProcess;

    fn private_mb() -> f64 {
        let mut c = PROCESS_MEMORY_COUNTERS_EX::default();
        unsafe {
            let _ = GetProcessMemoryInfo(GetCurrentProcess(), &mut c as *mut _ as *mut _, std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32);
        }
        c.PrivateUsage as f64 / 1048576.0
    }

    fn frame(ctx: &egui::Context, size: egui::Vec2, painter: &mut Painter, surface: &mut crate::gfx::Surface, ui_fn: impl FnMut(&mut egui::Ui)) {
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), size)), ..Default::default() };
        let mut out = ctx.run_ui(input, ui_fn);
        let prims = ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point);
        painter.paint(surface, [0.0; 4], out.pixels_per_point, &prims, &mut out.textures_delta).unwrap();
    }

    #[test]
    #[ignore = "measurement, run on demand"]
    fn memprobe() {
        let mut last = private_mb();
        let mut step = |label: &str| {
            let now = private_mb();
            eprintln!("{label:<52} {now:>7.1} MB  ({:+.1})", now - last);
            last = now;
        };
        step("baseline (test process)");
        let gfx = Gfx::new().unwrap();
        step(&format!("graphics devices ({})", gfx.devices().iter().map(|d| d.name.as_str()).collect::<Vec<_>>().join(", ")));
        let d = gfx.device(0);
        let mut painter = Painter::new(&d.device, &d.ctx).unwrap();
        step("painter");
        let fonts = theme::Fonts::load();
        step("fonts mapped");
        let text = "Drag region Click window C copy colour Esc cancel 0123456789 × #ABCDEF Capture History Settings";
        let mut contexts = Vec::new();
        for n in 0..7 {
            let ctx = egui::Context::default();
            theme::install(&ctx, &fonts, true);
            let mut surface = painter.create_offscreen(64, 64).unwrap();
            frame(&ctx, vec2(64.0, 64.0), &mut painter, &mut surface, |ui| {
                for size in [11.0, 12.0, 13.0, 16.0, 18.0] {
                    ui.painter().text(pos2(0.0, 0.0), egui::Align2::LEFT_TOP, text, theme::ui(size), egui::Color32::WHITE);
                }
                ui.painter().text(pos2(0.0, 0.0), egui::Align2::LEFT_TOP, text, theme::mono(12.0), egui::Color32::WHITE);
            });
            contexts.push((ctx, surface));
            step(&format!("egui context {} with text drawn", n + 1));
        }
        let big = painter.create_offscreen(2560, 1440).unwrap();
        step("one 2560x1440 render target");
        drop(big);
        gfx.release_unused();
        step("...released, flushed and trimmed");
        let base = Arc::new(Bitmap::filled(2560, 1440, [40, 40, 40, 255]));
        step("2560x1440 bitmap (14 MB expected)");
        {
            let tex = lx_platform::os::gfx::texture_from_bgra(&d.device, 2560, 1440, base.bgra()).unwrap();
            step("texture uploaded with initial data");
            drop(tex);
            gfx.release_unused();
            step("...released, flushed and trimmed");
        }
        {
            let mut s = painter.create_offscreen(64, 64).unwrap();
            let ids = painter.upload_bgra_pair(&mut s, 2560, 1440, base.bgra()).unwrap();
            step("texture pair registered with a surface");
            s.free_texture(ids[0]);
            s.free_texture(ids[1]);
            drop(s);
            gfx.release_unused();
            step("...released, flushed and trimmed");
        }
        let ctx = egui::Context::default();
        theme::install(&ctx, &fonts, true);
        let mut surface = painter.create_offscreen(1600, 1000).unwrap();
        step("1600x1000 surface for the editor");
        let mut editor = Editor::new(base.clone(), "probe".into(), true);
        for _ in 0..3 {
            let p = &painter;
            let s = &mut surface;
            let e = &mut editor;
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1600.0, 1000.0))), ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| {
                let mut gpu = Gpu { painter: p, surface: &mut *s };
                e.ui(ui, &mut gpu);
            });
            let prims = ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point);
            painter.paint(&mut surface, [0.0; 4], out.pixels_per_point, &prims, &mut out.textures_delta).unwrap();
        }
        step("editor on that image, drawn");
        drop(editor);
        drop(surface);
        drop(ctx);
        gfx.release_unused();
        step("editor closed and device flushed");
        drop(contexts);
        gfx.release_unused();
        step("all contexts dropped");
    }

    /// What one warm overlay window's interface context costs, by the side of its glyph atlas
    /// (gfx::ATLAS_*): the overlay warm-up drawn at 125% on a 2560x1440 monitor.
    #[test]
    #[ignore = "measurement, run on demand"]
    fn overlay_context_memory() {
        let gfx = Gfx::new().unwrap();
        let d = gfx.device(0);
        let mut painter = Painter::new(&d.device, &d.ctx).unwrap();
        let fonts = theme::Fonts::load();
        let scale = 1.25;
        let m = lx_platform::MonitorInfo { id: "M".into(), rect: lx_core::Rect::new(0, 0, 2560, 1440), scale, primary: true, hdr: false, refresh_hz: 60.0 };
        for atlas in [crate::gfx::ATLAS_UI, crate::gfx::ATLAS_OVERLAY, crate::gfx::ATLAS_EDITOR] {
            let before = private_mb();
            let mut kept = Vec::new();
            for _ in 0..4 {
                let ctx = egui::Context::default();
                theme::install(&ctx, &fonts, true);
                let mut surface = painter.create_offscreen(64, 64).unwrap();
                let mut input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(2560.0 / scale, 1440.0 / scale))), max_texture_side: Some(atlas), ..Default::default() };
                input.viewports.entry(egui::ViewportId::ROOT).or_default().native_pixels_per_point = Some(scale);
                let mut out = ctx.run_ui(input, |ui| crate::overlay::warm_up(ui, &m));
                let prims = ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point);
                painter.paint(&mut surface, [0.0; 4], out.pixels_per_point, &prims, &mut out.textures_delta).unwrap();
                kept.push((ctx, surface));
            }
            eprintln!("overlay context, atlas {atlas:>5}: {:+.2} MB private each", (private_mb() - before) / 4.0);
            drop(kept);
            gfx.release_unused();
        }
    }
}
