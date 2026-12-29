//! Makes a video's pictures smaller on the graphics card, sharper than the card's own
//! way: Lanczos, one direction after the other.

use anyhow::{Context, Result, ensure};
use windows::Win32::Graphics::{Direct3D::Fxc::D3DCompile, Direct3D::*, Direct3D11::*, Dxgi::Common::*};
use windows::Win32::Media::MediaFoundation::*;
use windows::core::{Interface, PCSTR, s};

const SHADER: &str = r"
cbuffer C : register(b0) { float2 way; float scale; float left; float4 last; };
Texture2D<float4> from : register(t0);
float4 vs(uint i : SV_VertexID) : SV_Position { return float4(i == 1 ? 3 : -1, i == 2 ? -3 : 1, 0, 1); }
float l(float x) { x *= 3.14159265; return abs(x) < 1e-4 ? 1 : sin(x) * sin(x / 3) / (x * x / 3); }
float4 ps(float4 at : SV_Position) : SV_Target {
    int2 here = int2(at.xy);
    float mid = (dot(at.xy, way) - left) * scale - (0.5 - left);
    int first = (int)ceil(mid - 3 * scale), n = (int)floor(mid + 3 * scale);
    float4 sum = 0; float all = 0;
    [loop] for (int i = first; i <= n; i++) {
        float w = l((i - mid) / scale);
        int2 p = way.x > 0 ? int2(i, here.y) : int2(here.x, i);
        sum += w * from.Load(int3(clamp(p, int2(0, 0), int2(last.xy)), 0));
        all += w;
    }
    return sum / all;
}";

fn compiled(entry: PCSTR, model: PCSTR) -> Result<Vec<u8>> {
    unsafe {
        let (mut code, mut said) = (None, None);
        let res = D3DCompile(SHADER.as_ptr() as _, SHADER.len(), None, None, None, entry, model, 0, 0, &mut code, Some(&mut said));
        let why = said.map(|b: ID3DBlob| String::from_utf8_lossy(std::slice::from_raw_parts(b.GetBufferPointer() as *const u8, b.GetBufferSize())).to_string());
        res.with_context(|| why.unwrap_or_default())?;
        let code = code.context("no shader")?;
        Ok(std::slice::from_raw_parts(code.GetBufferPointer() as *const u8, code.GetBufferSize()).to_vec())
    }
}

/// One plane's way: its pictures as they come, half made (across), and the numbers for both steps.
struct Plane {
    from: ID3D11ShaderResourceView,
    half: (ID3D11ShaderResourceView, ID3D11RenderTargetView),
    steps: [(ID3D11Buffer, (u32, u32)); 2],
    kind: DXGI_FORMAT,
}

pub(crate) struct Scaler {
    dev: ID3D11Device,
    ctx: ID3D11DeviceContext,
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    /// The decoder's picture without the lines that fill it up.
    own: ID3D11Texture2D,
    from: (u32, u32),
    planes: [Plane; 2],
    pool: IMFVideoSampleAllocatorEx,
}

impl Scaler {
    /// `from`: the picture without the lines that fill up its last blocks.
    pub fn new(card: &IMFDXGIDeviceManager, from: (u32, u32), to: &IMFMediaType) -> Result<Self> {
        unsafe {
            let dev = &device(card)?;
            let size = to.GetUINT64(&MF_MT_FRAME_SIZE)?;
            let to_size = ((size >> 32) as u32, size as u32);
            ensure!([from.0, from.1, to_size.0, to_size.1].iter().all(|n| n % 2 == 0 && *n > 0), "an odd size");
            let (v, p) = (compiled(s!("vs"), s!("vs_4_0"))?, compiled(s!("ps"), s!("ps_4_0"))?);
            let (mut vs, mut ps) = (None, None);
            dev.CreateVertexShader(&v, None, Some(&mut vs))?;
            dev.CreatePixelShader(&p, None, Some(&mut ps))?;
            let make = |(w, h): (u32, u32), kind, bind: i32| -> Result<ID3D11Texture2D> {
                let d = D3D11_TEXTURE2D_DESC { Width: w, Height: h, MipLevels: 1, ArraySize: 1, Format: kind, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_DEFAULT, BindFlags: bind as u32, ..Default::default() };
                let mut t = None;
                dev.CreateTexture2D(&d, None, Some(&mut t))?;
                t.context("no texture")
            };
            let view = |t: &ID3D11Texture2D, kind| -> Result<ID3D11ShaderResourceView> {
                let d = D3D11_SHADER_RESOURCE_VIEW_DESC { Format: kind, ViewDimension: D3D_SRV_DIMENSION_TEXTURE2D, Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 { Texture2D: D3D11_TEX2D_SRV { MostDetailedMip: 0, MipLevels: 1 } } };
                let mut v = None;
                dev.CreateShaderResourceView(t, Some(&d), Some(&mut v))?;
                v.context("no view")
            };
            let numbers = |v: [f32; 8]| -> Result<ID3D11Buffer> {
                let d = D3D11_BUFFER_DESC { ByteWidth: 32, Usage: D3D11_USAGE_IMMUTABLE, BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32, ..Default::default() };
                let mut b = None;
                dev.CreateBuffer(&d, Some(&D3D11_SUBRESOURCE_DATA { pSysMem: v.as_ptr() as _, ..Default::default() }), Some(&mut b))?;
                b.context("no buffer")
            };
            let own = make(from, DXGI_FORMAT_NV12, D3D11_BIND_SHADER_RESOURCE.0)?;
            // `left`: where a point lies in its square. Colour is stored for the left one of two points.
            let plane = |kind, between, part: u32, left: f32| -> Result<Plane> {
                let (f, t) = ((from.0 / part, from.1 / part), (to_size.0 / part, to_size.1 / part));
                let half = make((t.0, f.1), between, D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0)?;
                let mut rtv = None;
                dev.CreateRenderTargetView(&half, None, Some(&mut rtv))?;
                let last = |(w, h): (u32, u32)| (w as f32 - 1.0, h as f32 - 1.0);
                let (a, b) = (last(f), last((t.0, f.1)));
                Ok(Plane {
                    from: view(&own, kind)?,
                    half: (view(&half, between)?, rtv.context("no target")?),
                    steps: [
                        (numbers([1.0, 0.0, f.0 as f32 / t.0 as f32, left, a.0, a.1, 0.0, 0.0])?, (t.0, f.1)),
                        (numbers([0.0, 1.0, f.1 as f32 / t.1 as f32, 0.0, b.0, b.1, 0.0, 0.0])?, t),
                    ],
                    kind,
                })
            };
            let planes = [plane(DXGI_FORMAT_R8_UNORM, DXGI_FORMAT_R16_FLOAT, 1, 0.0)?, plane(DXGI_FORMAT_R8G8_UNORM, DXGI_FORMAT_R16G16_FLOAT, 2, 0.5)?];
            let mut pool: Option<IMFVideoSampleAllocatorEx> = None;
            MFCreateVideoSampleAllocatorEx(&IMFVideoSampleAllocatorEx::IID, &mut pool as *mut _ as *mut _)?;
            let pool = pool.context("no pictures")?;
            pool.SetDirectXManager(card)?;
            let mut a = None;
            MFCreateAttributes(&mut a, 2)?;
            let a = a.context("no attributes")?;
            a.SetUINT32(&MF_SA_D3D11_BINDFLAGS, (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32)?;
            a.SetUINT32(&MF_SA_D3D11_USAGE, D3D11_USAGE_DEFAULT.0 as u32)?;
            pool.InitializeSampleAllocatorEx(8, 48, &a, to)?;
            Ok(Self { dev: dev.clone(), ctx: dev.GetImmediateContext()?, vs: vs.context("no shader")?, ps: ps.context("no shader")?, own, from, planes, pool })
        }
    }

    /// This picture at the new size, on the card too, at the same time.
    pub fn small(&self, s: &IMFSample) -> Result<IMFSample> {
        unsafe {
            let (tex, sub) = texture(s)?;
            // The encoder has them all: until it gives one back.
            let t = std::time::Instant::now();
            let out = loop {
                match self.pool.AllocateSample() {
                    Err(e) if e.code() == MF_E_SAMPLEALLOCATOR_EMPTY && t.elapsed().as_secs() < 20 => std::thread::sleep(std::time::Duration::from_millis(1)),
                    s => break s?,
                }
            };
            // Else it counts as empty.
            let b = out.GetBufferByIndex(0)?;
            b.SetCurrentLength(b.cast::<IMF2DBuffer>()?.GetContiguousLength()?)?;
            let (to, at) = texture(&out)?;
            let many = self.ctx.cast::<ID3D11Multithread>()?;
            many.Enter();
            let res = self.draw(&tex, sub, &to, at);
            many.Leave();
            res?;
            out.SetSampleTime(s.GetSampleTime()?)?;
            out.SetSampleDuration(s.GetSampleDuration()?)?;
            Ok(out)
        }
    }

    unsafe fn draw(&self, tex: &ID3D11Texture2D, sub: u32, to: &ID3D11Texture2D, at: u32) -> Result<()> {
        unsafe {
            let c = &self.ctx;
            c.CopySubresourceRegion(&self.own, 0, 0, 0, 0, tex, sub, Some(&D3D11_BOX { left: 0, top: 0, front: 0, right: self.from.0, bottom: self.from.1, back: 1 }));
            c.IASetInputLayout(None);
            c.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            c.VSSetShader(&self.vs, None);
            c.PSSetShader(&self.ps, None);
            c.RSSetState(None);
            c.OMSetBlendState(None, None, u32::MAX);
            c.OMSetDepthStencilState(None, 0);
            for p in &self.planes {
                let d = D3D11_RENDER_TARGET_VIEW_DESC { Format: p.kind, ViewDimension: D3D11_RTV_DIMENSION_TEXTURE2DARRAY, Anonymous: D3D11_RENDER_TARGET_VIEW_DESC_0 { Texture2DArray: D3D11_TEX2D_ARRAY_RTV { MipSlice: 0, FirstArraySlice: at, ArraySize: 1 } } };
                let mut end = None;
                self.dev.CreateRenderTargetView(to, Some(&d), Some(&mut end))?;
                for ((from, to), (numbers, size)) in [(&p.from, &p.half.1), (&p.half.0, end.as_ref().context("no target")?)].into_iter().zip(&p.steps) {
                    c.PSSetShaderResources(0, Some(&[None]));
                    c.OMSetRenderTargets(Some(&[Some(to.clone())]), None);
                    c.PSSetShaderResources(0, Some(&[Some(from.clone())]));
                    c.PSSetConstantBuffers(0, Some(&[Some(numbers.clone())]));
                    c.RSSetViewports(Some(&[D3D11_VIEWPORT { TopLeftX: 0.0, TopLeftY: 0.0, Width: size.0 as f32, Height: size.1 as f32, MinDepth: 0.0, MaxDepth: 1.0 }]));
                    c.Draw(3, 0);
                }
            }
            c.OMSetRenderTargets(None, None);
            c.PSSetShaderResources(0, Some(&[None]));
            Ok(())
        }
    }
}

/// Where a picture lies on the card.
pub(crate) fn texture(s: &IMFSample) -> Result<(ID3D11Texture2D, u32)> {
    unsafe {
        let b: IMFDXGIBuffer = s.GetBufferByIndex(0)?.cast().context("a picture that isn't on the graphics card")?;
        let mut t = None::<ID3D11Texture2D>;
        b.GetResource(&ID3D11Texture2D::IID, &mut t as *mut _ as *mut _)?;
        Ok((t.context("no picture")?, b.GetSubresourceIndex()?))
    }
}

/// The device behind it.
pub(crate) fn device(card: &IMFDXGIDeviceManager) -> Result<ID3D11Device> {
    unsafe {
        let h = card.OpenDeviceHandle()?;
        let mut dev = None::<ID3D11Device>;
        let got = card.LockDevice(h, &ID3D11Device::IID, &mut dev as *mut _ as *mut _, true);
        let _ = card.UnlockDevice(h, false);
        let _ = card.CloseDeviceHandle(h);
        got?;
        dev.context("no graphics device")
    }
}
