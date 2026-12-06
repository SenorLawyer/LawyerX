# Benchmarks

Rule: no speed claim without a number in this file, and no number without the command that
produced it.

## Reference machine

Intel Core i5-14600K (14 cores), 32 GB RAM, AMD Radeon RX 6750 XT driving three 2560x1440
monitors at 125% scale (left, centre primary, right; 165 Hz), Windows 11 build 26300. The Intel
iGPU has no monitors attached. HDR off. All monitors share one scale factor, so mixed-DPI
behaviour is not exercised here.

## Targets

Set before measuring.

| Metric | Target | Stretch |
|---|---|---|
| Hotkey to overlay visible (p95) | 50 ms | 33 ms |
| Selection released to image on clipboard | 20 ms | 10 ms |
| Capture to editor window visible | 100 ms | 50 ms |
| Cold start to ready | 150 ms | 100 ms |
| Idle memory (working set) | 40 MB | 25 MB |
| Idle CPU | 0% | |

## Verdict against the targets (2026-12-04, LawyerX 1.0.0)

From the head-to-head below (three monitors, timed by Windows).

| Metric | Target | Measured | Result |
|---|---|---|---|
| Hotkey to overlay visible (p95) | 50 ms | 13.2 ms on the first monitor, 55.4 ms on all three | **Met** on the first monitor (stretch too); **missed** for all three by 5 ms |
| Selection released to image on clipboard | 20 ms | 3.0 ms median, 4.2 ms p95 | **Met**, stretch (10 ms) too |
| Capture to editor window visible | 100 ms | 22-30 ms (in-app, 2026-12-03) | **Met** |
| Cold start to ready | 150 ms | 134 ms median, launch to ready, timed from outside | **Met**; stretch (100 ms) missed |
| Idle memory | 40 MB | 68 MB private, 78 MB working set | **Missed**: it has grown with the ported features (was 36 / 52 MB) |
| Idle CPU | 0% | 0 ms in 10 s | **Met** |

Working-set misses: about 23 MB is the Direct3D driver, which a GPU-rendered app cannot avoid,
and about 20 MB is per-window interface state (see roadmap).
## Capture paths (`bench/capture-probe`)

`cargo run --release -p capture-probe -- all`. Raw output: `bench/results/`.

| Path | Result |
|---|---|
| GDI BitBlt, all three monitors in one call | 70 ms median (61-78) |
| GDI BitBlt, one monitor | 26-29 ms median |
| D3D11 device creation | 99 ms first, 57 ms second |
| Desktop Duplication: valid frame, all three monitors in parallel | 16.7 ms median, 34 ms p95 (13-38) |
| Desktop Duplication: valid frame, one monitor | 9.8-16.7 ms median |
| Windows.Graphics.Capture cold one-shot, one monitor | 74-82 ms median |
| GPU to CPU readback, full 2560x1440 | 5.1-5.7 ms median |
| GPU to CPU readback, 1280x720 region | 1.4-1.8 ms median |

"Valid frame" means a frame whose `LastPresentTime` is non-zero. The first frame of every new
duplication is empty; the probe's `valid` command measures until a real one arrives. The centre
monitor was showing DRM-protected video during the `valid` run, which duplicates as black by
design and does not affect timing.

## LawyerX, in-app timings

From the app's own log (`<settings home>/logs/lawyerx.log`). The timings start when the command
reaches the app, so they leave out the time for the key press to reach it. Release build,
**one monitor only**: the other two were excluded with `LAWYERX_MONITORS=DISPLAY1` because the
machine was in use. Measured 2026-12-03 with `tools/dev.ps1 -Release`.

| Metric | Result | Runs |
|---|---|---|
| Cold start to ready | 105-120 ms (devices 49-58, renderer 6, overlay window 29, hotkeys and tray 16) | 4 |
| Command to overlay presented | 16-32 ms, median 24 ms | 18 |
| Overlay teardown | 5-7 ms | 18 |
| Region released to image on clipboard (full monitor) | 16-31 ms | 8 |
| Command palette shown | 16.5 ms first time, 0.8 ms after | 2 |
| Region overlay, one frame of one 2560x1440 monitor after the ShareX port (shapes, tessellation, paint; a hovered window, screen crosshair, magnifier; with and without three picked areas) | median 0.19-0.23 ms, p95 0.9 ms (`cargo test --release bench_overlay_draw -- --ignored`, offscreen, 2026-12-03) | 300 each |
| Editor window opened and drawn | 22-30 ms | 4 |
| PNG encode and write, 2560x1440 | 28-76 ms (off the interface thread) | 8 |
| Text recognition of a 2560x1440 capture | 111-216 ms (off the interface thread; before bands, see Text recognition below) | 6 |
| Upload to a local server, 650 KB | 21 ms | 1 |
| Recording finalised after stop | 41-55 ms | 2 |
| GIF conversion, 2.4 s of 800x450 at 15 fps | 471 ms, 349 KB | 1 |
| Recording CPU, 1280x720 at 60 fps, hardware H.264 | 6.8% of one core, 0 dropped frames | 1 |

### All three monitors, nothing on screen

Measured 2026-12-03 with no window shown and no input (other work was running on the
machine). The settings folder was temporary, there was no tray icon (`LAWYERX_TEST_NOTRAY`), and
the release build was used.

| Metric | Result | Runs |
|---|---|---|
| Launch to ready, timed from outside | first 702 ms (cold file cache), then median 188 ms (161-204); 105 ms (98-111) after moving overlay windows behind ready | 11 + 10 |
| Launch to ready, in-process | median 159 ms (137-174); 76 ms (72-79) after that change | 10 + 10 |
| Overlay windows created, after ready | median 75 ms (three monitors) | 10 |
| Idle, 5 s after start | 52 MB working set, 36 MB private, 30 threads | 1 |
| CPU over 30 s idle | 0 ms | 1 |
| After an all-screens capture (7680x1440), saving off | 80 MB private while the capture is kept for "edit last"; 38 MB once it is released (2 min) | 1 |
| Executable | 12.7 MB, one file, with ShareX's 557 icons embedded (was 11.1 MB before them; ShareX 22.5 install: 571 MB in 1,763 files) | |

### Release to clipboard, by stage (`release_path`, headless)

`cargo test -p lx-platform --release release_path -- --ignored --nocapture`. Primary monitor
2560x1440 (physical pixels), 25 runs each, 2026-12-03. Reads the screen only; the clipboard is
not touched.

| Stage | Before | After |
|---|---|---|
| Read back a full monitor on release | 7.19 ms median, 9.32 p95 | 3.89 ms median, 4.31 p95 (staged while selecting); then 1.54 ms median, 1.70 p95 (rows copied by four cores) |
| Read back a half-size region | 2.25 ms median, 4.79 p95 | 0.99 ms median, 1.22 p95; then 0.80 ms |
| Staging the frame, once per overlay | | 0.29 ms of CPU, after every monitor is shown |
| Magnifier colour per pointer move | a 1x1 texture and a GPU wait | 0.00 ms (memory read) |
| All three monitors into one 7680x1440 image (`compose_all`, staged frames) | 20.87 ms (each monitor read into its own image, then pasted) | 6.51 ms (written straight into place) |
| Building CF_DIB for the clipboard | 3.44 ms on release | 0 on release: promised, then made real on the next turn of the event loop, where it now takes 1.45 ms (rows flipped by four cores; was 3.05 ms) |

Correction: a first run of this benchmark reported 1.93 ms for the staged full monitor. The test
process was not DPI aware, so the monitor rectangle (2048x1152) did not match the surface
(2560x1440) and the staging copy silently did nothing. The benchmark now sets DPI awareness as
the app does, asserts that the sizes agree, and `prepare_readback` refuses mismatched sizes.
### PNG encoding (`png_speed`, headless)

`cargo test -p lx-platform --release png_speed -- --ignored --nocapture`. Real screen content,
12 runs each, 2026-12-03, other work running on the machine (so the parallel numbers are, if
anything, pessimistic).

| Image | png crate, Fast, one core | Parallel strips (`fastpng.rs`) | File size |
|---|---|---|---|
| 1280x720 region | 6.19 ms median | 3.54 ms | same (755 KB) |
| One 2560x1440 monitor | 23.76 ms | 6.79 ms (3.5x) | same (2.4 MB) |
| All three monitors, 7680x1440 | 63.69 ms | 13.25 ms (4.8x) | same (5.8 MB) |

Real deflate in the same strips (miniz, `Mode::Deflate`), same captures, 2026-12-03:

| Image | Fixed code | Deflate 1 | Deflate 3 | Deflate 6 |
|---|---|---|---|---|
| 2560x1440 | 6.05 ms, 2613 KB | 12.82 ms, 2855 KB | 20.39 ms, 2559 KB | 47.03 ms, 2467 KB |
| 7680x1440 | 11.98 ms, 5047 KB | 22.52 ms, 5557 KB | 41.17 ms, 4913 KB | 106.02 ms, 4732 KB |

On screen content the fixed code is within 2-6 % of deflate 6 at an eighth of the time, so it
stays the default. Deflate (level 9, parallel) is what `PngEffort::Small` now uses.

### GIF conversion (headless)

Decoding the recording and encoding the GIF, as after Ctrl+Shift+PrtSc. 2026-12-03, other work
running on the machine.

| What | Before | After |
|---|---|---|
| 5 s 1280x720 test clip (ffmpeg `testsrc2`, constant motion), 15 fps, 960 wide: decode + GIF | 1229-1664 ms | 737-762 ms, byte-identical GIF |
| Decoding alone, same clip | 844-924 ms | 326-385 ms |
| GIF encoding, 60 frames 1280x720 mostly full-frame changes (`clip_speed_one_core_vs_all`) | 1592 ms on one core | 385 ms on all cores (4.1x), byte-identical |

Second round (`gif_conversion`, `gif_frame_steps`, `clip_speed_one_core_vs_all`; same 5 s clip, 76
GIF frames at 960 wide; the machine was busier, so the in-turn baseline measured 652-926 ms):

| Change | Effect |
|---|---|
| Decoding on its own thread, frames handed over through a short queue (`decode_overlapped`) | Encoder and decoder no longer take turns; the GIF is byte-identical. Queue depth 2-32 made no difference |
| NeuQuant sample factor 10 -> 20 | Palette learning 38-50 -> 17-24 ms per 1280x720 frame, for 0.3 dB less colour accuracy (35.56 -> 35.21 dB screen content, 32.33 -> 32.05 dB photo) |
| Runs of one colour skip the colour lookup | Palette + mapping for a frame 54 -> 32 ms in all |
| Shrinking frames (1280 -> 960 wide) split across cores | 3.1 -> 1.4-1.8 ms per frame; it ran in order for every frame |
| **Decode + GIF, the app's path** | **478-493 ms** (one 597 ms outlier), against 652-926 ms in turn: the encoder now spends 330 ms and waits about 130 ms for frames, so decoding (about 350 ms) is the limit |

Then the decode loop itself (`LX_DECODE_STATS=1` with `gif_conversion`, which prints the loop's
parts): reading frames from the decoder took 47-74 ms of a 322 ms loop; locking each frame's buffer
with `IMFMediaBuffer::Lock` made Media Foundation copy the decoder's two-dimensional buffer into a
contiguous one, for every decoded frame and again for every converted one. `Lock2DSize` lends the
decoder's memory instead: loop 322 -> 187-197 ms, decoding alone 338-410 -> 260-279 ms, pixels
unchanged (`unaligned_width_decodes_without_shearing` compares against ffmpeg). Setting up the reader
costs 47-55 ms of each conversion.

Where decode time went (`decode_formats`): reading the clip as the decoder's own NV12 took 93-117
ms; Media Foundation's RGB32 conversion added 520-670 ms. LawyerX now converts NV12 itself (0.78
ms per 720p frame across cores, `yuv_speed`), only for frames the GIF uses. GIF frames are
palettised and LZW-compressed in parallel batches; the change detection stays in order.

### Beautify (headless)

`cargo test -p lx-core --release beautify_speed -- --ignored --nocapture`: 2560x1440 to 2688x1568
with shadow. First version 108.2 ms (float buffer, full-resolution blur); then 16.1 ms (shadow blurred
at quarter resolution and sampled back, 8-bit output, interior rows copied, rows across cores); now
9.6 ms median (background and shadow drawn only where they show: rows the image fully covers get them
in the margins only). Output identical (`output_fingerprint`).

### Windows' first frames (`first_frames`, headless)

`cargo test -p lawyerx --release first_frames -- --ignored --nocapture`: a fresh interface context
drawn offscreen (glyphs and icons rasterised), then the next frame. 2026-12-03.

| Window | First frame | Next |
|---|---|---|
| Main window | 6.9-7.6 ms | 0.19 ms |
| Hotkey settings / Task settings / History | 4.6 / 3.9 / 3.2 ms | 0.1-0.3 ms |
| Editor | 5.8-6.8 ms | 0.94 ms |
| Card after a 2560x1440 capture | 7.5 ms, now 3.1 ms | 0.04 ms |

The card's first frame makes an 800x450 thumbnail of the capture on the interface thread. That box
filter now works out its columns once and splits rows across cores (`thumbnail_speed`: 5.87 -> 1.47
ms), with identical pixels (`thumbnail_matches_the_per_pixel_box_filter`); history thumbnails use
it too.

### JPEG encoding (`jpeg_speed`, headless)

`cargo test -p lx-core --release jpeg_speed -- --ignored --nocapture`: a 2560x1440 screen-like
image (panels, text strokes, a photo area) at quality 85, 2026-12-03.

| Version | Median | Size |
|---|---|---|
| jpeg-encoder, one core | 28.08 ms | 701 KB |
| ... with its AVX2 code turned on (`simd`, checked at run time) | 22.29 ms | 701 KB |
| ... strips of MCU rows on every core, joined with restart markers | 4.37 ms | 701 KB |

The joined file is byte for byte what the encoder writes in one pass with the same restart
interval (`parallel_jpeg_matches_one_pass`, odd sizes, 4:2:0 and 4:4:4, a 9000 px wide image).

### Text recognition (headless)

`cargo test -p lx-platform --release timing_full_screen -- --nocapture` (2560x1440, 1543 words
rendered in four columns) and `ocr_parallel_probe -- --ignored`, 2026-12-03. Windows' OCR engine
uses one core: one full-screen pass took 228-239 ms of wall time and 203-250 ms of CPU time.

| Image | One pass | Bands on threads (now) |
|---|---|---|
| 2560x1440, read at 1x | 240-257 ms | 99-103 ms (4 bands) |
| 2560x1440, forced 2x | 554 ms | 243 ms |
| 900x200 selection, 2x | 17.7-18.3 ms | same (stays one pass) |

Probe, wall time by band count: 2 bands 145 ms, 4 bands 100 ms, 6 bands 96 ms, 8 bands 90 ms; so at
most 4. The bands cost about 60% more CPU in all, so history indexing, which nobody waits on, stays
one pass (`recognize_in_background`). Lines are put back in one pass's reading order; tests compare
word for word against one pass on four layouts (four columns with a heading on a seam, one column,
sidebar beside headed sections, two columns with a full-width footer) at 1x and 2x.

### Rotated monitors (`rotated_capture`, headless)

`cargo test -p lx-platform --release rotated_capture -- --ignored --nocapture`, on the 2560x1440
primary as if it were turned (2026-12-03). A rotated monitor's duplicated surface arrives unrotated,
so rotated monitors used GDI until now.

| Step | Median |
|---|---|
| Old: GDI capture of the whole monitor | 30.61 ms |
| New: ordinary duplication capture (first-frame wait as in the hotkey table below), plus the turn: | |
| &nbsp;&nbsp;turn on the GPU (one triangle, bit-exact) | + 2.08 ms |
| &nbsp;&nbsp;turn on the CPU (tiled, all cores; fallback when shaders cannot be made) | + 14.32 ms |
| Compiling the GPU shaders, once per device, on the first rotated capture | 6.09 ms |

The CPU turn itself (`rotation_speed` in lx-core): 18.03 ms pixel by pixel, 3.25 ms tiled across
cores. The editor's Rotate uses the same code.

### Hotkey path, other work (`hotkey_path`, `first_frame`)

| Step | Median |
|---|---|
| First real duplication frame after starting | 6.65 ms (one 165 Hz refresh) |
| Same, with the compositor nudged by a 1x1 window move | 6.85 ms: no gain, idea dropped |
| Display enumeration (cached) | 0.00 ms |
| Listing windows for click-to-snap | 0.51 ms |

`first_frame` leaves out captures that fell back to GDI, so it never shows a wait for the deadline.
`all_monitors_first_frame` counts them and times every monitor the way the hotkey path does
(`cargo test -p lx-platform --release all_monitors_first_frame -- --ignored --nocapture`). On a second
machine (Ryzen 7 9800X3D, RTX 5070, a 2560x1440 300 Hz monitor and a 1080x1920 portrait one,
2026-12-05, in use): first monitor 7.4 ms, both 9.8 ms median, no fallbacks; the 1x1 colour read of a
not-yet-staged frame 0.59 ms. A sleeping display composes nothing, so duplication has no frame at
all and every capture waits out the 120 ms deadline and uses GDI; benchmarks must keep the display on.

### Showing the overlay windows (2026-12-05)

Measured on the second machine above, in use, release build, `LAWYERX_TEST_NOFOCUS`; in-app log,
`lawyerx region` then `cancel`, two alternating rounds of 20 per build.

Where the time went, per monitor: winit's `set_visible(true)` took 5-12 ms per overlay window, and the
next monitor's frame was not even polled until it returned. It activates every show after a window's
first (so the overlay windows took the focus from each other in turn), and every show and hide also
rewrites the window styles and sends a frame recalculation. Overlay windows are now shown with one
`SetWindowPos` (no activation, no redraw or erase; the cursor's monitor still takes the focus) and
hidden with `ShowWindow` (which hands the focus back, as before): about 2 ms per show.

The warm-up frame drawn when the overlay windows are made used egui's default input (scale 1) and one
line of text in a font the overlay does not use, so the first capture after start made every glyph
and icon again on each monitor. It now draws a real opening frame (`overlay::warm_up`) with the
window's own input. `cargo test -p lawyerx --release overlay_first_frame -- --ignored --nocapture`
(2560x1440 at 125%): first overlay frame 1.94 ms -> 0.26 ms (next frames 0.24-0.50 ms either way).

| In-app, median (p95) | Before | After |
|---|---|---|
| Command to overlay on the first monitor | 12.8 / 13.3 ms (16.6 / 33.9) | 9.4 / 9.8 ms (12.5 / 12.8) |
| Command to overlay on both monitors | 20.3 / 18.3 ms (28.7 / 39.0) | 12.4 / 12.8 ms (15.9 / 15.6) |
| Overlay teardown | 11.7 / 10.7 ms (17.3 / 24.7) | 6.9 / 7.6 ms (11.3 / 13.0) |
| First overlay after start-up, first / both monitors (8 starts each) | 20.9 / 29.7 ms (max 39.8 / 59.0) | 15.7 / 21.3 ms (max 24.3 / 30.4) |

Timed from outside (`latency overlay --exe ... --arg region`, which includes starting the
`lawyerx region` process): both monitors 39.3 / 42.8 ms median before, 36.9 / 40.1 ms after; the
p95 was 2,010 / 529 ms before (one or two runs per 20 took half a second or more) and 48.1 / 47.3 ms
after. Not yet measured on the reference machine's three monitors.

Tried and dropped: a third swap-chain buffer and the tearing flag for the overlay. On the RTX 5070
`Present` never blocked either way (0.09 ms). On an RTX 2060 SUPER at 60 Hz each overlay frame after
the first blocked in `Present` for 11-17 ms; that remains to be fixed and checked there.

### Size and memory (2026-12-05)

Same machine, two monitors (125%), RTX 5070. Nothing drawn differently and nothing slower: the
fonts, icons, sounds and code paths are the same; only how they are stored or sized changed.

| On disk | Before | After |
|---|---|---|
| `lawyerx.exe`, release profile | 21.96 MB | 19.1-19.5 MB (thin LTO's inlining moves a few hundred KB between builds) |
| `lawyerx.exe` as packaged (`tools/package.ps1`, now the `dist` profile) | 21.96 MB | 17.40 MB |
| `lx.exe` | 1.45 MB | 1.18 MB |
| `lawyerx.exe` zipped (main's release build 22.44 MB, against the packaged one) | 9.24 MB | 8.12 MB |

Where it came from:

- ShareX's icon packs (1.56 MB of SVG) are deflated by build.rs in blocks of about 32 KB (0.22 MB);
  finding an icon reads only the names, drawing one inflates its block once, and the rasterised
  texture is what stays cached (`icons.rs`). -0.67 MB.
- Web requests use Windows' own TLS (schannel) and certificate store instead of rustls, ring and
  bundled roots, as ShareX does through .NET; rustls stays elsewhere. -1.24 MB. Checked against
  GitHub with `cargo test -p lawyerx --release the_dev_build_downloads -- --ignored`.
- The 256 px image of the program icon is a PNG instead of a 270 KB BMP (in both programs), the emoji
  catalog is deflated (482 -> 36 KB), and ShareX's four sounds are packed losslessly (436 -> 170 KB;
  `packed.rs`, its tests compare them byte for byte with the originals). -0.98 MB.
- The package is built with the `dist` profile (the whole program optimised as one unit). -1.65 MB.

Kept on purpose: egui's built-in fonts (0.8 MB; the interface's look must not depend on them being
gone) and jpeg-encoder's colour-type variants (0.3 MB; calling it another way loses its AVX2 colour
conversion).

| Idle memory, `-silent` / main window open (median of 3, private) | main (5b66942) | With the overlay warm-up above | After |
|---|---|---|---|
| Idle | 57.8 / 71.7 MB | 71.6 / 87.7 MB | 59.6 / 65.5 MB |

The overlay warm-up made the overlay windows' glyph atlases full width (below); against main, the
warm overlay windows still cost 1.8 MB more for their faster first frame.

`max_texture_side` (16384) also sets the width of each window's glyph atlas in egui, which grows
by doubling its height. Every window's atlas was 16384 px wide, 2-16 MB each on the CPU (and again on
the GPU) for a few hundred glyphs. Interface windows now use 2048 (2048 x 2048 holds thousands of
glyphs at interface sizes; egui empties and refills a full atlas by itself), the overlay 4096 for
annotation text, the editor its 16384 for text at any size and zoom. Images still go up to 16384
(`gfx::MAX_TEXTURE_SIDE`). `cargo test -p lawyerx --release overlay_context_memory -- --ignored
--nocapture`: one warm overlay window's context 5.2 MB -> 2.2 MB. The segment heap
(`lawyerx.manifest`) saves another 0.6-2 MB, with no difference beyond noise in overlay latency
(both monitors 11.7 / 12.8 ms before, 13.0 / 11.1 ms after), frame time or start-up.

What is left at idle is mostly the graphics driver: creating the Direct3D device costs 49 MB
private on this RTX 5070 (`memprobe`), and it is what lets the first capture start at once.

### Start-up (`bench/startup.ps1`, headless)

`.\bench\startup.ps1 -Runs 10`: release build, temporary settings with every hotkey cleared, no
tray, nothing shown. 2026-12-03, three monitors.

| Version | In-app, launch to ready | Timed from outside |
|---|---|---|
| Device, renderer, fonts, hotkeys in sequence | median 76.6 ms (69.6-107.1) | about 112 ms |
| Device on its own thread from the first line of `main` | median 67.4 ms (61.5-76.3) | about 113 ms |
| ... and shaders compiled beside the driver loading | median 55.5 ms (51.5-62.0) | about 98 ms |

The device (driver loading) is now the whole critical path: fonts, history and hotkeys finish
inside its shadow, and the main thread waits about 36 ms for it.

### What the warm overlay windows cost (`bench/idle.ps1`)

Idle, three monitors, release build, 2026-12-03: 51.8 MB working set and 36.1 MB private with the
three overlay windows created and warmed; 43.7 MB and 32.1 MB without them (`LAWYERX_TEST_NOWARM`).
So the three windows, their swap chains and interface contexts cost about 8 MB of working set and 4 MB
private in all; sharing one interface context between them would save only part of that.

### Command-line capture (`lx capture`, nothing on screen)

A new process each time. Timed from outside (PowerShell, median of 8, 2026-12-03); starting and
ending a process alone (`lx --help`) costs 19 ms.

| Area | Before: graphics device + duplication | Now: GDI, no device |
|---|---|---|
| 1280x720 region | 121 ms | 52 ms |
| One 2560x1440 monitor (`monitor 2`) | 178 ms (the device was created twice: once to list monitors) | 86 ms |
| All three monitors, 7680x1440 | 193 ms | 185 ms (a tie: GDI reads are serialised, about 30 ms per monitor) |

Why (`cargo test -p lx-platform --release gdi_paths -- --ignored --nocapture`, warm): listing
monitors without a device 0.63 ms; GDI 64x64 4.2 ms, 1280x720 10.7 ms, one monitor 32 ms, every
monitor 86-94 ms whether in one call, in turn or on a thread each. Creating a device costs 50-100 ms
before duplication can even start, so a one-shot process is better off with GDI. The app keeps its
device and uses duplication.

### Memory, by stage (`memprobe`, headless)

`cargo test -p lawyerx --release memprobe -- --ignored --nocapture`. Figures are private bytes.

| Stage | Change |
|---|---|
| Direct3D device (driver) | +22-27 MB (+49 MB on an RTX 5070, 2026-12-05) |
| Renderer | +2-3 MB |
| Each window's interface context, text drawn | +0.4 to +8 MB (7 contexts: about 20 MB); about 2 MB since glyph atlases are 2048 wide (2026-12-05) |
| A 2560x1440 GPU surface | +15 MB, given back on close (it was kept before the fix) |
| Editor on a 2560x1440 capture | +29 MB, all 29 MB given back on close (none before) |

Before the fix, closed windows' GPU memory stayed charged to the process, because the driver
pools freed allocations. `Gfx::release_unused` now waits for the GPU to finish, then calls
`IDXGIDevice3::Trim`. Textures are uploaded through a staging copy, because textures created
with initial data were never handed back.

In the running app, before that fix (one monitor):

| State | Working set / private |
|---|---|
| Idle, 4-6 s after start | 44 MB / 29 MB |
| After a capture, card closed | 72 MB / 58 MB |
| Editor open on a 2560x1440 capture | 103 MB / 106 MB |
## Head-to-head with ShareX 22.5.0

Measured 2026-12-04 with `bench/compare.ps1 -Run`, LawyerX 1.0.0 against ShareX 22.5.0 (report:
`bench/results/compare-2026-12-04.md`). i5-14600K, RX 6750 XT, three 2560x1440 monitors at 125%,
Windows 11 build 26300.

How it is measured, the same for both apps:

- Each app is driven from outside: a real key press (SendInput), or its own command line.
- Each is timed by Windows, not by itself. "Overlay visible" is the compositor's present time of the
  first frame in which most of a monitor changed **and** the app's own window is the one shown there.
  "On the clipboard" is the clipboard sequence number changing after the mouse button is released.
- Both run ShareX's default after-capture steps: copy to the clipboard, save the file, show the
  notification. Uploads are blocked. ShareX runs with `-sandbox` (its defaults; your settings are not
  read), and LawyerX runs with a temporary settings folder.
- 20 runs each (cold start: 5 runs, the app ended before each). The tables give medians, with the
  95th percentile in brackets; the first run after idle is reported apart.

| What you wait for | LawyerX | ShareX | LawyerX is |
|---|---|---|---|
| Hotkey to region overlay on all 3 monitors | 44.1 ms (p95 55.4) | 122.8 ms (p95 141.8) | 2.8x faster |
| Hotkey to region overlay on the first monitor | 10.3 ms (p95 13.2) | 121.8 ms (p95 140.8) | 12x faster |
| Selection release to image on the clipboard | 3.0 ms (p95 4.2) | 98.2 ms (p95 129.4) | 33x faster |
| Command line to overlay on all 3 monitors (`lawyerx region`, `ShareX -RectangleRegion`) | 54.2 ms (p95 69.5) | 186.4 ms (p95 226.6) | 3.4x faster |
| Cold start to overlay on all 3 monitors (app not running) | 213 ms (p95 257) | 1,350 ms (p95 1,435) | 6.3x faster |

| What it costs | LawyerX | ShareX | LawyerX is |
|---|---|---|---|
| Memory while idle (working set / private) | 77.5 MB / 68.2 MB | 295.7 MB / 241.2 MB | 3.8x smaller |
| Memory after the run: about 70 overlays, 21 captures saved (working set / private) | 96.8 MB / 103.8 MB | 520.8 MB / 438.3 MB | 5.4x smaller |
| CPU used in 10 s idle | 0 ms | 0 ms | the same |
| Size on disk | 23.4 MB (two programs, no runtime) | 570.7 MB (install folder) | 24x smaller |

What the numbers say:

- What you notice most, the image on the clipboard after you let go, is 33x faster, and it stays
  under 5 ms in every run.
- LawyerX's overlay is on the first monitor in about 10 ms, then reaches the other two by 44 ms.
  ShareX shows one window over all three monitors at once, at about 122 ms. LawyerX is faster
  everywhere, but its later monitors are the part worth improving (see roadmap).
- ShareX's first cold start needs about 1.3 s before its overlay shows; LawyerX's 0.2 s.

Earlier report retracted: the 2026-12-03 comparison counted any large screen change as the
overlay, so another app redrawing a monitor (a video, an IDE) could be read as LawyerX's or ShareX's
overlay. That made LawyerX's times too low (a 2.8 ms "first monitor" median) and ShareX's single
cold start unusable. It also let LawyerX skip saving while ShareX saved, and lost 7 of ShareX's 15
clipboard runs to a drag that began before ShareX's window took input. All four are fixed in the
harness; the numbers above replace it.

## Not measured yet

- Selection frame pacing while dragging.
- HDR, mixed DPI, rotated monitors, monitors on two GPUs: none available on the reference machine
  in its current setup.
