//! On-demand desktop capture into a single GPU texture, then Direct2D
//! straight into the flip chain. Only an 8x8 opaque marker is visible.
use super::*;
use std::{thread::sleep, time::Duration};
use windows::{
    core::w,
    Win32::{
        Foundation::{E_FAIL, HWND, RECT},
        Graphics::{Dwm::DwmFlush, Gdi::*},
        System::Threading::*,
        UI::WindowsAndMessaging::*,
    },
};
const SIDE: i32 = 8;

struct Window(HWND);
impl Drop for Window {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.0);
        }
    }
}
struct Display {
    out: IDXGIOutput5,
    rect: RECT,
}
struct Session {
    outputs: Vec<Display>,
    device: ID3D11Device,
    ctx: ID3D11DeviceContext,
    dc: ID2D1DeviceContext,
    src: Surface,
    mask: ID2D1SolidColorBrush,
    chain: IDXGISwapChain1,
    window: Window,
    width: u32,
    height: u32,
    left: i32,
    top: i32,
    x: i32,
    y: i32,
}
fn check(ok: bool) -> Result<()> {
    if ok {
        Ok(())
    } else {
        Err(E_FAIL.into())
    }
}
unsafe fn bitmap(
    dc: &ID2D1DeviceContext,
    surface: &IDXGISurface,
    target: bool,
) -> Result<ID2D1Bitmap1> {
    let props = D2D1_BITMAP_PROPERTIES1 {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_IGNORE,
        },
        dpiX: 96.,
        dpiY: 96.,
        bitmapOptions: if target {
            D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW
        } else {
            D2D1_BITMAP_OPTIONS_NONE
        },
        ..Default::default()
    };
    dc.CreateBitmapFromDxgiSurface(surface, Some(&props))
}
unsafe fn pump() {
    let mut msg = MSG::default();
    while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
        let _ = TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
}
unsafe fn pixel(x: i32, y: i32) -> Result<u32> {
    let dc = GetDC(HWND::default());
    check(!dc.is_invalid())?;
    let value = GetPixel(dc, x, y).0;
    let _ = ReleaseDC(HWND::default(), dc);
    check(value != u32::MAX)?;
    Ok(value)
}
unsafe fn stats(adapter: &IDXGIAdapter3, stage: &str) -> Result<()> {
    let mut mem = [0; 2];
    for seg in [
        DXGI_MEMORY_SEGMENT_GROUP_LOCAL,
        DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL,
    ] {
        let mut info = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
        adapter.QueryVideoMemoryInfo(0, seg, &mut info)?;
        mem[seg.0 as usize] = info.CurrentUsage;
    }
    let proc = GetCurrentProcess();
    let mut handles = 0;
    GetProcessHandleCount(proc, &mut handles)?;
    println!(
        "stage={stage} local={} shared={} gdi={} user={} handles={handles}",
        mem[0],
        mem[1],
        GetGuiResources(proc, GR_GDIOBJECTS),
        GetGuiResources(proc, GR_USEROBJECTS)
    );
    Ok(())
}
type Gpu = (ID3D11Device, ID3D11DeviceContext);
unsafe fn create_gpu(adapter: &IDXGIAdapter3) -> Result<Gpu> {
    let mut device = None;
    let mut ctx = None;
    D3D11CreateDevice(
        adapter,
        D3D_DRIVER_TYPE_UNKNOWN,
        HMODULE::default(),
        D3D11_CREATE_DEVICE_BGRA_SUPPORT,
        None,
        D3D11_SDK_VERSION,
        Some(&mut device),
        None,
        Some(&mut ctx),
    )?;
    let device = device.unwrap();
    let ctx = ctx.unwrap();
    Ok((device, ctx))
}
impl Session {
    unsafe fn new(factory: &IDXGIFactory2, adapter: &IDXGIAdapter3, gpu: Gpu) -> Result<Self> {
        let mut outputs = vec![];
        for i in 0.. {
            let out = match adapter.EnumOutputs(i) {
                Ok(v) => v,
                Err(e) if e.code() == DXGI_ERROR_NOT_FOUND => break,
                Err(e) => return Err(e),
            };
            let desc = out.GetDesc()?;
            if desc.AttachedToDesktop.as_bool() {
                let details = out.cast::<IDXGIOutput6>()?.GetDesc1()?;
                check(details.ColorSpace == DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709)?;
                outputs.push(Display {
                    out: out.cast()?,
                    rect: desc.DesktopCoordinates,
                });
            }
        }
        let left = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let top = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let width = GetSystemMetrics(SM_CXVIRTUALSCREEN) as u32;
        let height = GetSystemMetrics(SM_CYVIRTUALSCREEN) as u32;
        check((16..=16384).contains(&width) && (16..=16384).contains(&height))?;
        let x = left + width as i32 - SIDE;
        let y = top + height as i32 - SIDE;
        // This experiment accepts a fully tiled, single-adapter SDR desktop.
        let mut area = 0u64;
        for (i, o) in outputs.iter().enumerate() {
            let r = o.rect;
            check(
                r.left >= left
                    && r.top >= top
                    && r.right <= x + SIDE
                    && r.bottom <= y + SIDE
                    && r.left < r.right
                    && r.top < r.bottom,
            )?;
            for prev in &outputs[..i] {
                let s = prev.rect;
                check(
                    r.left >= s.right
                        || s.left >= r.right
                        || r.top >= s.bottom
                        || s.top >= r.bottom,
                )?;
            }
            area += (r.right - r.left) as u64 * (r.bottom - r.top) as u64;
        }
        check(area == width as u64 * height as u64)?;
        let (device, ctx) = gpu;
        let dxgi: IDXGIDevice = device.cast()?;
        let dc =
            D2D1CreateDevice(&dxgi, None)?.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
        dc.SetDpi(96., 96.);
        dc.SetAntialiasMode(D2D1_ANTIALIAS_MODE_ALIASED);
        let window = Window(CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
            w!("STATIC"),
            w!("PrismShot presentation probe"),
            WS_POPUP,
            x,
            y,
            width as i32,
            height as i32,
            None,
            None,
            None,
            None,
        )?);
        // Both physical positioning and an explicit region constrain visibility.
        let clip = CreateRectRgn(0, 0, SIDE, SIDE);
        check(!clip.is_invalid())?;
        if SetWindowRgn(window.0, clip, false) == 0 {
            let _ = DeleteObject(clip);
            return Err(E_FAIL.into());
        }
        let desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: width,
            Height: height,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            Scaling: DXGI_SCALING_STRETCH,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
            AlphaMode: DXGI_ALPHA_MODE_IGNORE,
            ..Default::default()
        };
        let chain = factory.CreateSwapChainForHwnd(&device, window.0, &desc, None, None)?;
        let back: IDXGISurface = chain.GetBuffer(0)?;
        dc.SetTarget(&bitmap(&dc, &back, true)?);
        let mut tex = None;
        device.CreateTexture2D(
            &D3D11_TEXTURE2D_DESC {
                Width: width,
                Height: height,
                MipLevels: 1,
                ArraySize: 1,
                Format: desc.Format,
                SampleDesc: desc.SampleDesc,
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                ..Default::default()
            },
            None,
            Some(&mut tex),
        )?;
        let texture = tex.unwrap();
        let src = Surface {
            bitmap: bitmap(&dc, &texture.cast()?, false)?,
            texture,
        };
        let mask = dc.CreateSolidColorBrush(
            &D2D1_COLOR_F {
                r: 0.,
                g: 0.,
                b: 0.,
                a: 0.5,
            },
            None,
        )?;
        println!("desktop={width}x{height} outputs={}", outputs.len());
        Ok(Self {
            outputs,
            device,
            ctx,
            dc,
            src,
            mask,
            chain,
            window,
            width,
            height,
            left,
            top,
            x,
            y,
        })
    }
    unsafe fn capture(&self) -> Result<()> {
        let handles = self
            .outputs
            .iter()
            .map(|o| {
                o.out
                    .DuplicateOutput1(&self.device, 0, &[DXGI_FORMAT_B8G8R8A8_UNORM])
            })
            .collect::<Result<Vec<_>>>()?;
        for (o, dup) in self.outputs.iter().zip(&handles) {
            let r = o.rect;
            check(o.out.GetDesc()?.DesktopCoordinates == r)?;
            acquire_into(
                &self.ctx,
                &self.src.texture,
                (r.right - r.left) as u32,
                (r.bottom - r.top) as u32,
                dup,
                false,
                ((r.left - self.left) as u32, (r.top - self.top) as u32),
            )?;
        }
        Ok(())
    }
    unsafe fn round(&self, i: usize) -> Result<()> {
        pump();
        let hwnd = self.window.0;
        let before = GetForegroundWindow();
        let t = Instant::now();
        self.capture()?;
        let grab = t.elapsed().as_micros();
        let (w, h) = (self.width, self.height);
        // The marker passes through the same 50% mask as the surrounding image.
        let [r, g, b] = if i % 2 == 0 {
            [164u8, 114, 74]
        } else {
            [74, 114, 164]
        };
        let patch = [[b, g, r, 255]; (SIDE * SIDE) as usize];
        self.ctx.UpdateSubresource(
            &self.src.texture,
            0,
            Some(&D3D11_BOX {
                left: 0,
                top: 0,
                front: 0,
                right: SIDE as u32,
                bottom: SIDE as u32,
                back: 1,
            }),
            patch.as_ptr().cast(),
            (SIDE * 4) as u32,
            0,
        );
        paint(
            &self.dc,
            &self.src.bitmap,
            &self.mask,
            w,
            h,
            [w / 4, h / 4, 3 * w / 4, 3 * h / 4],
        )?;
        let draw = t.elapsed().as_micros();
        self.chain.Present(1, DXGI_PRESENT(0)).ok()?;
        let present = t.elapsed().as_micros();
        SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            self.x,
            self.y,
            w as i32,
            h as i32,
            SWP_SHOWWINDOW | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
        )?;
        let show = t.elapsed().as_micros();
        pump();
        let mut attempts = 0;
        let mut stale = 0;
        let mut matched = false;
        for _ in 0..6 {
            attempts += 1;
            DwmFlush()?;
            let v = pixel(self.x + 3, self.y + 3)?;
            let actual = [v as u8, (v >> 8) as u8, (v >> 16) as u8];
            let same = |rgb: [u8; 3]| actual.iter().zip(rgb).all(|(&a, b)| a.abs_diff(b / 2) <= 2);
            if same([r, g, b]) {
                matched = true;
                break;
            }
            if same([b, g, r]) {
                stale += 1;
            }
        }
        let seen = t.elapsed().as_micros();
        let focus = GetForegroundWindow() == hwnd;
        let _ = ShowWindow(hwnd, SW_HIDE);
        pump();
        DwmFlush()?;
        let hidden = pixel(self.x + 3, self.y + 3)?;
        let residual = [hidden as u8, (hidden >> 8) as u8, (hidden >> 16) as u8]
            .iter()
            .zip([r, g, b])
            .all(|(&v, c)| v.abs_diff(c / 2) <= 2);
        let changed = GetForegroundWindow() != before;
        println!("round={i} grab={grab} draw={draw} present={present} show={show} seen={seen} checks={attempts} stale={stale} matched={matched} focus={focus} changed={changed} residual={residual}");
        check(matched && !focus && !IsWindowVisible(hwnd).as_bool())
    }
}
pub(super) unsafe fn run() -> Result<()> {
    let arg = |n, default| {
        std::env::args()
            .nth(n)
            .map(|v| v.parse::<usize>().unwrap())
            .unwrap_or(default)
    };
    let rounds = arg(2, 3);
    let cycles = arg(3, 1);
    let pause = arg(4, 100);
    check((1..=120).contains(&rounds) && (1..=10).contains(&cycles) && pause <= 10000)?;
    SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)?;
    let factory: IDXGIFactory2 = CreateDXGIFactory1()?;
    let adapter: IDXGIAdapter3 = factory.EnumAdapters1(0)?.cast()?;
    stats(&adapter, "baseline")?;
    let retain = std::env::args().nth(5).as_deref() == Some("--retain-device");
    let mut cached: Option<Gpu> = None;
    for cycle in 0..cycles {
        let t = Instant::now();
        let gpu = match cached.take() {
            Some(gpu) => gpu,
            None => create_gpu(&adapter)?,
        };
        let session = Session::new(&factory, &adapter, gpu.clone())?;
        println!("cycle={cycle} init_us={}", t.elapsed().as_micros());
        for i in 0..rounds {
            if i > 0 {
                sleep(Duration::from_millis(pause as u64));
            }
            session.round(i)?;
            if i == 0 || i == rounds - 1 {
                stats(&adapter, "hidden")?;
            }
        }
        session.dc.SetTarget(None);
        drop(session);
        gpu.1.ClearState();
        gpu.1.Flush();
        gpu.0.cast::<IDXGIDevice3>()?.Trim();
        if retain {
            cached = Some(gpu);
        } else {
            drop(gpu);
        }
        pump();
        DwmFlush()?;
        sleep(Duration::from_millis(300));
        stats(&adapter, "released")?;
    }
    drop(cached);
    sleep(Duration::from_millis(1000));
    stats(&adapter, "idle")
}
