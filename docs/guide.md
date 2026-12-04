# Using LawyerX

LawyerX waits in the tray. Everything starts from a key; the windows are there when you want
them, never in the way. The windows and menus are laid out like ShareX's, with the same names, so
if you know ShareX you know where everything is.

## The tray and the main window

Left-click the tray icon to capture a region; double-click it to open the main window.
Right-click it for ShareX's menu: Capture (fullscreen, a window, a monitor, region, last region,
recording, screenshot delay), Upload, Workflows, Tools (colour picker, ruler, pin, image editor,
OCR, scan QR code, QR code from clipboard text),
After capture tasks, After upload tasks, Destinations, the settings windows, and Disable hotkeys.

The main window has the same menu on the left and your captures on the right as thumbnails.
Double-click one to open it, drag it into another app, or right-click it for Open, Copy, Edit,
Pin, OCR and Delete. Select two or more (Ctrl or Shift) and right-click > Combine images to join them
vertically or side by side; the result opens in the editor. With no captures yet, it lists your hotkeys.

## Capturing

| Key (default) | What happens |
|---|---|
| `PrtSc` | Region. The screen freezes; drag an area, or click to take the window under the pointer, or click empty desktop to take that monitor. |
| `Alt + PrtSc` | The window you are working in, no overlay. |
| `Ctrl + PrtSc` | Every monitor in one image. |
| `Shift + PrtSc` | Record the screen (MP4). Pick the area as for a region. Press again to stop. |
| `Ctrl + Shift + PrtSc` | Record a GIF. Same as above. |
| `Alt + Shift + Space` | Command palette. |

On Windows 11, Print Screen opens Snipping Tool until you turn off "Use the Print screen key to
open screen capture" (Settings › Accessibility › Keyboard). LawyerX tells you on first run if
that is the case, with a button to the setting.

### In the region overlay

| Key | Does |
|---|---|
| Drag | Select an area. It can cross monitors. |
| Click | Take the window or monitor under the pointer. |
| Arrows (Shift: 10 px) | Move the pointer one pixel at a time. |
| Space, while dragging | Move the whole selection. |
| Wheel | Zoom the magnifier. |
| `Enter` | Take what is highlighted. |
| `P` | Pin what is highlighted to the screen instead. |
| `C` | Copy the colour under the pointer as hex. |
| `F1` | Show or hide the list of these keys. |
| `Esc` or right click | First: drop the selection. Second: leave. |

## After a capture

(Task settings > Capture > Show cursor in screenshots draws the pointer where it was when you
pressed the key, as ShareX does. It is off by default.)

By default the image is copied, saved to `Pictures\LawyerX\<year-month>`, added to history, and
the image appears in the corner of the screen (the toast). Hover it to see the file path. Click it
to edit, right-click to close, middle-click to show the file in its folder, or drag it into another
app. It never takes the keyboard and never shows up in your next capture. Change what happens
under **After capture tasks** (a checklist, as in ShareX) or in **Task settings**.

## Editing

The toolbar at the top has Save, Copy, Upload and Pin, then the tools in ShareX's order, the colour
and thickness, and Undo, Redo and Delete. One letter per tool: `V` select, `R` rectangle,
`E` ellipse, `P` freehand, `L` line, `A` arrow, `T` text, `N` step, `B` blur, `X` pixelate,
`D` redact, `H` highlight, `C` crop. `1`–`8` pick a colour, `[` `]` change thickness. `Ctrl+Z` / `Ctrl+Y` undo and redo, and
`Delete` removes the selected item. Use `Ctrl+0` to fit and `Ctrl+1` for 100%; hold Space or the
middle button to pan.

- `Enter` copies the result and closes. `Ctrl+C` copies and keeps editing. `Ctrl+S` saves.
  `Ctrl+U` uploads.
- `Ctrl+T` copies the text in the image.
- Image > Beautify puts the picture on a gradient background with padding, rounded corners and a
  soft shadow, ready to post. Tick "Beautify image" in After capture tasks to do it to every capture
  (options in Task settings > After capture).
- The Image button rotates (90° either way, 180°) and flips. Annotations are drawn into the image
  first so they turn with it; Undo goes back to before the turn, with the annotations editable.
- `Ctrl+R` finds sensitive information (email addresses, card numbers, keys, tokens, passwords,
  phone numbers and more) and offers to cover it. Click one to redact it, or choose Redact all.
  Always check by eye before sharing.
- Redact is a solid box: nothing can be recovered from it. Blur and pixelate are for a look,
  not for secrets.

## History and the command palette

Every capture is kept in a local list with the text read from it, so you can find a capture
by a word that was in it. Open **History...** or **Image history...** from the tray or the main
window and type in the search box, or press the palette key and type.
In the palette:

- `Enter` copies the highlighted capture.
- `Ctrl+E` edits it, and `Ctrl+P` pins it.
- `Ctrl+T` copies its text, and `Ctrl+O` shows it in its folder.
- `Ctrl+K` lists all of its actions.
- Commands and your workflows are in the same list.

The list and the text index stay on this computer. Recognition uses Windows' own built-in
engine; nothing is sent anywhere.

## Auto capture

Capture > Auto capture starts and stops capturing every N seconds (the entire screen, the active monitor,
the active window or the last region; set in Task settings > Capture). Auto captures are only saved to
the screenshots folder and history: the clipboard is left alone and no toast appears.

## Scrolling capture

Capture > Scrolling capture: click the window (or drag the area) that scrolls. LawyerX puts the
pointer there and turns the wheel, stitching each new part under the last, until the page stops
moving. Move the mouse to stop early. Fixed headers and footers appear once, and the scrollbar is
ignored when lining the parts up.

## Tools

- **Screen color picker**: click a pixel; its hex value is copied.
- **Ruler**: drag to measure width, height, length and angle; the measurement stays until the next
  drag, and Enter or C copies it.
- **OCR**: select an area; its text is copied and shown in the corner.
- **Scan QR code**: select an area; the text of every QR code in it is copied and shown.
- **QR code from clipboard text**: pins a QR code of the copied text to the screen.

## Pins

A pin keeps a capture on top of everything, in the place it was taken. Drag it to move it,
scroll to zoom, and press `Esc` or double-click to close it. Right-click it for Copy, Save, Edit,
Upload, OCR, Original size and Close.

## Workflows

A workflow is a hotkey for a capture or a tool. Captures: region, active window, entire screen, last
region, active monitor, scrolling capture. Tools: OCR, scan QR code, screen colour picker, ruler, pin
region, upload from clipboard.

A capture workflow has its own key, an optional delay, and its own steps. The steps are
the After capture tasks (copy, save, upload, open editor, pin, copy file or path, show in folder,
recognise text, show the toast). Make them in **Hotkey settings**: Add, then set the name, the
capture, the delay and the steps in the panel that opens under the row, and click the hotkey
button to give it a key.

## Uploads

Nothing is uploaded unless you choose a destination. In **Custom uploader settings**, import a
ShareX custom uploader (`.sxcu`) file, or use **Add a host** for Catbox (permanent) or Litterbox
(deleted after 24 hours), which need no account (anyone with the link can see the upload), then choose it under **Destinations > Image uploaders**.
LawyerX then uploads each capture and copies the link (After upload tasks). **Upload > Upload
file...** sends an image file from disk.

## Recording

The control bar shows the time, and has pause and stop. Like the frame around the area, it is
invisible in the recording. When you stop, the file goes on the clipboard as a file, so pasting
attaches it in chat and mail. It is also saved to `Videos\LawyerX\<year-month>`.

## Command line

`lx.exe` captures without any window: `lx capture region X,Y,W,H -o file.png`,
`lx capture monitor 1`, `lx capture window`. It reads the screen with GDI, which is quickest for a
one-off; if a full-screen game comes out black, add `--gpu` to capture the way the app does.
`lx ocr file.png` prints the text in an image. Any app command, such as `lx record`, goes to the
running LawyerX. See `lx --help`.

## Explorer

Application settings > Integration adds "Edit with LawyerX", "Upload with LawyerX" and "Pin with LawyerX"
to the right-click menu of image files (for your Windows account only). The same works from a
terminal: `lawyerx --edit-file <image>`, `--upload-file <file>`, `--pin-file <image>`.

## Updates

Application settings > General > Updates. With *Automatically check for updates* on, LawyerX asks
GitHub for a newer release at start and every hour, on the channel you choose: *Release*, or
*Pre-release* to get betas too. Nothing is downloaded until you say Yes. Saying No stops the checks
until LawyerX starts again.

*Install dev build...* offers the newest development build, made by CI from `main` after every change
that passes the checks. It can be broken; it says which commit it is.

An update is checked against the release's `SHA256SUMS.txt` before it replaces `lawyerx.exe` and
`lx.exe`. The old files stay next to the new ones as `.old` until the next start. Then LawyerX offers to
restart. These checks are the only time LawyerX contacts anything you did not set up yourself.

## Files

| What | Where |
|---|---|
| Settings | `%APPDATA%\LawyerX\settings.json` (readable JSON) |
| History | `%APPDATA%\LawyerX\history.db` |
| Log | `%APPDATA%\LawyerX\logs\lawyerx.log`: timings and errors, never sent anywhere |

A folder named `data` next to `lawyerx.exe` makes LawyerX keep all of this there instead
(portable mode).
