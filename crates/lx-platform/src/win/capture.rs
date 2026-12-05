//! Monitor capture.
//!
//! Primary path: DXGI Desktop Duplication. The frame stays on the GPU, so the overlay
//! can show it without a single CPU copy, and only the region the user finally selects
//! is read back. Measured at about 1 ms per monitor against 26 ms for GDI BitBlt.
//!
//! The duplication object is created for each capture and dropped straight after. It
//! is cheap to create, and holding one would occupy one of the four duplication slots
//! Windows allows per session, which could lock out OBS or another capture tool.
//!
//! Fallback path: GDI BitBlt, used when duplication is unavailable (remote desktop,
//! some virtual display drivers). Rotated monitors use duplication too: their surface
//! arrives unrotated and is turned upright on all cores (`rotated_frame`).

use super::gfx::{texture_from_bgra, Gfx, Output};
use crate::types::MonitorInfo;
use lx_core::{Bitmap, Rect};
use windows::core::{Interface, Result};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Gdi::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    DesktopDuplication,
    Gdi,
}

/// A frozen image of one monitor, held as a GPU texture.
pub struct Frame {
    pub monitor: MonitorInfo,
    pub device_index: usize,
    pub texture: ID3D11Texture2D,
    pub source: Source,
    /// A CPU-readable copy of the whole frame, made while the user is still selecting so
    /// that releasing the mouse only copies rows (see `prepare_readback`).
    staging: Option<ID3D11Texture2D>,
}

impl Frame {
    pub fn new(monitor: MonitorInfo, device_index: usize, texture: ID3D11Texture2D, source: Source) -> Self {
        Self { monitor, device_index, texture, source, staging: None }
    }

    pub fn width(&self) -> u32 {
        self.monitor.rect.w as u32
    }

    pub fn height(&self) -> u32 {
        self.monitor.rect.h as u32
    }

    /// Starts copying the whole frame into CPU-readable memory, without waiting for it.
    /// Called once the overlay is on screen: the GPU finishes the copy long before the
    /// user lets go of the mouse, so `read` no longer creates a texture or waits for the
    /// GPU, and single-pixel reads (the magnifier's colour) cost a memory read.
    pub fn prepare_readback(&mut self, gfx: &Gfx) -> Result<()> {
        if self.staging.is_some() {
            return Ok(());
        }
        let dev = gfx.device(self.device_index);
        // CopyResource needs identical sizes. If the surface does not match the monitor's
        // rectangle (a driver quirk), keep reading regions instead.
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { self.texture.GetDesc(&mut desc) };
        if (desc.Width, desc.Height) != (self.width(), self.height()) || desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM {
            return Ok(());
        }
        let staging = staging_texture(&dev.device, desc.Width, desc.Height)?;
        unsafe {
            dev.ctx.CopyResource(&staging, &self.texture);
            dev.ctx.Flush();
        }
        self.staging = Some(staging);
        Ok(())
    }

    /// Reads back the part of the frame inside `local` (coordinates relative to the
    /// monitor's top-left). Only that region crosses from GPU to CPU.
    pub fn read(&self, gfx: &Gfx, local: Rect) -> Result<Bitmap> {
        let bounds = Rect::new(0, 0, self.monitor.rect.w, self.monitor.rect.h);
        let Some(r) = local.intersect(&bounds) else {
            return Ok(Bitmap::new(0, 0));
        };
        let row = r.w as usize * 4;
        let mut data = Vec::<u8>::with_capacity(row * r.h as usize);
        // Written straight into the reserved space (no zero-fill first); the length is set
        // once every byte is written.
        unsafe {
            self.copy_out(gfx, r, data.spare_capacity_mut().as_mut_ptr() as *mut u8, row)?;
            data.set_len(row * r.h as usize);
        }
        Ok(Bitmap::from_bgra(r.w as u32, r.h as u32, data).expect("size matches"))
    }

    /// Copies the part of the frame inside `r` (monitor-relative, within the frame) to `dst`,
    /// rows `dst_pitch` bytes apart, opaque. `dst` must have room for `r.h` such rows.
    unsafe fn copy_out(&self, gfx: &Gfx, r: Rect, dst: *mut u8, dst_pitch: usize) -> Result<()> {
        let dev = gfx.device(self.device_index);
        // With a prepared copy, map it and take the rows; otherwise copy just the region.
        let (tex, origin) = match &self.staging {
            Some(s) => (s.clone(), (r.x as usize, r.y as usize)),
            None => {
                let staging = staging_texture(&dev.device, r.w as u32, r.h as u32)?;
                let src_box = D3D11_BOX { left: r.x as u32, top: r.y as u32, front: 0, right: r.right() as u32, bottom: r.bottom() as u32, back: 1 };
                dev.ctx.CopySubresourceRegion(&staging, 0, 0, 0, 0, &self.texture, 0, Some(&src_box));
                (staging, (0, 0))
            }
        };
        let row = r.w as usize * 4;
        {
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            dev.ctx.Map(&tex, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
            let pitch = mapped.RowPitch as usize;
            let base = (mapped.pData as *const u8).add(origin.1 * pitch + origin.0 * 4);
            // Each row is written once, opaque, straight from the mapped memory: no second
            // pass for alpha. This is the release-to-clipboard path, so a large selection
            // is copied by a few cores.
            let rows = r.h as usize;
            // Raw pointers are not Send; the addresses are, and each thread writes only its
            // own rows.
            let (src_at, dst_at) = (base as usize, dst as usize);
            let copy = move |from: usize, to: usize| {
                for y in from..to {
                    // Copy the row, then fix its alpha while it is in cache; the slice is
                    // only formed once its bytes are written.
                    let d = (dst_at as *mut u8).add(y * dst_pitch);
                    std::ptr::copy_nonoverlapping((src_at as *const u8).add(y * pitch), d, row);
                    lx_core::bitmap::set_opaque(std::slice::from_raw_parts_mut(d, row));
                }
            };
            let parts = if row * rows < 4 << 20 { 1 } else { std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).min(4) };
            let per = rows.div_ceil(parts).max(1);
            std::thread::scope(|s| {
                let mut from = 0;
                while from < rows {
                    let to = (from + per).min(rows);
                    if to == rows {
                        copy(from, to);
                    } else {
                        s.spawn(move || copy(from, to));
                    }
                    from = to;
                }
            });
            dev.ctx.Unmap(&tex, 0);
        }
        Ok(())
    }
}

fn staging_texture(device: &ID3D11Device, w: u32, h: u32) -> Result<ID3D11Texture2D> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: w,
        Height: h,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_STAGING,
        BindFlags: 0,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
        MiscFlags: 0,
    };
    let mut staging = None;
    unsafe { device.CreateTexture2D(&desc, None, Some(&mut staging))? };
    Ok(staging.unwrap())
}
/// Captures a screen rectangle with GDI. Works everywhere a desktop exists.
pub fn gdi_capture(rect: Rect) -> Option<Bitmap> {
    if rect.is_empty() {
        return None;
    }
    unsafe {
        let screen = GetDC(None);
        if screen.is_invalid() {
            return None;
        }
        let mem = CreateCompatibleDC(Some(screen));
        let mut bi = BITMAPINFO::default();
        bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bi.bmiHeader.biWidth = rect.w;
        bi.bmiHeader.biHeight = -rect.h;
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        let mut bits = std::ptr::null_mut();
        let result = match CreateDIBSection(Some(mem), &bi, DIB_RGB_COLORS, &mut bits, None, 0) {
            Ok(dib) if !bits.is_null() => {
                let old = SelectObject(mem, dib.into());
                let ok = BitBlt(mem, 0, 0, rect.w, rect.h, Some(screen), rect.x, rect.y, SRCCOPY | CAPTUREBLT).is_ok();
                let _ = GdiFlush();
                let out = if ok {
                    let len = rect.w as usize * rect.h as usize * 4;
                    let data = std::slice::from_raw_parts(bits as *const u8, len).to_vec();
                    Bitmap::from_bgra(rect.w as u32, rect.h as u32, data).map(|mut b| {
                        b.make_opaque();
                        b
                    })
                } else {
                    None
                };
                SelectObject(mem, old);
                let _ = DeleteObject(dib.into());
                out
            }
            _ => None,
        };
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
        result
    }
}

/// Captures `area` with GDI and no graphics device, monitor by monitor; parts on no
/// monitor stay transparent. For one-shot tools (`lx`): in a new process, creating a
/// device costs more than a GDI capture. Measured (`gdi_paths`): GDI reads are serialised
/// by Windows, about 30 ms per 2560x1440 monitor whether in one call, in turn, or on a
/// thread each (threads were slightly slower), so they are done in turn.
pub fn gdi_compose(monitors: &[MonitorInfo], area: Rect) -> Option<Bitmap> {
    if area.is_empty() {
        return None;
    }
    if monitors.iter().any(|m| m.rect.contains_rect(&area)) {
        return gdi_capture(area);
    }
    let parts: Vec<Rect> = monitors.iter().filter_map(|m| area.intersect(&m.rect)).collect();
    if parts.is_empty() {
        return None;
    }
    // A monitor that cannot be read stays transparent, as long as one could be.
    let mut out = Bitmap::new(area.w as u32, area.h as u32);
    let mut any = false;
    for p in parts {
        if let Some(piece) = gdi_capture(p) {
            out.blit(&piece, p.x - area.x, p.y - area.y);
            any = true;
        }
    }
    any.then_some(out)
}

fn gdi_frame(gfx: &Gfx, out: &Output) -> Option<Frame> {
    let bitmap = gdi_capture(out.info.rect)?;
    let dev = gfx.device(out.device_index);
    let texture = texture_from_bgra(&dev.device, bitmap.width(), bitmap.height(), bitmap.bgra()).ok()?;
    Some(Frame::new(out.info.clone(), out.device_index, texture, Source::Gdi))
}

enum Slot {
    /// Waiting for the compositor to deliver a frame that carries the desktop image.
    Waiting(IDXGIOutputDuplication),
    Done(Frame),
    /// Duplication is not usable for this output; GDI will be used.
    Fallback,
    Taken,
}

/// A capture of every monitor, in progress.
///
/// A new duplication's first frame is always empty (measured: 25 of 25 on the reference
/// machine); the real image arrives with the compositor's next pass, 6-38 ms later. So
/// all duplications are started together and polled together, which makes the total
/// wait the slowest monitor's, not the sum. Callers show each monitor as it arrives.
pub struct CaptureJob {
    slots: Vec<Slot>,
    started: std::time::Instant,
}

static HDR_CORRECTION: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// HDRScreenshotColorCorrection: HDR monitors are duplicated in FP16 and brought back to
/// SDR by the SDR white level (highlights above it compressed, as the recorder does),
/// instead of Windows' 8-bit conversion that blows out HDR-aware apps.
pub fn set_hdr_correction(on: bool) {
    HDR_CORRECTION.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// How long to wait for the compositor before falling back to GDI for a monitor.
const DUPLICATION_DEADLINE: std::time::Duration = std::time::Duration::from_millis(120);

impl CaptureJob {
    pub fn start(gfx: &mut Gfx) -> Self {
        Self::start_for(gfx, None)
    }

    /// Like `start`, but only monitors that overlap `area` are captured; the others
    /// are skipped at no cost. `None` means every monitor.
    pub fn start_for(gfx: &mut Gfx, area: Option<Rect>) -> Self {
        if let Err(e) = gfx.refresh_outputs() {
            log::error!("display enumeration failed: {e}");
        }
        let slots = gfx
            .outputs()
            .iter()
            .map(|out| {
                if area.map(|a| a.intersect(&out.info.rect).is_none()).unwrap_or(false) {
                    return Slot::Taken;
                }
                let dev = gfx.device(out.device_index);
                let hdr = (out.info.hdr && HDR_CORRECTION.load(std::sync::atomic::Ordering::Relaxed))
                    .then(|| out.output.cast::<IDXGIOutput5>().ok())
                    .flatten()
                    .and_then(|o5| unsafe { o5.DuplicateOutput1(&dev.device, 0, &[DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_FORMAT_B8G8R8A8_UNORM]) }.ok());
                match hdr.map(Ok).unwrap_or_else(|| unsafe { out.output.DuplicateOutput(&dev.device) }) {
                    Ok(dup) => Slot::Waiting(dup),
                    Err(e) => {
                        log::warn!("{}: desktop duplication unavailable ({e}), using GDI", out.info.id);
                        Slot::Fallback
                    }
                }
            })
            .collect();
        Self { slots, started: std::time::Instant::now() }
    }

    pub fn pending(&self) -> bool {
        self.slots.iter().any(|s| matches!(s, Slot::Waiting(_) | Slot::Fallback | Slot::Done(_)))
    }

    /// Advances the capture and returns the frames that became ready, each with the
    /// index of its monitor in `gfx.outputs()`. Never blocks for more than a moment.
    pub fn poll(&mut self, gfx: &Gfx) -> Vec<(usize, Frame)> {
        let timed_out = self.started.elapsed() > DUPLICATION_DEADLINE;
        let mut ready = Vec::new();
        for (i, out) in gfx.outputs().iter().enumerate() {
            let Some(slot) = self.slots.get_mut(i) else { break };
            if let Slot::Waiting(dup) = slot {
                match try_take(gfx, out, dup) {
                    Ok(Some(frame)) => *slot = Slot::Done(frame),
                    Ok(None) if timed_out => {
                        log::warn!("{}: no frame from the compositor in {:?}, using GDI", out.info.id, DUPLICATION_DEADLINE);
                        *slot = Slot::Fallback;
                    }
                    Ok(None) => {}
                    Err(e) => {
                        log::warn!("{}: desktop duplication failed ({e}), using GDI", out.info.id);
                        *slot = Slot::Fallback;
                    }
                }
            }
            if matches!(slot, Slot::Fallback) {
                *slot = match gdi_frame(gfx, out) {
                    Some(f) => Slot::Done(f),
                    None => {
                        log::error!("{}: could not be captured", out.info.id);
                        Slot::Taken
                    }
                };
            }
            if matches!(slot, Slot::Done(_)) {
                if let Slot::Done(frame) = std::mem::replace(slot, Slot::Taken) {
                    ready.push((i, frame));
                }
            }
        }
        ready
    }
}

/// Takes the duplication's current frame if it carries a desktop image.
fn try_take(gfx: &Gfx, out: &Output, dup: &IDXGIOutputDuplication) -> Result<Option<Frame>> {
    let dev = gfx.device(out.device_index);
    let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
    let mut res = None;
    match unsafe { dup.AcquireNextFrame(0, &mut info, &mut res) } {
        Ok(()) => {}
        Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => return Ok(None),
        Err(e) => return Err(e),
    }
    // LastPresentTime is zero for frames that only report pointer movement, and for the
    // empty frame every new duplication starts with.
    if info.LastPresentTime == 0 {
        unsafe { dup.ReleaseFrame()? };
        return Ok(None);
    }
    let src: ID3D11Texture2D = res.unwrap().cast()?;
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    unsafe { src.GetDesc(&mut desc) };
    if desc.Format == DXGI_FORMAT_R16G16B16A16_FLOAT {
        let r = tone_mapped(gfx, out, &src, &desc);
        unsafe { dup.ReleaseFrame()? };
        let own = r?;
        let turns = quarter_turns(out.rotation);
        let own = if turns != 0 { rotate_texture(gfx, out.device_index, &own, turns)? } else { own };
        return Ok(Some(Frame::new(out.info.clone(), out.device_index, own, Source::DesktopDuplication)));
    }
    if desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM {
        unsafe { dup.ReleaseFrame()? };
        return Err(windows::core::Error::new(windows::Win32::Foundation::E_FAIL, format!("unexpected surface format {}", desc.Format.0)));
    }
    // A rotated monitor's surface comes unrotated (a 1080x1920 portrait desktop arrives as
    // 1920x1080); it is turned the way the display turns it once it is ours.
    let turns = quarter_turns(out.rotation);
    let (w, h) = (desc.Width as i32, desc.Height as i32);
    if turns != 0 && if turns % 2 == 1 { (h, w) } else { (w, h) } != (out.info.rect.w, out.info.rect.h) {
        unsafe { dup.ReleaseFrame()? };
        return Err(windows::core::Error::new(windows::Win32::Foundation::E_FAIL, format!("rotated surface {w}x{h} does not fit the monitor")));
    }
    let own_desc = D3D11_TEXTURE2D_DESC {
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
        MipLevels: 1,
        ArraySize: 1,
        ..desc
    };
    let mut own = None;
    unsafe {
        dev.device.CreateTexture2D(&own_desc, None, Some(&mut own))?;
        let own = own.unwrap();
        dev.ctx.CopyResource(&own, &src);
        // Submit the copy before the surface goes back to the compositor.
        dev.ctx.Flush();
        dup.ReleaseFrame()?;
        let own = if turns != 0 { rotate_texture(gfx, out.device_index, &own, turns)? } else { own };
        Ok(Some(Frame::new(out.info.clone(), out.device_index, own, Source::DesktopDuplication)))
    }
}

/// An FP16 desktop surface as an SDR BGRA texture (shader-readable), still unrotated.
fn tone_mapped(gfx: &Gfx, out: &Output, src: &ID3D11Texture2D, desc: &D3D11_TEXTURE2D_DESC) -> Result<ID3D11Texture2D> {
    let dev = gfx.device(out.device_index);
    let Some(tone) = dev.tone_map.get_or_init(|| super::hdr::ToneMap::new(&dev.device).map_err(|e| log::warn!("HDR tone mapping unavailable ({e})")).ok()) else {
        return Err(windows::core::Error::new(windows::Win32::Foundation::E_FAIL, "HDR tone mapping unavailable"));
    };
    let base = D3D11_TEXTURE2D_DESC { Usage: D3D11_USAGE_DEFAULT, CPUAccessFlags: 0, MiscFlags: 0, MipLevels: 1, ArraySize: 1, ..*desc };
    let fp16_desc = D3D11_TEXTURE2D_DESC { BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32, ..base };
    let bgra_desc = D3D11_TEXTURE2D_DESC { Format: DXGI_FORMAT_B8G8R8A8_UNORM, BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32, ..base };
    let color = super::hdr::ColorInfo::of(out.hmonitor);
    let lock = dev.device.cast::<ID3D11Multithread>().ok();
    if let Some(m) = &lock {
        unsafe { m.Enter() };
    }
    let r = (|| unsafe {
        let (mut fp16, mut bgra, mut srv, mut rtv) = (None, None, None, None);
        dev.device.CreateTexture2D(&fp16_desc, None, Some(&mut fp16))?;
        dev.device.CreateTexture2D(&bgra_desc, None, Some(&mut bgra))?;
        let (fp16, bgra): (ID3D11Texture2D, ID3D11Texture2D) = (fp16.unwrap(), bgra.unwrap());
        dev.ctx.CopyResource(&fp16, src);
        dev.device.CreateShaderResourceView(&fp16, None, Some(&mut srv))?;
        dev.device.CreateRenderTargetView(&bgra, None, Some(&mut rtv))?;
        tone.draw(&dev.ctx, &rtv.unwrap(), &srv.unwrap(), 0, 0, desc.Width, desc.Height, color);
        dev.ctx.Flush();
        Ok(bgra)
    })();
    if let Some(m) = &lock {
        unsafe { m.Leave() };
    }
    r
}

/// How many quarter turns clockwise turn a duplicated surface into what the monitor shows.
/// As WebRTC's capturer (`dxgi_output_duplicator.cc`: ROTATE90 is `CLOCK_WISE_90`, and its
/// `RotateRect` sends surface pixel (x, y) to (H - 1 - y, x)).
fn quarter_turns(rotation: DXGI_MODE_ROTATION) -> u32 {
    match rotation {
        DXGI_MODE_ROTATION_ROTATE90 => 1,
        DXGI_MODE_ROTATION_ROTATE180 => 2,
        DXGI_MODE_ROTATION_ROTATE270 => 3,
        _ => 0,
    }
}

/// A shader-readable copy of `src` (BGRA, shader-readable) turned `turns` quarter turns
/// clockwise, opaque. On the GPU, with shaders made once per device; if they cannot be
/// made, on all CPU cores instead.
fn rotate_texture(gfx: &Gfx, device_index: usize, src: &ID3D11Texture2D, turns: u32) -> Result<ID3D11Texture2D> {
    let dev = gfx.device(device_index);
    let rotator = dev.rotator.get_or_init(|| {
        Rotator::new(&dev.device)
            .map_err(|e| log::warn!("rotation shaders unavailable ({e}); rotated monitors are turned on the CPU"))
            .ok()
    });
    match rotator {
        Some(r) => r.rotate(dev, src, turns),
        None => rotate_on_cpu(dev, src, turns),
    }
}

const ROTATE_HLSL: &str = r#"
Texture2D<float4> src : register(t0);
cbuffer Params : register(b0) { uint turns; uint w; uint h; uint pad; };
float4 vs(uint id : SV_VertexID) : SV_Position {
    // One triangle that covers the whole target.
    float2 p = float2((id << 1) & 2, id & 2);
    return float4(p.x * 2.0 - 1.0, 1.0 - p.y * 2.0, 0.0, 1.0);
}
float4 ps(float4 pos : SV_Position) : SV_Target {
    uint ox = (uint)pos.x;
    uint oy = (uint)pos.y;
    uint2 s = uint2(ox, oy);
    if (turns == 1) s = uint2(oy, h - 1 - ox);
    else if (turns == 2) s = uint2(w - 1 - ox, h - 1 - oy);
    else if (turns == 3) s = uint2(w - 1 - oy, ox);
    return float4(src.Load(int3(s, 0)).rgb, 1.0);
}
"#;

/// Turns textures by quarter turns on the GPU: one triangle, each output pixel loading
/// exactly one source pixel (no filtering, so the result is bit-exact).
pub(crate) struct Rotator {
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    params: ID3D11Buffer,
}

impl Rotator {
    fn new(device: &ID3D11Device) -> Result<Self> {
        use windows::core::s;
        use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
        let compile = |entry, target| -> Result<windows::Win32::Graphics::Direct3D::ID3DBlob> {
            let mut blob = None;
            unsafe { D3DCompile(ROTATE_HLSL.as_ptr() as *const _, ROTATE_HLSL.len(), None, None, None, entry, target, 0, 0, &mut blob, None)? };
            Ok(blob.unwrap())
        };
        let bytes = |b: &windows::Win32::Graphics::Direct3D::ID3DBlob| unsafe { std::slice::from_raw_parts(b.GetBufferPointer() as *const u8, b.GetBufferSize()) };
        let (vsb, psb) = (compile(s!("vs"), s!("vs_4_0"))?, compile(s!("ps"), s!("ps_4_0"))?);
        let (mut vs, mut ps, mut params) = (None, None, None);
        unsafe {
            device.CreateVertexShader(bytes(&vsb), None, Some(&mut vs))?;
            device.CreatePixelShader(bytes(&psb), None, Some(&mut ps))?;
            let desc = D3D11_BUFFER_DESC { ByteWidth: 16, Usage: D3D11_USAGE_DEFAULT, BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32, ..Default::default() };
            device.CreateBuffer(&desc, None, Some(&mut params))?;
        }
        Ok(Self { vs: vs.unwrap(), ps: ps.unwrap(), params: params.unwrap() })
    }

    /// Sets every piece of pipeline state the pass relies on and unbinds its views after,
    /// so the windows' painter (which also sets its state each frame) is unaffected.
    fn rotate(&self, dev: &super::gfx::Device, src: &ID3D11Texture2D, turns: u32) -> Result<ID3D11Texture2D> {
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { src.GetDesc(&mut desc) };
        let (ow, oh) = if turns % 2 == 1 { (desc.Height, desc.Width) } else { (desc.Width, desc.Height) };
        let out_desc = D3D11_TEXTURE2D_DESC {
            Width: ow,
            Height: oh,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let (mut out, mut srv, mut rtv) = (None, None, None);
        // The context is shared with recording threads; hold it for the whole pass, not
        // just call by call. Captures and painting both run on the app's main thread.
        let lock = dev.device.cast::<ID3D11Multithread>().ok();
        struct Held(Option<ID3D11Multithread>);
        impl Drop for Held {
            fn drop(&mut self) {
                if let Some(m) = &self.0 {
                    unsafe { m.Leave() };
                }
            }
        }
        if let Some(m) = &lock {
            unsafe { m.Enter() };
        }
        let _held = Held(lock);
        unsafe {
            dev.device.CreateTexture2D(&out_desc, None, Some(&mut out))?;
            let out = out.unwrap();
            dev.device.CreateShaderResourceView(src, None, Some(&mut srv))?;
            dev.device.CreateRenderTargetView(&out, None, Some(&mut rtv))?;
            let ctx = &dev.ctx;
            let params = [turns % 4, desc.Width, desc.Height, 0u32];
            ctx.UpdateSubresource(&self.params, 0, None, params.as_ptr() as *const _, 0, 0);
            ctx.OMSetRenderTargets(Some(&[rtv]), None);
            ctx.OMSetBlendState(None, None, 0xffff_ffff);
            ctx.RSSetState(None);
            ctx.RSSetViewports(Some(&[D3D11_VIEWPORT { TopLeftX: 0.0, TopLeftY: 0.0, Width: ow as f32, Height: oh as f32, MinDepth: 0.0, MaxDepth: 1.0 }]));
            ctx.IASetInputLayout(None);
            ctx.IASetPrimitiveTopology(windows::Win32::Graphics::Direct3D::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            ctx.VSSetShader(&self.vs, None);
            ctx.PSSetShader(&self.ps, None);
            ctx.PSSetConstantBuffers(0, Some(&[Some(self.params.clone())]));
            ctx.PSSetShaderResources(0, Some(&[srv]));
            ctx.Draw(3, 0);
            ctx.PSSetShaderResources(0, Some(&[None]));
            ctx.OMSetRenderTargets(None, None);
            ctx.Flush();
            Ok(out)
        }
    }
}

/// The same turn on all CPU cores (about 3 ms for 2560x1440 plus the readback and upload),
/// for devices that cannot compile the shaders.
fn rotate_on_cpu(dev: &super::gfx::Device, src: &ID3D11Texture2D, turns: u32) -> Result<ID3D11Texture2D> {
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    unsafe { src.GetDesc(&mut desc) };
    let (w, h) = (desc.Width as usize, desc.Height as usize);
    let (ow, oh) = if turns % 2 == 1 { (h, w) } else { (w, h) };
    let staging = staging_texture(&dev.device, desc.Width, desc.Height)?;
    let mut data = vec![0u8; w * h * 4];
    unsafe {
        dev.ctx.CopyResource(&staging, src);
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        dev.ctx.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
        let pitch = mapped.RowPitch as usize;
        let bytes = std::slice::from_raw_parts(mapped.pData as *const u8, (h - 1) * pitch + w * 4);
        lx_core::bitmap::rotate_into(bytes, pitch, w, h, turns, true, &mut data);
        dev.ctx.Unmap(&staging, 0);
    }
    texture_from_bgra(&dev.device, ow as u32, oh as u32, &data)
}

/// Freezes every monitor and waits until all are captured. Frames are returned left to
/// right. Use `CaptureJob` directly to act on each monitor as soon as it is ready.
pub fn capture_all(gfx: &mut Gfx) -> Vec<Frame> {
    capture_area(gfx, None)
}

/// Captures the monitors that overlap `area` (all of them for `None`).
pub fn capture_area(gfx: &mut Gfx, area: Option<Rect>) -> Vec<Frame> {
    let mut job = CaptureJob::start_for(gfx, area);
    let mut frames: Vec<(usize, Frame)> = Vec::new();
    while job.pending() {
        frames.extend(job.poll(gfx));
        if job.pending() {
            std::thread::yield_now();
        }
    }
    frames.sort_by_key(|(i, _)| *i);
    frames.into_iter().map(|(_, f)| f).collect()
}
/// Builds one bitmap for `area` (virtual-desktop coordinates) out of the frames it
/// touches. Parts of `area` that lie on no monitor stay transparent black.
pub fn compose(gfx: &Gfx, frames: &[&Frame], area: Rect) -> Result<Bitmap> {
    if area.is_empty() {
        return Ok(Bitmap::new(0, 0));
    }
    // Fast path: the whole area is on one monitor, so the readback is the result.
    if let Some(f) = frames.iter().find(|f| f.monitor.rect.contains_rect(&area)) {
        return f.read(gfx, area.translate(-f.monitor.rect.x, -f.monitor.rect.y));
    }
    // Each monitor's part is written straight into its place in the result, rather than
    // read into an image of its own and copied again (`compose_all`: 7680x1440).
    let mut out = Bitmap::new(area.w as u32, area.h as u32);
    let stride = out.stride();
    for f in frames {
        if let Some(part) = area.intersect(&f.monitor.rect) {
            let offset = (part.y - area.y) as usize * stride + (part.x - area.x) as usize * 4;
            // In bounds: `part` lies inside both `area` (the result) and the monitor.
            unsafe { f.copy_out(gfx, part.translate(-f.monitor.rect.x, -f.monitor.rect.y), out.bgra_mut().as_mut_ptr().add(offset), stride)? };
        }
    }
    Ok(out)
}

#[cfg(test)]
mod compose_tests {
    use super::*;

    /// Writing each monitor straight into the result gives what reading each one and
    /// pasting the pieces gave. Reads the screen (frozen frames); shows nothing.
    #[test]
    fn compose_matches_reading_each_monitor() {
        super::super::init_process();
        let Ok(mut gfx) = Gfx::new() else { return };
        let mut frames = capture_all(&mut gfx);
        if frames.is_empty() {
            return;
        }
        // One frame staged, the others read by region copy: both paths.
        let _ = frames[0].prepare_readback(&gfx);
        let refs: Vec<&Frame> = frames.iter().collect();
        let desktop = frames.iter().fold(Rect::default(), |a, f| a.union(&f.monitor.rect));
        let first = frames[0].monitor.rect;
        for area in [desktop, Rect::new(desktop.x - 50, desktop.y + 10, desktop.w / 2 + 100, desktop.h - 20), Rect::new(first.x + 7, first.y + 3, 301, 97)] {
            let got = compose(&gfx, &refs, area).unwrap();
            let mut want = Bitmap::new(area.w as u32, area.h as u32);
            for f in &frames {
                if let Some(part) = area.intersect(&f.monitor.rect) {
                    let piece = f.read(&gfx, part.translate(-f.monitor.rect.x, -f.monitor.rect.y)).unwrap();
                    want.blit(&piece, part.x - area.x, part.y - area.y);
                }
            }
            assert!(got == want, "{area:?}");
        }
    }
}

#[cfg(test)]
mod rotation_tests {
    use super::*;

    #[test]
    fn rotated_surfaces_are_turned_upright_on_the_gpu_copy() {
        let Ok(gfx) = Gfx::new() else { return };
        // A 3x2 surface whose blue byte numbers its pixels: [[0,1,2],[3,4,5]], alpha 0.
        let px: Vec<u8> = (0..6u8).flat_map(|i| [i, 0, 0, 0]).collect();
        let dev = gfx.device(0);
        let src = texture_from_bgra(&dev.device, 3, 2, &px).unwrap();
        let read = |t: &ID3D11Texture2D| {
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            unsafe { t.GetDesc(&mut desc) };
            let rect = Rect::new(0, 0, desc.Width as i32, desc.Height as i32);
            let monitor = MonitorInfo { id: "test".into(), rect, scale: 1.0, primary: true, hdr: false, refresh_hz: 60.0 };
            let b = Frame::new(monitor, 0, t.clone(), Source::DesktopDuplication).read(&gfx, Rect::new(0, 0, desc.Width as i32, desc.Height as i32)).unwrap();
            assert!(b.bgra().chunks_exact(4).all(|p| p[3] == 255), "made opaque");
            (0..b.height()).map(|y| (0..b.width()).map(|x| b.pixel(x, y)[0]).collect::<Vec<_>>()).collect::<Vec<_>>()
        };
        // DXGI_MODE_ROTATION_ROTATE90 (a portrait monitor turned clockwise) needs one
        // quarter turn clockwise.
        assert_eq!(quarter_turns(DXGI_MODE_ROTATION_ROTATE90), 1);
        assert_eq!(quarter_turns(DXGI_MODE_ROTATION_IDENTITY), 0);
        let dev = gfx.device(0);
        let gpu = Rotator::new(&dev.device).expect("rotation shaders compile");
        for (turns, want) in [(1, vec![vec![3, 0], vec![4, 1], vec![5, 2]]), (2, vec![vec![5, 4, 3], vec![2, 1, 0]]), (3, vec![vec![2, 5], vec![1, 4], vec![0, 3]])] {
            assert_eq!(read(&gpu.rotate(dev, &src, turns).unwrap()), want, "GPU, {turns} quarter turns");
            assert_eq!(read(&rotate_on_cpu(dev, &src, turns).unwrap()), want, "CPU, {turns} quarter turns");
        }
        assert!(rotate_texture(&gfx, 0, &src, 1).is_ok());
    }

    #[test]
    fn gpu_and_cpu_rotations_agree_on_every_pixel_of_a_large_image() {
        let Ok(gfx) = Gfx::new() else { return };
        let dev = gfx.device(0);
        let (w, h) = (517u32, 331u32);
        let mut seed = 0x2545_f491u32;
        let px: Vec<u8> = (0..w * h * 4)
            .map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                seed as u8
            })
            .collect();
        let src = texture_from_bgra(&dev.device, w, h, &px).unwrap();
        let gpu = Rotator::new(&dev.device).unwrap();
        for turns in 1..4 {
            let (ow, oh) = if turns % 2 == 1 { (h, w) } else { (w, h) };
            let rect = Rect::new(0, 0, ow as i32, oh as i32);
            let monitor = MonitorInfo { id: "test".into(), rect, scale: 1.0, primary: true, hdr: false, refresh_hz: 60.0 };
            let a = Frame::new(monitor.clone(), 0, gpu.rotate(dev, &src, turns).unwrap(), Source::DesktopDuplication).read(&gfx, rect).unwrap();
            let b = Frame::new(monitor, 0, rotate_on_cpu(dev, &src, turns).unwrap(), Source::DesktopDuplication).read(&gfx, rect).unwrap();
            assert!(a == b, "{turns} quarter turns differ");
        }
    }
}

#[cfg(test)]
mod bench {
    use super::*;
    use std::time::{Duration, Instant};

    /// Building one image of every monitor from staged frames, as "capture all screens"
    /// does on release. Reads the screen only.
    /// `cargo test -p lx-platform --release compose_all -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn compose_all() {
        super::super::init_process();
        let mut gfx = Gfx::new().expect("graphics device");
        let mut frames = capture_all(&mut gfx);
        for f in frames.iter_mut() {
            f.prepare_readback(&gfx).unwrap();
        }
        std::thread::sleep(Duration::from_millis(100));
        let refs: Vec<&Frame> = frames.iter().collect();
        let desktop = frames.iter().fold(Rect::default(), |a, f| a.union(&f.monitor.rect));
        let mut v = Vec::new();
        for _ in 0..15 {
            let t = Instant::now();
            let b = compose(&gfx, &refs, desktop).unwrap();
            v.push(t.elapsed().as_secs_f64() * 1000.0);
            assert_eq!((b.width() as i32, b.height() as i32), (desktop.w, desktop.h));
        }
        stats(&format!("compose every monitor ({}x{})", desktop.w, desktop.h), v);
    }

    /// The device-free path `lx` uses, by step. Reads the screen only.
    /// `cargo test -p lx-platform --release gdi_paths -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn gdi_paths() {
        super::super::init_process();
        let time = |label: &str, f: &dyn Fn()| {
            let v: Vec<f64> = (0..12)
                .map(|_| {
                    let t = Instant::now();
                    f();
                    t.elapsed().as_secs_f64() * 1000.0
                })
                .collect();
            stats(label, v);
        };
        let list = super::super::list_monitors().unwrap();
        let desktop = list.iter().fold(Rect::default(), |a, m| a.union(&m.rect));
        let primary = list.iter().find(|m| m.primary).unwrap_or(&list[0]).rect;
        time("list monitors (no device)", &|| drop(super::super::list_monitors().unwrap()));
        time("GDI 1280x720 region", &|| drop(gdi_capture(Rect::new(primary.x + 100, primary.y + 100, 1280, 720))));
        time("GDI 64x64 region", &|| drop(gdi_capture(Rect::new(primary.x + 100, primary.y + 100, 64, 64))));
        time("GDI one monitor", &|| drop(gdi_capture(primary)));
        time("GDI every monitor, one call", &|| drop(gdi_capture(desktop)));
        time("GDI every monitor, one call each, in turn", &|| {
            for m in &list {
                drop(gdi_capture(m.rect));
            }
        });
        time("GDI every monitor, a thread each", &|| {
            std::thread::scope(|s| {
                for m in &list {
                    s.spawn(move || drop(gdi_capture(m.rect)));
                }
            })
        });
        time("gdi_compose, every monitor", &|| drop(gdi_compose(&list, desktop)));
    }

    /// What a rotated monitor's capture costs now (read the surface, turn it on all cores,
    /// upload) against the GDI capture it used before, measured on the primary monitor.
    /// Reads the screen only. `cargo test -p lx-platform --release rotated_capture -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn rotated_capture() {
        super::super::init_process();
        let mut gfx = Gfx::new().expect("graphics device");
        let frames = capture_all(&mut gfx);
        let frame = frames.iter().find(|f| f.monitor.primary).unwrap_or(&frames[0]);
        println!("monitor {} {}x{}", frame.monitor.id, frame.width(), frame.height());
        let dev = gfx.device(frame.device_index);
        let t = Instant::now();
        let gpu = Rotator::new(&dev.device).unwrap();
        println!("compiling the rotation shaders (once per device)  {:.2} ms", t.elapsed().as_secs_f64() * 1000.0);
        // Until the GPU has finished: read one pixel of the result back.
        let done = |tex: ID3D11Texture2D| {
            let rect = Rect::new(0, 0, frame.monitor.rect.h, frame.monitor.rect.w);
            let monitor = MonitorInfo { rect, ..frame.monitor.clone() };
            Frame::new(monitor, frame.device_index, tex, Source::DesktopDuplication).read(&gfx, Rect::new(0, 0, 1, 1)).unwrap();
        };
        let (mut on_gpu, mut on_cpu, mut gdi) = (Vec::new(), Vec::new(), Vec::new());
        for _ in 0..20 {
            let t = Instant::now();
            done(gpu.rotate(dev, &frame.texture, 1).unwrap());
            on_gpu.push(t.elapsed().as_secs_f64() * 1000.0);
            let t = Instant::now();
            done(rotate_on_cpu(dev, &frame.texture, 1).unwrap());
            on_cpu.push(t.elapsed().as_secs_f64() * 1000.0);
            let t = Instant::now();
            let b = gdi_capture(frame.monitor.rect).unwrap();
            gdi.push(t.elapsed().as_secs_f64() * 1000.0);
            drop(b);
        }
        stats("quarter turn on the GPU", on_gpu);
        stats("quarter turn on the CPU (fallback)", on_cpu);
        stats("GDI capture (the old rotated path)", gdi);
    }

    fn stats(label: &str, mut v: Vec<f64>) {
        v.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let p = |q: f64| v[((v.len() - 1) as f64 * q).round() as usize];
        println!("{label:<44} median {:6.2} ms   p95 {:6.2}   min {:6.2}   max {:6.2}   (n={})", p(0.5), p(0.95), v[0], v[v.len() - 1], v.len());
    }

    /// What happens between releasing the mouse and the image being on the clipboard,
    /// for a full monitor: the old readback, the staged readback, and building the DIB.
    /// Reads the screen only; nothing is shown and the clipboard is not touched.
    /// `cargo test -p lx-platform --release release_path -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn release_path() {
        // As the app does first thing: physical pixels everywhere.
        super::super::init_process();
        let mut gfx = Gfx::new().expect("graphics device");
        let mut frames = capture_all(&mut gfx);
        let i = frames.iter().position(|f| f.monitor.primary).unwrap_or(0);
        let mut frame = frames.swap_remove(i);
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { frame.texture.GetDesc(&mut desc) };
        assert_eq!((desc.Width, desc.Height), (frame.width(), frame.height()), "surface and monitor sizes must agree");
        let full = Rect::new(0, 0, frame.monitor.rect.w, frame.monitor.rect.h);
        let half = Rect::new(frame.monitor.rect.w / 4, frame.monitor.rect.h / 4, frame.monitor.rect.w / 2, frame.monitor.rect.h / 2);
        println!("monitor {} {}x{}", frame.monitor.id, full.w, full.h);
        let n = 25;
        for (name, r) in [("full monitor", full), ("half-size region", half)] {
            let mut direct = Vec::new();
            for _ in 0..n {
                let t = Instant::now();
                let b = frame.read(&gfx, r).unwrap();
                direct.push(t.elapsed().as_secs_f64() * 1000.0);
                assert_eq!(b.width() as i32, r.w);
            }
            stats(&format!("readback, region copy on release ({name})"), direct);
        }
        let t = Instant::now();
        frame.prepare_readback(&gfx).unwrap();
        println!("prepare_readback (while the overlay is up)    {:.2} ms", t.elapsed().as_secs_f64() * 1000.0);
        std::thread::sleep(Duration::from_millis(100));
        let mut last = None;
        for (name, r) in [("full monitor", full), ("half-size region", half)] {
            let mut staged = Vec::new();
            for _ in 0..n {
                let t = Instant::now();
                let b = frame.read(&gfx, r).unwrap();
                staged.push(t.elapsed().as_secs_f64() * 1000.0);
                last = Some(b);
            }
            stats(&format!("readback, staged ({name})"), staged);
        }
        let mut pixel = Vec::new();
        for k in 0..n {
            let t = Instant::now();
            let _ = frame.read(&gfx, Rect::new(10 + k, 10, 1, 1)).unwrap();
            pixel.push(t.elapsed().as_secs_f64() * 1000.0);
        }
        stats("magnifier pixel, staged", pixel);
        let bitmap = frame.read(&gfx, full).unwrap();
        let mut dib = Vec::new();
        for _ in 0..n {
            let t = Instant::now();
            let h = super::super::clipboard::build_dib(&bitmap).unwrap();
            dib.push(t.elapsed().as_secs_f64() * 1000.0);
            unsafe {
                let _ = windows::Win32::Foundation::GlobalFree(Some(h));
            }
        }
        stats("build CF_DIB (full monitor)", dib);
        drop(last);
    }

    /// PNG encoding of real screen content: the png crate (fdeflate, one core) against
    /// the parallel strip encoder. `cargo test -p lx-platform --release png_speed -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn png_speed() {
        super::super::init_process();
        let mut gfx = Gfx::new().expect("graphics device");
        let frames = capture_all(&mut gfx);
        let refs: Vec<&Frame> = frames.iter().collect();
        let primary = frames.iter().find(|f| f.monitor.primary).unwrap_or(&frames[0]);
        let desktop = frames.iter().fold(primary.monitor.rect, |a, f| a.union(&f.monitor.rect));
        let one = compose(&gfx, &refs, primary.monitor.rect).unwrap();
        let all = compose(&gfx, &refs, desktop).unwrap();
        let region = compose(&gfx, &refs, Rect::new(primary.monitor.rect.x + 100, primary.monitor.rect.y + 100, 1280, 720)).unwrap();
        for (name, b) in [("1280x720 region", &region), ("primary monitor", &one), ("all monitors", &all)] {
            let (mut old, mut new) = (Vec::new(), Vec::new());
            let (mut old_len, mut new_len) = (0, 0);
            for _ in 0..12 {
                let t = Instant::now();
                let mut out = Vec::new();
                lx_core::encode::png_single_core(b, &mut out).unwrap();
                old.push(t.elapsed().as_secs_f64() * 1000.0);
                old_len = out.len();
                let t = Instant::now();
                let mut out = Vec::new();
                lx_core::fastpng::encode(b, &mut out).unwrap();
                new.push(t.elapsed().as_secs_f64() * 1000.0);
                new_len = out.len();
            }
            println!("{name}: {}x{}", b.width(), b.height());
            stats("  png crate, fast (one core)", old);
            stats("  parallel strips, fixed code", new);
            println!("  size: {} KB -> {} KB", old_len / 1024, new_len / 1024);
            for level in [1u8, 3, 6] {
                let mut times = Vec::new();
                let mut len = 0;
                for _ in 0..8 {
                    let t = Instant::now();
                    let mut out = Vec::new();
                    lx_core::fastpng::encode_with(b, &mut out, lx_core::fastpng::Mode::Deflate(level)).unwrap();
                    times.push(t.elapsed().as_secs_f64() * 1000.0);
                    len = out.len();
                }
                stats(&format!("  parallel strips, deflate {level} ({} KB)", len / 1024), times);
            }
        }
    }

    /// Does nudging the compositor make a new duplication's first real frame arrive
    /// sooner? Alternates plain captures with captures that move a 1x1, alpha-1/255
    /// window on the target monitor right after starting. Invisible; no input.
    /// `cargo test -p lx-platform --release first_frame -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn first_frame() {
        super::super::init_process();
        use windows::core::w;
        use windows::Win32::Foundation::{COLORREF, HWND};
        use windows::Win32::UI::WindowsAndMessaging::*;
        let mut gfx = Gfx::new().expect("graphics device");
        gfx.refresh_outputs().unwrap();
        let primary = gfx.outputs().iter().find(|o| o.info.primary).map(|o| o.info.rect).unwrap();
        let hwnd = unsafe {
            let class = w!("LawyerXNudgeProbe");
            unsafe extern "system" fn proc(h: HWND, m: u32, w: windows::Win32::Foundation::WPARAM, l: windows::Win32::Foundation::LPARAM) -> windows::Win32::Foundation::LRESULT {
                DefWindowProcW(h, m, w, l)
            }
            let wc = WNDCLASSW { lpfnWndProc: Some(proc), lpszClassName: class, ..Default::default() };
            RegisterClassW(&wc);
            let ex = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST;
            let h = CreateWindowExW(ex, class, w!(""), WS_POPUP, primary.x, primary.y, 1, 1, None, None, None, None).unwrap();
            SetLayeredWindowAttributes(h, COLORREF(0), 1, LWA_ALPHA).unwrap();
            let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
            h
        };
        let nudge = |k: i32| unsafe {
            let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), primary.x + (k & 1), primary.y, 1, 1, SWP_NOACTIVATE | SWP_NOSIZE);
        };
        let (mut plain, mut nudged) = (Vec::new(), Vec::new());
        for k in 0..40 {
            let with = k % 2 == 1;
            std::thread::sleep(Duration::from_millis(60));
            let t = Instant::now();
            let mut job = CaptureJob::start_for(&mut gfx, Some(Rect::new(primary.x, primary.y, 1, 1)));
            if with {
                nudge(k);
            }
            let mut got = false;
            while job.pending() {
                if job.poll(&gfx).into_iter().any(|(_, f)| f.source == Source::DesktopDuplication) {
                    got = true;
                }
            }
            let ms = t.elapsed().as_secs_f64() * 1000.0;
            if got {
                if with { nudged.push(ms) } else { plain.push(ms) }
            }
        }
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
        stats("first real frame, plain", plain);
        stats("first real frame, compositor nudged", nudged);
    }

    /// Every monitor's first frame, the way the hotkey path takes it (`CaptureJob::start`,
    /// then polling), counting GDI fallbacks instead of leaving them out. Run with the desktop
    /// still: that is when duplication has nothing new to hand over. Invisible; no input.
    /// `cargo test -p lx-platform --release all_monitors_first_frame -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn all_monitors_first_frame() {
        super::super::init_process();
        let mut gfx = Gfx::new().expect("graphics device");
        gfx.refresh_outputs().unwrap();
        let n = gfx.outputs().len();
        let mut first = Vec::new();
        let mut all = Vec::new();
        let mut gdi = 0;
        let mut pixel = Vec::new();
        for _ in 0..20 {
            std::thread::sleep(Duration::from_millis(150));
            let t = Instant::now();
            let mut job = CaptureJob::start(&mut gfx);
            let mut times = Vec::new();
            while job.pending() {
                for (_, f) in job.poll(&gfx) {
                    times.push(t.elapsed().as_secs_f64() * 1000.0);
                    if f.source != Source::DesktopDuplication {
                        gdi += 1;
                    }
                    // The overlay's first frame reads the colour under the pointer like this,
                    // before the frame is staged for reading.
                    let tp = Instant::now();
                    let _ = f.read(&gfx, Rect::new(10, 10, 1, 1));
                    pixel.push(tp.elapsed().as_secs_f64() * 1000.0);
                }
            }
            first.push(times.iter().cloned().fold(f64::MAX, f64::min));
            all.push(times.iter().cloned().fold(0.0, f64::max));
        }
        println!("{n} monitor(s); {gdi} of {} frames fell back to GDI", 20 * n);
        stats("first monitor's frame", first);
        stats("every monitor's frame", all);
        stats("1x1 colour read of an unstaged frame", pixel);
    }

    /// Other work on the hotkey path before the overlay shows.
    /// `cargo test -p lx-platform --release hotkey_path -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn hotkey_path() {
        let mut gfx = Gfx::new().expect("graphics device");
        let (mut outs, mut wins, mut fg, mut cursor) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for _ in 0..30 {
            let t = Instant::now();
            gfx.refresh_outputs().unwrap();
            outs.push(t.elapsed().as_secs_f64() * 1000.0);
            let t = Instant::now();
            let n = super::super::wins::list_windows().len();
            wins.push(t.elapsed().as_secs_f64() * 1000.0);
            assert!(n > 0);
            let t = Instant::now();
            let _ = super::super::wins::foreground_window();
            fg.push(t.elapsed().as_secs_f64() * 1000.0);
            let t = Instant::now();
            let _ = super::super::wins::cursor_pos();
            cursor.push(t.elapsed().as_secs_f64() * 1000.0);
        }
        stats("refresh_outputs (display enumeration)", outs);
        stats("list_windows (snap targets)", wins);
        stats("foreground_window", fg);
        stats("cursor_pos", cursor);
    }
}