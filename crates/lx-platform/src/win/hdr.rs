//! HDR displays (ShareX's MonitorColorInfo, DisplayConfigHelper.GetSdrWhiteScale and
//! HdrToneMapShader): an HDR desktop captured as FP16 scRGB (1.0 = 80 nits) is turned back
//! into SDR sRGB by dividing by the SDR white level, then only the highlights brighter than
//! SDR white are compressed.

use windows::core::{s, Interface, Result};
use windows::Win32::Devices::Display::*;
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Gdi::HMONITOR;

const SCRGB_NITS: f32 = 80.0;
const DEFAULT_PEAK_NITS: f32 = 1000.0;

/// How a monitor shows colour.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColorInfo {
    pub hdr: bool,
    /// SDR white in scRGB units, from Windows' "SDR content brightness".
    pub sdr_white_scale: f32,
    /// The display's peak luminance.
    pub peak_nits: f32,
}

impl ColorInfo {
    pub const SDR: ColorInfo = ColorInfo { hdr: false, sdr_white_scale: 1.0, peak_nits: SCRGB_NITS };

    /// The display's peak relative to SDR white: the highlight headroom to compress.
    pub fn relative_peak(&self) -> f32 {
        (self.peak_nits / (SCRGB_NITS * self.sdr_white_scale)).clamp(1.25, 125.0)
    }

    /// MonitorColorInfo.Get; SDR when anything can't be read.
    pub fn of(monitor: HMONITOR) -> ColorInfo {
        let Ok(factory) = (unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }) else { return Self::SDR };
        let mut ai = 0;
        while let Ok(adapter) = unsafe { factory.EnumAdapters1(ai) } {
            ai += 1;
            let mut oi = 0;
            while let Ok(output) = unsafe { adapter.EnumOutputs(oi) } {
                oi += 1;
                let Ok(d) = (unsafe { output.GetDesc() }) else { continue };
                if d.Monitor != monitor {
                    continue;
                }
                let Some(d1) = output.cast::<IDXGIOutput6>().ok().and_then(|o| unsafe { o.GetDesc1() }.ok()) else { return Self::SDR };
                if d1.ColorSpace != DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020 {
                    return Self::SDR;
                }
                let peak = if d1.MaxLuminance.is_finite() && d1.MaxLuminance >= SCRGB_NITS { d1.MaxLuminance } else { DEFAULT_PEAK_NITS };
                return ColorInfo { hdr: true, sdr_white_scale: sdr_white_scale(&super::from_wide(&d.DeviceName)), peak_nits: peak };
            }
        }
        Self::SDR
    }
}

/// GetSdrWhiteScale: Windows' SDR white level for a display (`\\.\DISPLAY1`), 1.0 = 80 nits.
pub fn sdr_white_scale(device: &str) -> f32 {
    unsafe {
        let (mut np, mut nm) = (0u32, 0u32);
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut np, &mut nm) != ERROR_SUCCESS {
            return 1.0;
        }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); np as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); nm as usize];
        if QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, &mut np, paths.as_mut_ptr(), &mut nm, modes.as_mut_ptr(), None) != ERROR_SUCCESS {
            return 1.0;
        }
        for p in &paths[..np as usize] {
            let mut name = DISPLAYCONFIG_SOURCE_DEVICE_NAME {
                header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                    r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                    size: std::mem::size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32,
                    adapterId: p.sourceInfo.adapterId,
                    id: p.sourceInfo.id,
                },
                ..Default::default()
            };
            if DisplayConfigGetDeviceInfo(&mut name.header) != 0 || !super::from_wide(&name.viewGdiDeviceName).eq_ignore_ascii_case(device) {
                continue;
            }
            let mut white = DISPLAYCONFIG_SDR_WHITE_LEVEL {
                header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                    r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL,
                    size: std::mem::size_of::<DISPLAYCONFIG_SDR_WHITE_LEVEL>() as u32,
                    adapterId: p.targetInfo.adapterId,
                    id: p.targetInfo.id,
                },
                ..Default::default()
            };
            if DisplayConfigGetDeviceInfo(&mut white.header) == 0 && white.SDRWhiteLevel > 0 {
                return (white.SDRWhiteLevel as f32 / 1000.0).clamp(1.0, 125.0);
            }
        }
    }
    1.0
}

const SHADER: &str = r#"
Texture2D<float4> source : register(t0);
cbuffer Constants : register(b0)
{
    float inversePaperWhite;
    float relativePeak;
    int2 offset;
};
struct Vertex { float4 position : SV_Position; };
Vertex VS(uint id : SV_VertexID)
{
    float2 uv = float2((id << 1) & 2, id & 2);
    Vertex output;
    output.position = float4(uv.x * 2 - 1, 1 - uv.y * 2, 0, 1);
    return output;
}
static const float knee = 0.75;
float Shoulder(float value)
{
    if (value <= knee) return value;
    float peak = max(relativePeak, knee + 0.001);
    float normalized = saturate((value - knee) / (peak - knee));
    float strength = (peak - knee) / (1 - knee);
    return knee + (1 - knee) * strength * normalized / (1 + (strength - 1) * normalized);
}
float3 ToneMap(float3 color)
{
    float maximum = max(color.r, max(color.g, color.b));
    if (maximum <= 1) return color;
    float luminance = dot(color, float3(0.2126, 0.7152, 0.0722));
    float mapped = Shoulder(luminance);
    if (luminance > 0.00001) color *= mapped / luminance;
    maximum = max(color.r, max(color.g, color.b));
    if (maximum > 1)
    {
        float gray = saturate(mapped);
        float chroma = maximum > gray ? (1 - gray) / (maximum - gray) : 0;
        color = gray + (color - gray) * chroma;
    }
    return color;
}
float3 EncodeSrgb(float3 color)
{
    float3 low = color * 12.92;
    float3 high = 1.055 * pow(color, 1 / 2.4) - 0.055;
    return lerp(high, low, step(color, 0.0031308));
}
float4 PS(Vertex input) : SV_Target
{
    float3 color = source.Load(int3(int2(input.position.xy) - offset, 0)).rgb * inversePaperWhite;
    color = ToneMap(max(color, 0));
    return float4(EncodeSrgb(saturate(color)), 1);
}
"#;

/// HdrToneMapShader: draws an FP16 scRGB texture into a BGRA render target.
pub struct ToneMap {
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    constants: ID3D11Buffer,
    rasterizer: ID3D11RasterizerState,
}

impl ToneMap {
    pub fn new(device: &ID3D11Device) -> Result<ToneMap> {
        let compile = |entry, target| -> Result<ID3DBlob> {
            let mut blob = None;
            unsafe { D3DCompile(SHADER.as_ptr() as *const _, SHADER.len(), None, None, None, entry, target, 0, 0, &mut blob, None)? };
            blob.ok_or_else(|| windows::core::Error::from(windows::Win32::Foundation::E_FAIL))
        };
        let bytes = |b: &ID3DBlob| unsafe { std::slice::from_raw_parts(b.GetBufferPointer() as *const u8, b.GetBufferSize()) };
        let (vsb, psb) = (compile(s!("VS"), s!("vs_5_0"))?, compile(s!("PS"), s!("ps_5_0"))?);
        let (mut vs, mut ps, mut constants, mut rasterizer) = (None, None, None, None);
        unsafe {
            device.CreateVertexShader(bytes(&vsb), None, Some(&mut vs))?;
            device.CreatePixelShader(bytes(&psb), None, Some(&mut ps))?;
            let desc = D3D11_BUFFER_DESC { ByteWidth: 16, Usage: D3D11_USAGE_DEFAULT, BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32, ..Default::default() };
            device.CreateBuffer(&desc, None, Some(&mut constants))?;
            let r = D3D11_RASTERIZER_DESC { FillMode: D3D11_FILL_SOLID, CullMode: D3D11_CULL_NONE, DepthClipEnable: true.into(), ..Default::default() };
            device.CreateRasterizerState(&r, Some(&mut rasterizer))?;
        }
        Ok(ToneMap { vs: vs.unwrap(), ps: ps.unwrap(), constants: constants.unwrap(), rasterizer: rasterizer.unwrap() })
    }

    /// Writes `source` (an FP16 texture the size of the area) into `target` at (x, y, w, h).
    /// The caller holds the device's multithread lock when the context is shared.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(&self, ctx: &ID3D11DeviceContext, target: &ID3D11RenderTargetView, source: &ID3D11ShaderResourceView, x: i32, y: i32, w: u32, h: u32, color: ColorInfo) {
        #[repr(C)]
        struct Constants {
            inverse_paper_white: f32,
            relative_peak: f32,
            x: i32,
            y: i32,
        }
        let values = Constants { inverse_paper_white: 1.0 / color.sdr_white_scale, relative_peak: color.relative_peak(), x, y };
        unsafe {
            ctx.UpdateSubresource(&self.constants, 0, None, &values as *const _ as *const _, 0, 0);
            ctx.IASetInputLayout(None);
            ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            ctx.VSSetShader(&self.vs, None);
            ctx.PSSetShader(&self.ps, None);
            ctx.PSSetConstantBuffers(0, Some(&[Some(self.constants.clone())]));
            ctx.PSSetShaderResources(0, Some(&[Some(source.clone())]));
            ctx.RSSetState(&self.rasterizer);
            ctx.RSSetViewports(Some(&[D3D11_VIEWPORT { TopLeftX: x as f32, TopLeftY: y as f32, Width: w as f32, Height: h as f32, MinDepth: 0.0, MaxDepth: 1.0 }]));
            ctx.OMSetBlendState(None, None, 0xffff_ffff);
            ctx.OMSetRenderTargets(Some(&[Some(target.clone())]), None);
            ctx.Draw(3, 0);
            // Unbind before the video processor or encoder reads the target.
            ctx.PSSetShaderResources(0, Some(&[None]));
            ctx.OMSetRenderTargets(None, None);
        }
    }
}

/// The tone curve on the CPU, for one linear scRGB pixel already divided by SDR white;
/// returns sRGB-encoded 0..=1. Same maths as the shader.
#[cfg(test)]
pub fn tone_map_pixel(rgb: [f32; 3], relative_peak: f32) -> [f32; 3] {
    const KNEE: f32 = 0.75;
    let shoulder = |v: f32| {
        if v <= KNEE {
            return v;
        }
        let peak = relative_peak.max(KNEE + 0.001);
        let n = ((v - KNEE) / (peak - KNEE)).clamp(0.0, 1.0);
        let strength = (peak - KNEE) / (1.0 - KNEE);
        KNEE + (1.0 - KNEE) * strength * n / (1.0 + (strength - 1.0) * n)
    };
    let mut c = rgb.map(|v| if v.is_nan() { 0.0 } else { v.max(0.0) });
    let max = c[0].max(c[1]).max(c[2]);
    if max > 1.0 {
        let lum = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
        let mapped = shoulder(lum);
        if lum > 0.00001 {
            c = c.map(|v| v * mapped / lum);
        }
        let max = c[0].max(c[1]).max(c[2]);
        if max > 1.0 {
            let gray = mapped.clamp(0.0, 1.0);
            let chroma = if max > gray { (1.0 - gray) / (max - gray) } else { 0.0 };
            c = c.map(|v| gray + (v - gray) * chroma);
        }
    }
    c.map(|v| {
        let v = v.clamp(0.0, 1.0);
        if v <= 0.0031308 {
            v * 12.92
        } else {
            1.055 * v.powf(1.0 / 2.4) - 0.055
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sdr_content_passes_and_highlights_compress() {
        let p = tone_map_pixel([0.5, 0.5, 0.5], 12.5);
        assert!((p[0] - 0.7354).abs() < 0.001);
        let w = tone_map_pixel([1.0, 1.0, 1.0], 12.5);
        assert!((w[0] - 1.0).abs() < 1e-5);
        let bright = tone_map_pixel([6.0, 3.0, 1.0], 12.5);
        assert!(bright.iter().all(|v| (0.0..=1.0).contains(v)));
        assert!(bright[0] >= bright[1] && bright[1] >= bright[2]);
        assert_eq!(tone_map_pixel([-1.0, f32::NAN, 0.0], 12.5), [0.0, 0.0, 0.0]);
    }

    #[test]
    fn relative_peak_is_bounded() {
        assert_eq!(ColorInfo::SDR.relative_peak(), 1.25);
        let c = ColorInfo { hdr: true, sdr_white_scale: 2.5, peak_nits: 1000.0 };
        assert_eq!(c.relative_peak(), 5.0);
    }

    #[test]
    fn the_shader_compiles_and_maps_on_the_gpu() {
        let mut device = None;
        let mut ctx = None;
        let made = unsafe {
            D3D11CreateDevice(None, D3D_DRIVER_TYPE_WARP, Default::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut device), None, Some(&mut ctx))
        };
        if made.is_err() {
            return;
        }
        let (device, ctx) = (device.unwrap(), ctx.unwrap());
        let tm = ToneMap::new(&device).unwrap();
        let tex = |format, bind: i32, usage, cpu: i32, data: Option<&D3D11_SUBRESOURCE_DATA>| {
            let d = D3D11_TEXTURE2D_DESC { Width: 2, Height: 1, MipLevels: 1, ArraySize: 1, Format: format, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: usage, BindFlags: bind as u32, CPUAccessFlags: cpu as u32, MiscFlags: 0 };
            let mut t = None;
            unsafe { device.CreateTexture2D(&d, data.map(|d| d as *const _), Some(&mut t)) }.unwrap();
            t.unwrap()
        };
        // Two pixels: SDR white at 2.5x (200 nits) and a 4x brighter highlight, as f16.
        let half = |v: f32| -> u16 { half_bits(v) };
        let px: [u16; 8] = [half(2.5), half(2.5), half(2.5), half(1.0), half(10.0), half(10.0), half(10.0), half(1.0)];
        let init = D3D11_SUBRESOURCE_DATA { pSysMem: px.as_ptr() as *const _, SysMemPitch: 16, SysMemSlicePitch: 0 };
        let src = tex(DXGI_FORMAT_R16G16B16A16_FLOAT, D3D11_BIND_SHADER_RESOURCE.0, D3D11_USAGE_DEFAULT, 0, Some(&init));
        let dst = tex(DXGI_FORMAT_B8G8R8A8_UNORM, D3D11_BIND_RENDER_TARGET.0, D3D11_USAGE_DEFAULT, 0, None);
        let staging = tex(DXGI_FORMAT_B8G8R8A8_UNORM, 0, D3D11_USAGE_STAGING, D3D11_CPU_ACCESS_READ.0, None);
        let (mut srv, mut rtv) = (None, None);
        unsafe {
            device.CreateShaderResourceView(&src, None, Some(&mut srv)).unwrap();
            device.CreateRenderTargetView(&dst, None, Some(&mut rtv)).unwrap();
        }
        let color = ColorInfo { hdr: true, sdr_white_scale: 2.5, peak_nits: 1000.0 };
        tm.draw(&ctx, &rtv.unwrap(), &srv.unwrap(), 0, 0, 2, 1, color);
        unsafe {
            ctx.CopyResource(&staging, &dst);
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            ctx.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut m)).unwrap();
            let b = std::slice::from_raw_parts(m.pData as *const u8, 8).to_vec();
            ctx.Unmap(&staging, 0);
            // SDR white stays white; the highlight is clipped into range, also white (grey).
            assert_eq!(&b[0..3], &[255, 255, 255]);
            assert!(b[4] > 250);
        }
    }

    fn half_bits(v: f32) -> u16 {
        let b = v.to_bits();
        let sign = ((b >> 16) & 0x8000) as u16;
        let exp = ((b >> 23) & 0xff) as i32 - 127 + 15;
        let man = ((b >> 13) & 0x3ff) as u16;
        if v == 0.0 {
            return sign;
        }
        sign | ((exp as u16) << 10) | man
    }
}
