# LawyerX

[![CI](https://github.com/SenorLawyer/LawyerX/actions/workflows/ci.yml/badge.svg)](https://github.com/SenorLawyer/LawyerX/actions/workflows/ci.yml)
[![CodeQL](https://github.com/SenorLawyer/LawyerX/actions/workflows/codeql.yml/badge.svg)](https://github.com/SenorLawyer/LawyerX/actions/workflows/codeql.yml)
[![Release](https://img.shields.io/github/v/release/SenorLawyer/LawyerX?include_prereleases&sort=semver)](https://github.com/SenorLawyer/LawyerX/releases)
[![License: GPL-3.0-or-later](https://img.shields.io/badge/license-GPL--3.0--or--later-blue)](LICENSE)

Fast, local-first screen capture for Windows: a Rust port of [ShareX](https://github.com/ShareX/ShareX),
with macOS and Linux planned behind the same core.

It looks and works like ShareX (the same menus, windows, icons, settings and names) and is built to be
faster at every step: the overlay is up before you have finished pressing the key, the image is on the
clipboard the moment you release the mouse, and saving, GIFs and start-up use every core. ShareX's
settings files can be imported as they are.

**Status: 1.0, Windows only (macOS and Linux are planned).** What works today is listed in [docs/roadmap.md](docs/roadmap.md).
Nothing here is claimed to be faster than another tool unless [docs/benchmarks.md](docs/benchmarks.md)
has the measurement.

## What it does

- **Capture:** region (with window snapping and a magnifier), active window, entire screen, any
  monitor or window, last region, scrolling capture, auto capture, screenshot delay.
- **Record:** MP4 with the hardware encoder (system audio, microphone and camera optional, HDR
  tone mapping), GIF, or anything FFmpeg can make (two-pass encoding, custom commands).
- **After capture:** copy, save (PNG, JPEG, or JPEG only when the PNG is large; ShareX naming
  patterns), upload (ShareX `.sxcu` custom uploaders), open in the editor, pin, beautify, OCR, copy
  the file or its path, show in Explorer.
- **Image editor:** ShareX's tools, plus redact, find sensitive information, copy text (OCR),
  rotate, flip, beautify.
- **Tools:** screen colour picker, ruler, OCR, QR code scan and create, pin to screen, upload file or
  clipboard.
- **Find anything:** history searchable by the text inside captures, and a command palette
  (`Alt+Shift+Space`).
- **Windows integration:** tray menu, hotkeys for every task, Explorer right-click entries, a
  command line.

## Principles

1. **Speed is the feature.** Hot paths are measured, and the measurements decide the design.
2. **No friction.** The common action is one key and one drag. Nothing else is required.
3. **Local by default.** No telemetry, no account, no network unless you configure an upload.
4. **Native where it matters.** Capture, clipboard, OCR and recording use each OS's own APIs.
5. **Power without clutter.** Advanced behaviour exists, but you meet it only when you look for it.

## Install

Download `LawyerX-<version>-windows-x64.zip` from [Releases](https://github.com/SenorLawyer/LawyerX/releases),
unzip it anywhere and run `lawyerx.exe`. Windows 10 (1903) or later, x64.

`lawyerx.exe --install` copies LawyerX to `%LOCALAPPDATA%\Programs\LawyerX`, adds it to the Start menu
and to Windows' installed apps (for your account only, no admin rights), and starts it. Remove it from
Windows Settings > Apps, or with `lawyerx.exe --uninstall`; settings and history are kept. For a portable
copy (a USB stick), create an empty folder named `data` next to `lawyerx.exe`.

**Check a download.** Each release has a `SHA256SUMS.txt` and a build provenance attestation:

```powershell
(Get-FileHash LawyerX-0.1.0-windows-x64.zip -Algorithm SHA256).Hash   # compare with SHA256SUMS.txt
gh attestation verify LawyerX-0.1.0-windows-x64.zip -R SenorLawyer/LawyerX
```

### Updates

With *Automatically check for updates* on (Application settings > General), LawyerX looks for a newer
release at start and every hour, on the channel you pick (Release or Pre-release), and asks before
anything is downloaded. *Install dev build...* offers the latest development build: CI rebuilds it from
`main` after every change that passes the checks. Every update is checked against the release's
SHA-256 list before it replaces the program, and the old copy is kept until the next start.

## Build and run

```
cargo build --release
target\release\lawyerx.exe            # start the resident app (tray icon)
target\release\lawyerx.exe region     # ask the running app for a region capture
```

For a build to hand out, `cargo build --profile dist` (in `target\dist\`) optimises the whole
program as one unit: 10% smaller, no slower to start, about five times longer to build.

Other commands: `window`, `fullscreen`, `record`, `gif`, `palette`, `edit`, `pin`, `show`,
`settings`, `cancel`, `quit`, `update` (check the update channel now and install a newer
build without asking), `update-dev` (the same with the development build), and `--edit-file <image>`, `--upload-file <file>`, `--pin-file <image>`.

### Command line: `lx`

`lx.exe` is a console companion for scripts. Captures and text recognition run in it directly,
with no window and no running app needed:

```powershell
lx capture region -2560,0,1280,720 -o shot.png   # a rectangle in screen pixels
lx capture monitor 1 -o left.png
lx capture window --time                         # timing to stderr
lx ocr shot.png                                  # print the text in an image
lx ocr region 0,0,800,200                        # ... or on screen
lx monitors                                      # numbering and coordinates
```

Any app command also works through it (`lx region`, `lx record`), sent to the running LawyerX.

Default hotkeys: `PrintScreen` region, `Alt+PrintScreen` active window, `Ctrl+PrintScreen` all
screens, `Shift+PrintScreen` record, `Ctrl+Shift+PrintScreen` GIF, `Alt+Shift+Space` command palette.
Change them, or add hotkeys for any tool, in Hotkey settings.

## Documentation

| File | What it holds |
|---|---|
| [docs/guide.md](docs/guide.md) | Every feature and key, for users |
| [docs/handtest.md](docs/handtest.md) | The 15-minute hand test for what automation cannot reach |
| [docs/architecture.md](docs/architecture.md) | Crates, threads, the hotkey path, where things live |
| [docs/decisions.md](docs/decisions.md) | Why each significant choice was made, with the evidence |
| [docs/benchmarks.md](docs/benchmarks.md) | Targets, method, and every measured number |
| [docs/design-system.md](docs/design-system.md) | Colour, type, spacing, components, interaction rules |
| [docs/roadmap.md](docs/roadmap.md) | Done, in progress, planned, and known gaps |
| [docs/platforms.md](docs/platforms.md) | What each OS allows, and what is verified where |
| [docs/research.md](docs/research.md) | What competing tools do well and badly |

## Contributing and security

Contributions are welcome: read [CONTRIBUTING.md](CONTRIBUTING.md) first. Please report security
problems privately, as [SECURITY.md](SECURITY.md) explains, not in public issues. Everyone taking part
follows the [Code of Conduct](CODE_OF_CONDUCT.md).

## Licence

LawyerX is free software under the [GNU General Public License v3.0 or later](LICENSE).

It is a port of [ShareX](https://github.com/ShareX/ShareX) (© ShareX Team, GPL-3.0): it follows
ShareX's behaviour and code closely, and ships its default settings. The icons are ShareX's icon
set, licensed CC BY 3.0 (credited in [`crates/lawyerx/res/icons/NOTICE.md`](crates/lawyerx/res/icons/NOTICE.md)
and in About). The PNG encoder's fixed Huffman tables come from fdeflate (MIT or Apache-2.0).
LawyerX is not affiliated with or endorsed by the ShareX project.

## Benchmarks

LawyerX 1.0.0 against ShareX 22.5.0 on one machine (i5-14600K, three 2560x1440 monitors), both
timed by Windows rather than by themselves, both running ShareX's default after-capture steps.
Medians of 20 runs; method and every number in [docs/benchmarks.md](docs/benchmarks.md).

| | LawyerX | ShareX | |
|---|---|---|---|
| Hotkey to region overlay on all 3 monitors | 44 ms | 123 ms | 2.8x faster |
| Release the selection to image on the clipboard | 3.0 ms | 98 ms | 33x faster |
| Cold start to overlay | 213 ms | 1,350 ms | 6.3x faster |
| Memory while idle (working set) | 78 MB | 296 MB | 3.8x smaller |
| Size on disk | 23 MB | 571 MB | 24x smaller |

`.\bench\all.ps1` runs every headless benchmark and writes a dated report to `bench\results\`.
`.\bench\compare.ps1 -Run` times LawyerX against ShareX (it takes over the screens for a few minutes).
