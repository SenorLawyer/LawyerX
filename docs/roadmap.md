# Roadmap

Updated 2026-12-03.

## Works today (Windows)

- **Interface:** ShareX's: main window with its left menu and task list (thumbnails or list with
  preview), tray menu, Hotkey / Application / Task / Custom uploader settings, History, Image
  history, About. ShareX's icons throughout. Dark and light themes.
- **Capture:** region overlay on every monitor (frozen GPU frame, window snapping, round magnifier,
  ShareX info labels, F1 hotkey list), active window, entire screen, any monitor or window, last
  region, active monitor, screenshot delay, scrolling capture, auto capture. GDI fallback.
- **After capture:** copy (promised instantly, made real a moment later), save as PNG, JPEG or
  automatic, ShareX naming patterns, history with recognised text, upload (ShareX `.sxcu`), open URL,
  editor, pin, beautify, OCR, copy file or path, show in Explorer, toast.
- **Editor:** select, rectangle, ellipse, freehand, line, arrow, text, step, blur, pixelate, redact,
  highlight, crop; colour and thickness; undo and redo (also past rotations); Image menu (rotate,
  flip, beautify); OCR; find sensitive information; save, copy, upload, pin.
- **Recording:** MP4 (hardware H.264, optional system audio) and GIF (parallel encoder).
- **Tools:** screen colour picker, ruler, OCR, scan QR code, QR code from clipboard text, pin region
  and pin file, image editor on a file, upload file and upload from clipboard.
- **Pins:** drag, wheel zoom, right-click menu (copy, save, edit, upload, OCR, original size, close).
- **Hotkeys** for captures and every tool (workflows), and a command palette with every command and
  every past capture.
- **Windows integration:** Explorer right-click entries, `lawyerx --edit-file/--upload-file/--pin-file`,
  start with Windows, single instance, `lx.exe` console tool.

## How it has been checked

- 187 automated tests (39 more ignored ones are benchmarks or need a screen). The editor, palette
  and other windows are driven with synthetic input against a real Direct3D device, rendered
  offscreen, and checked by eye from `shots.rs` renders.
- Six independent code reviews on 2026-12-03, with 9, 16, 7, 12, 0 and 0 defects found (the last two
  covered this round's speed work: rotated monitors, `lx` without a device, parallel OCR, JPEG, GIF,
  video decoding, thumbnails, clipboard and readback copies). Every confirmed defect has been fixed.
- Headless benchmarks: `bench/all.ps1` (see benchmarks.md).
- **Not yet exercised by hand**, because the machine was in use by other work: everything in
  handtest.md (real mouse and keyboard, the tray, Explorer entries, scrolling capture, recording
  with sound), and the ShareX comparison (`bench/compare.ps1 -Run`).

## Next, in order

1. The hand test and `bench/compare.ps1 -Run` when every screen can be used.
2. HDR capture path (FP16 duplication, tone-mapped with the display's SDR white level). Needs an
   HDR display turned on to verify.
3. Signed releases and an update check that is off by default (installing is built in: `--install`).
4. macOS and Linux backends (see platforms.md). Neither can be verified on this machine.

## Known gaps and debts

- Each window has its own interface context. Measured: the three warm overlay windows cost about 4 MB
  private in all (benchmarks.md), so sharing contexts is not worth its risk for now.
- Rotated monitors are captured by duplication like the others, plus a 2 ms turn on the GPU (they
  used a 31 ms GDI capture). The turn is checked against a reference in tests and its direction
  against WebRTC's capturer; not yet seen on a real rotated display (handtest.md).
- DRM-protected video captures as black. This is Windows' doing and cannot be worked around.
- The toast closes without ShareX's fade (window transparency does not mix with the flip-model
  swap chain).
- `windows` crate is 0.61; current is 0.101.
- The region overlay reaches the first monitor in 10 ms but all three in 44 ms (benchmarks.md).
  Most of the gap was showing each window through winit (5-12 ms each, the next monitor waiting);
  overlay windows are now shown directly (2026-12-05: both of two monitors 18-20 -> 12-13 ms). Still
  to be measured on three monitors.
- On a 60 Hz RTX 2060 SUPER, every overlay frame after the first blocks in `Present` for 11-17 ms
  despite sync interval 0 (two-buffer flip chain). Not seen on an RTX 5070.
- Idle memory is 60 MB private (target 40 MB), 49 MB of it the graphics driver's device on an
  RTX 5070 (benchmarks.md, 2026-12-05). Below that needs the device made on the first capture, which
  would slow that capture.
- Ellipse and Freehand region shapes (Customize toolbar can show them; they are greyed).
- No head-to-head benchmark against ShareX has been run yet.
