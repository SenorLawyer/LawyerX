//! Direct3D 11 renderer for egui.
//!
//! LawyerX draws its whole interface with egui, but not through wgpu: a raw D3D11
//! painter shares the device that Desktop Duplication captures on, so a frozen monitor
//! frame is drawn in the overlay as a texture it already is, with no upload and no
//! readback. It also keeps the idle process small, because nothing but D3D11 is loaded.
//!
//! Colour handling mirrors egui's reference renderer: vertex colours and textures are
//! premultiplied sRGB, blended in gamma space, into a non-sRGB BGRA8 target.

use egui::epaint::{ClippedPrimitive, ImageDelta, Primitive, Vertex};
use egui::{TextureFilter, TextureId, TexturesDelta};
use std::collections::HashMap;
use windows::core::{s, Interface, Result, PCSTR};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::{ID3DBlob, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;

const SHADER: &str = r#"
cbuffer Locals : register(b0) { float2 screen; float2 pad; };
struct VSI { float2 pos : POSITION; float2 uv : TEXCOORD0; float4 col : COLOR0; };
struct VSO { float4 pos : SV_POSITION; float2 uv : TEXCOORD0; float4 col : COLOR0; };
VSO vs_main(VSI i) {
    VSO o;
    o.pos = float4(2.0 * i.pos.x / screen.x - 1.0, 1.0 - 2.0 * i.pos.y / screen.y, 0.0, 1.0);
    o.uv = i.uv;
    o.col = i.col;
    return o;
}
Texture2D tex : register(t0);
SamplerState smp : register(s0);
float4 ps_main(VSO i) : SV_TARGET { return i.col * tex.Sample(smp, i.uv); }
// Captured frames have an undefined alpha channel; treat them as opaque.
float4 ps_opaque(VSO i) : SV_TARGET { float4 t = tex.Sample(smp, i.uv); t.a = 1.0; return i.col * t; }
"#;

fn compile(entry: PCSTR, target: PCSTR) -> Result<ID3DBlob> {
    let mut blob = None;
    let mut errors = None;
    let r = unsafe {
        D3DCompile(SHADER.as_ptr() as *const _, SHADER.len(), None, None, None, entry, target, 0, 0, &mut blob, Some(&mut errors))
    };
    if let Err(e) = r {
        if let Some(err) = errors {
            let msg = unsafe { std::slice::from_raw_parts(err.GetBufferPointer() as *const u8, err.GetBufferSize()) };
            log::error!("shader compile: {}", String::from_utf8_lossy(msg));
        }
        return Err(e);
    }
    Ok(blob.unwrap())
}

fn blob_bytes(b: &ID3DBlob) -> &[u8] {
    unsafe { std::slice::from_raw_parts(b.GetBufferPointer() as *const u8, b.GetBufferSize()) }
}

struct Tex {
    _tex: ID3D11Texture2D,
    srv: ID3D11ShaderResourceView,
    nearest: bool,
    opaque: bool,
}

/// Per-device rendering state, shared by every window on that device.
pub struct Painter {
    device: ID3D11Device,
    ctx: ID3D11DeviceContext,
    factory: IDXGIFactory2,
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    ps_opaque: ID3D11PixelShader,
    layout: ID3D11InputLayout,
    blend: ID3D11BlendState,
    raster: ID3D11RasterizerState,
    linear: ID3D11SamplerState,
    nearest: ID3D11SamplerState,
    locals: ID3D11Buffer,
    vbuf: Option<(ID3D11Buffer, usize)>,
    ibuf: Option<(ID3D11Buffer, usize)>,
    verts: Vec<Vertex>,
    indices: Vec<u32>,
}

/// A window's swap chain plus the textures its egui context owns.
pub struct Surface {
    /// Present for windows; `None` for an offscreen surface.
    swapchain: Option<IDXGISwapChain1>,
    /// Render target of an offscreen surface (used to export an annotated image).
    offscreen: Option<ID3D11Texture2D>,
    rtv: Option<ID3D11RenderTargetView>,
    size: [u32; 2],
    textures: HashMap<TextureId, Tex>,
    next_user: u64,
}

/// Compiled shader bytecode. Compiling needs no device, so start-up does it on a thread of
/// its own while the device is being created.
#[derive(Clone)]
pub struct Shaders {
    vs: Vec<u8>,
    ps: Vec<u8>,
    ps_opaque: Vec<u8>,
}

impl Shaders {
    pub fn compile() -> Result<Self> {
        Ok(Self {
            vs: blob_bytes(&compile(s!("vs_main"), s!("vs_4_0"))?).to_vec(),
            ps: blob_bytes(&compile(s!("ps_main"), s!("ps_4_0"))?).to_vec(),
            ps_opaque: blob_bytes(&compile(s!("ps_opaque"), s!("ps_4_0"))?).to_vec(),
        })
    }
}

impl Painter {
    pub fn new(device: &ID3D11Device, ctx: &ID3D11DeviceContext) -> Result<Self> {
        Self::with_shaders(device, ctx, &Shaders::compile()?)
    }

    pub fn with_shaders(device: &ID3D11Device, ctx: &ID3D11DeviceContext, shaders: &Shaders) -> Result<Self> {
        let vs_bytes = &shaders.vs;
        unsafe {
            let mut vs = None;
            device.CreateVertexShader(&shaders.vs, None, Some(&mut vs))?;
            let mut ps = None;
            device.CreatePixelShader(&shaders.ps, None, Some(&mut ps))?;
            let mut ps_opaque = None;
            device.CreatePixelShader(&shaders.ps_opaque, None, Some(&mut ps_opaque))?;

            let elem = |name: PCSTR, format, offset| D3D11_INPUT_ELEMENT_DESC {
                SemanticName: name,
                SemanticIndex: 0,
                Format: format,
                InputSlot: 0,
                AlignedByteOffset: offset,
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
            };
            let mut layout = None;
            device.CreateInputLayout(
                &[
                    elem(s!("POSITION"), DXGI_FORMAT_R32G32_FLOAT, 0),
                    elem(s!("TEXCOORD"), DXGI_FORMAT_R32G32_FLOAT, 8),
                    elem(s!("COLOR"), DXGI_FORMAT_R8G8B8A8_UNORM, 16),
                ],
                vs_bytes,
                Some(&mut layout),
            )?;

            let mut bd = D3D11_BLEND_DESC::default();
            bd.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
                BlendEnable: true.into(),
                SrcBlend: D3D11_BLEND_ONE,
                DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
                BlendOp: D3D11_BLEND_OP_ADD,
                SrcBlendAlpha: D3D11_BLEND_INV_DEST_ALPHA,
                DestBlendAlpha: D3D11_BLEND_ONE,
                BlendOpAlpha: D3D11_BLEND_OP_ADD,
                RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
            };
            let mut blend = None;
            device.CreateBlendState(&bd, Some(&mut blend))?;

            let rd = D3D11_RASTERIZER_DESC {
                FillMode: D3D11_FILL_SOLID,
                CullMode: D3D11_CULL_NONE,
                ScissorEnable: true.into(),
                DepthClipEnable: false.into(),
                ..Default::default()
            };
            let mut raster = None;
            device.CreateRasterizerState(&rd, Some(&mut raster))?;

            let sampler = |filter| -> Result<ID3D11SamplerState> {
                let sd = D3D11_SAMPLER_DESC {
                    Filter: filter,
                    AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
                    AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
                    AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
                    MaxLOD: f32::MAX,
                    ..Default::default()
                };
                let mut s = None;
                device.CreateSamplerState(&sd, Some(&mut s))?;
                Ok(s.unwrap())
            };
            let linear = sampler(D3D11_FILTER_MIN_MAG_MIP_LINEAR)?;
            let nearest = sampler(D3D11_FILTER_MIN_MAG_MIP_POINT)?;

            let cb = D3D11_BUFFER_DESC {
                ByteWidth: 16,
                Usage: D3D11_USAGE_DYNAMIC,
                BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
                ..Default::default()
            };
            let mut locals = None;
            device.CreateBuffer(&cb, None, Some(&mut locals))?;

            let dxgi: IDXGIDevice = device.cast()?;
            let adapter = dxgi.GetAdapter()?;
            let factory: IDXGIFactory2 = adapter.GetParent()?;

            Ok(Self {
                device: device.clone(),
                ctx: ctx.clone(),
                factory,
                vs: vs.unwrap(),
                ps: ps.unwrap(),
                ps_opaque: ps_opaque.unwrap(),
                layout: layout.unwrap(),
                blend: blend.unwrap(),
                raster: raster.unwrap(),
                linear,
                nearest,
                locals: locals.unwrap(),
                vbuf: None,
                ibuf: None,
                verts: Vec::new(),
                indices: Vec::new(),
            })
        }
    }

    pub fn create_surface(&self, hwnd: HWND, width: u32, height: u32) -> Result<Surface> {
        let desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: width.max(1),
            Height: height.max(1),
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            Stereo: false.into(),
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            Scaling: DXGI_SCALING_NONE,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
            AlphaMode: DXGI_ALPHA_MODE_IGNORE,
            Flags: 0,
        };
        unsafe {
            let swapchain = self.factory.CreateSwapChainForHwnd(&self.device, hwnd, &desc, None, None)?;
            let _ = self.factory.MakeWindowAssociation(hwnd, DXGI_MWA_NO_ALT_ENTER | DXGI_MWA_NO_WINDOW_CHANGES);
            Ok(Surface { swapchain: Some(swapchain), offscreen: None, rtv: None, size: [width.max(1), height.max(1)], textures: HashMap::new(), next_user: 1 })
        }
    }

    /// Creates a surface that renders into a texture instead of a window. The same
    /// painting code then produces an image file: what is exported is what was shown.
    pub fn create_offscreen(&self, width: u32, height: u32) -> Result<Surface> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: width.max(1),
            Height: height.max(1),
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let mut tex = None;
        unsafe { self.device.CreateTexture2D(&desc, None, Some(&mut tex))? };
        Ok(Surface { swapchain: None, offscreen: tex, rtv: None, size: [width.max(1), height.max(1)], textures: HashMap::new(), next_user: 1 })
    }

    /// Reads an offscreen surface back as a bitmap.
    /// The surface's pixels, opaque (screenshots in tests).
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn read_offscreen(&self, surface: &Surface) -> Result<lx_core::Bitmap> {
        let mut out = self.read_offscreen_alpha(surface)?;
        out.make_opaque();
        Ok(out)
    }

    /// The surface's pixels with their alpha as drawn (premultiplied).
    pub fn read_offscreen_alpha(&self, surface: &Surface) -> Result<lx_core::Bitmap> {
        let Some(tex) = &surface.offscreen else { return Err(windows::core::Error::from(windows::Win32::Foundation::E_UNEXPECTED)) };
        let [w, h] = surface.size;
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
        let mut out = lx_core::Bitmap::new(w, h);
        unsafe {
            let mut staging = None;
            self.device.CreateTexture2D(&desc, None, Some(&mut staging))?;
            let staging = staging.unwrap();
            self.ctx.OMSetRenderTargets(None, None);
            self.ctx.CopyResource(&staging, tex);
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            self.ctx.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
            let row = w as usize * 4;
            let dst = out.bgra_mut();
            for y in 0..h as usize {
                std::ptr::copy_nonoverlapping((mapped.pData as *const u8).add(y * mapped.RowPitch as usize), dst.as_mut_ptr().add(y * row), row);
            }
            self.ctx.Unmap(&staging, 0);
        }
        Ok(out)
    }

    fn rtv(&self, surface: &mut Surface) -> Result<ID3D11RenderTargetView> {
        if let Some(r) = &surface.rtv {
            return Ok(r.clone());
        }
        unsafe {
            let back: ID3D11Texture2D = match (&surface.swapchain, &surface.offscreen) {
                (Some(sc), _) => sc.GetBuffer(0)?,
                (None, Some(tex)) => tex.clone(),
                (None, None) => return Err(windows::core::Error::from(windows::Win32::Foundation::E_UNEXPECTED)),
            };
            let mut rtv = None;
            self.device.CreateRenderTargetView(&back, None, Some(&mut rtv))?;
            surface.rtv = rtv.clone();
            Ok(rtv.unwrap())
        }
    }

    pub fn resize(&self, surface: &mut Surface, width: u32, height: u32) -> Result<()> {
        let (w, h) = (width.max(1), height.max(1));
        if surface.size == [w, h] {
            return Ok(());
        }
        let Some(swapchain) = surface.swapchain.clone() else { return Ok(()) };
        surface.rtv = None;
        unsafe {
            self.ctx.OMSetRenderTargets(None, None);
            swapchain.ResizeBuffers(0, w, h, DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG(0))?;
        }
        surface.size = [w, h];
        Ok(())
    }

    fn apply_delta(&self, surface: &mut Surface, id: TextureId, delta: &ImageDelta) -> Result<()> {
        let egui::ImageData::Color(image) = &delta.image;
        let [w, h] = [image.width() as u32, image.height() as u32];
        let bytes = image.as_raw();
        let nearest = delta.options.magnification == TextureFilter::Nearest;
        unsafe {
            if let Some([x, y]) = delta.pos {
                if let Some(tex) = surface.textures.get(&id) {
                    let dst = D3D11_BOX { left: x as u32, top: y as u32, front: 0, right: x as u32 + w, bottom: y as u32 + h, back: 1 };
                    self.ctx.UpdateSubresource(&tex._tex, 0, Some(&dst), bytes.as_ptr() as *const _, w * 4, 0);
                }
                return Ok(());
            }
            let desc = D3D11_TEXTURE2D_DESC {
                Width: w,
                Height: h,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            };
            let init = D3D11_SUBRESOURCE_DATA { pSysMem: bytes.as_ptr() as *const _, SysMemPitch: w * 4, SysMemSlicePitch: 0 };
            let mut tex = None;
            self.device.CreateTexture2D(&desc, Some(&init), Some(&mut tex))?;
            let tex = tex.unwrap();
            let mut srv = None;
            self.device.CreateShaderResourceView(&tex, None, Some(&mut srv))?;
            surface.textures.insert(id, Tex { _tex: tex, srv: srv.unwrap(), nearest, opaque: false });
        }
        Ok(())
    }

    /// Makes a D3D texture (a captured frame, an image being edited) drawable in this
    /// window. The texture must live on this painter's device.
    pub fn register_texture(&self, surface: &mut Surface, texture: &ID3D11Texture2D, nearest: bool, opaque: bool) -> Result<TextureId> {
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        let mut srv = None;
        unsafe {
            texture.GetDesc(&mut desc);
            self.device.CreateShaderResourceView(texture, None, Some(&mut srv))?;
        }
        let id = TextureId::User(surface.next_user);
        surface.next_user += 1;
        surface.textures.insert(id, Tex { _tex: texture.clone(), srv: srv.unwrap(), nearest, opaque });
        Ok(id)
    }

    /// Uploads BGRA pixels as a new texture drawable in this window.
    pub fn upload_bgra(&self, surface: &mut Surface, width: u32, height: u32, bgra: &[u8], nearest: bool) -> Result<TextureId> {
        let tex = lx_platform::os::gfx::texture_from_bgra(&self.device, width, height, bgra)?;
        self.register_texture(surface, &tex, nearest, false)
    }

    /// Uploads BGRA pixels once and returns two handles to the same texture: smooth
    /// sampling and nearest sampling. Costs one texture, not two.
    pub fn upload_bgra_pair(&self, surface: &mut Surface, width: u32, height: u32, bgra: &[u8]) -> Result<[TextureId; 2]> {
        let tex = lx_platform::os::gfx::texture_from_bgra(&self.device, width, height, bgra)?;
        Ok([self.register_texture(surface, &tex, false, false)?, self.register_texture(surface, &tex, true, false)?])
    }

    fn ensure_buffer(&self, slot: &mut Option<(ID3D11Buffer, usize)>, bytes: usize, bind: D3D11_BIND_FLAG) -> Result<ID3D11Buffer> {
        if let Some((buf, cap)) = slot {
            if *cap >= bytes {
                return Ok(buf.clone());
            }
        }
        let cap = bytes.next_power_of_two().max(64 * 1024);
        let desc = D3D11_BUFFER_DESC {
            ByteWidth: cap as u32,
            Usage: D3D11_USAGE_DYNAMIC,
            BindFlags: bind.0 as u32,
            CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
            ..Default::default()
        };
        let mut buf = None;
        unsafe { self.device.CreateBuffer(&desc, None, Some(&mut buf))? };
        let buf = buf.unwrap();
        *slot = Some((buf.clone(), cap));
        Ok(buf)
    }

    unsafe fn write(&self, buf: &ID3D11Buffer, src: *const u8, len: usize) -> Result<()> {
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        self.ctx.Map(buf, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped))?;
        std::ptr::copy_nonoverlapping(src, mapped.pData as *mut u8, len);
        self.ctx.Unmap(buf, 0);
        Ok(())
    }

    /// Renders one egui frame into the surface's back buffer.
    pub fn paint(
        &mut self,
        surface: &mut Surface,
        clear: [f32; 4],
        pixels_per_point: f32,
        primitives: &[ClippedPrimitive],
        delta: &mut TexturesDelta,
    ) -> Result<()> {
        // egui requires the delta to be consumed; take it up front so every exit path has.
        let set = std::mem::take(&mut delta.set);
        let free = std::mem::take(&mut delta.free);
        for (id, deltas) in &set {
            // Whole-texture updates must be applied before partial ones.
            for d in deltas.iter().filter(|d| d.pos.is_none()).chain(deltas.iter().filter(|d| d.pos.is_some())) {
                // One failed texture must not stop the rest of the frame.
                if let Err(e) = self.apply_delta(surface, *id, d) {
                    log::error!("texture update failed: {e}");
                }
            }
        }

        self.verts.clear();
        self.indices.clear();
        struct Draw {
            clip: RECT,
            texture: TextureId,
            index_start: u32,
            index_count: u32,
            vertex_base: i32,
        }
        let mut draws: Vec<Draw> = Vec::with_capacity(primitives.len());
        let [sw, sh] = surface.size;
        for p in primitives {
            let Primitive::Mesh(mesh) = &p.primitive else { continue };
            if mesh.indices.is_empty() {
                continue;
            }
            let c = p.clip_rect;
            let clip = RECT {
                left: ((c.min.x * pixels_per_point).round() as i32).clamp(0, sw as i32),
                top: ((c.min.y * pixels_per_point).round() as i32).clamp(0, sh as i32),
                right: ((c.max.x * pixels_per_point).round() as i32).clamp(0, sw as i32),
                bottom: ((c.max.y * pixels_per_point).round() as i32).clamp(0, sh as i32),
            };
            if clip.right <= clip.left || clip.bottom <= clip.top {
                continue;
            }
            draws.push(Draw {
                clip,
                texture: mesh.texture_id,
                index_start: self.indices.len() as u32,
                index_count: mesh.indices.len() as u32,
                vertex_base: self.verts.len() as i32,
            });
            self.verts.extend_from_slice(&mesh.vertices);
            self.indices.extend_from_slice(&mesh.indices);
        }

        let rtv = self.rtv(surface)?;
        unsafe {
            let ctx = &self.ctx;
            ctx.OMSetRenderTargets(Some(&[Some(rtv.clone())]), None);
            ctx.ClearRenderTargetView(&rtv, &clear);
            if !draws.is_empty() {
                let vbytes = self.verts.len() * std::mem::size_of::<Vertex>();
                let ibytes = self.indices.len() * 4;
                let mut vslot = self.vbuf.take();
                let mut islot = self.ibuf.take();
                let vbuf = self.ensure_buffer(&mut vslot, vbytes, D3D11_BIND_VERTEX_BUFFER)?;
                let ibuf = self.ensure_buffer(&mut islot, ibytes, D3D11_BIND_INDEX_BUFFER)?;
                self.vbuf = vslot;
                self.ibuf = islot;
                self.write(&vbuf, self.verts.as_ptr() as *const u8, vbytes)?;
                self.write(&ibuf, self.indices.as_ptr() as *const u8, ibytes)?;

                let locals = [sw as f32 / pixels_per_point, sh as f32 / pixels_per_point, 0.0, 0.0];
                self.write(&self.locals, locals.as_ptr() as *const u8, 16)?;

                let vp = D3D11_VIEWPORT { TopLeftX: 0.0, TopLeftY: 0.0, Width: sw as f32, Height: sh as f32, MinDepth: 0.0, MaxDepth: 1.0 };
                ctx.RSSetViewports(Some(&[vp]));
                ctx.RSSetState(&self.raster);
                ctx.OMSetBlendState(&self.blend, None, 0xffff_ffff);
                ctx.IASetInputLayout(&self.layout);
                ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
                let stride = std::mem::size_of::<Vertex>() as u32;
                let offset = 0u32;
                ctx.IASetVertexBuffers(0, 1, Some(&Some(vbuf)), Some(&stride), Some(&offset));
                ctx.IASetIndexBuffer(&ibuf, DXGI_FORMAT_R32_UINT, 0);
                ctx.VSSetShader(&self.vs, None);
                ctx.VSSetConstantBuffers(0, Some(&[Some(self.locals.clone())]));

                for d in &draws {
                    let Some(tex) = surface.textures.get(&d.texture) else { continue };
                    ctx.RSSetScissorRects(Some(&[d.clip]));
                    ctx.PSSetShader(if tex.opaque { &self.ps_opaque } else { &self.ps }, None);
                    ctx.PSSetShaderResources(0, Some(&[Some(tex.srv.clone())]));
                    ctx.PSSetSamplers(0, Some(&[Some(if tex.nearest { self.nearest.clone() } else { self.linear.clone() })]));
                    ctx.DrawIndexed(d.index_count, d.index_start, d.vertex_base);
                }
                ctx.PSSetShaderResources(0, Some(&[None]));
            }
        }

        for id in &free {
            surface.textures.remove(id);
        }
        Ok(())
    }

    /// Shows the back buffer. `vsync` paces ordinary windows; the capture overlay
    /// presents without waiting so the newest pointer position is always on screen.
    pub fn present(&self, surface: &mut Surface, vsync: bool) {
        if let Some(swapchain) = &surface.swapchain {
            unsafe {
                let _ = swapchain.Present(if vsync { 1 } else { 0 }, DXGI_PRESENT(0));
            }
        }
    }
}

impl Surface {
    pub fn free_texture(&mut self, id: TextureId) {
        self.textures.remove(&id);
    }

}

/// The largest texture side the renderer takes (Direct3D 11): images up to this are shown whole.
pub const MAX_TEXTURE_SIDE: usize = 16384;

/// egui makes each window's glyph atlas as wide as the `max_texture_side` it is given, and lets it
/// grow as tall (epaint `GlyphAtlas::new`), doubling its height as glyphs are added. At 16384 wide
/// even a few glyphs took 2-16 MB per window (on the CPU, and again on the GPU); 2048 by 2048
/// holds thousands of interface-size glyphs. Measured (`bench/idle.ps1`): main window open, 87.7 ->
/// 63.8 MB private.
pub const ATLAS_UI: usize = 2048;

/// The region overlay draws annotation text at the sizes chosen for it, so it has more room.
pub const ATLAS_OVERLAY: usize = 4096;

/// The editor draws text at any size times the zoom: the atlas it has always had.
pub const ATLAS_EDITOR: usize = MAX_TEXTURE_SIDE;

/// `Context::load_texture` without its debug-build check against the window's `max_texture_side`,
/// which here sizes only the glyph atlas (see `ATLAS_UI`); an image may be as large as
/// `MAX_TEXTURE_SIDE`, as it always could in release builds.
pub fn load_texture(ctx: &egui::Context, name: impl Into<String>, image: impl Into<egui::ImageData>, options: egui::TextureOptions) -> egui::TextureHandle {
    let manager = ctx.tex_manager();
    let id = manager.write().alloc(name.into(), image.into(), options);
    egui::TextureHandle::new(manager, id)
}
