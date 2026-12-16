//! Isolated Windows desktop duplication + masked native overlay experiment.
//! Offscreen by default. The explicit --present probe shows clipped test markers.
mod present;
use std::time::Instant;
use windows::{
    core::{Interface, Result},
    Win32::{
        Foundation::HMODULE,
        Graphics::{
            Direct2D::{Common::*, *},
            Direct3D::D3D_DRIVER_TYPE_UNKNOWN,
            Direct3D11::*,
            Dxgi::{Common::*, *},
        },
        UI::HiDpi::*,
    },
};

unsafe fn paint(
    dc: &ID2D1DeviceContext,
    bitmap: &ID2D1Bitmap1,
    mask: &ID2D1SolidColorBrush,
    w: u32,
    h: u32,
    rect: [u32; 4],
) -> Result<()> {
    let [l, t, r, b] = rect;

    dc.BeginDraw();
    dc.DrawBitmap(
        bitmap,
        None,
        1.,
        D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
        None,
        None,
    );
    for [x, y, x2, y2] in [[0, 0, w, t], [0, b, w, h], [0, t, l, b], [r, t, w, b]] {
        if x2 > x && y2 > y {
            dc.FillRectangle(
                &D2D_RECT_F {
                    left: x as f32,
                    top: y as f32,
                    right: x2 as f32,
                    bottom: y2 as f32,
                },
                mask,
            );
        }
    }
    dc.EndDraw(None, None)
}

struct Surface {
    texture: ID3D11Texture2D,
    bitmap: ID2D1Bitmap1,
}
struct Renderer {
    ctx: ID3D11DeviceContext,
    dc: ID2D1DeviceContext,
    src: Surface,
    dst: Surface,
    staging: ID3D11Texture2D,
    mask: ID2D1SolidColorBrush,
    width: u32,
    height: u32,
}
impl Renderer {
    unsafe fn new(
        device: &ID3D11Device,
        ctx: ID3D11DeviceContext,
        width: u32,
        height: u32,
    ) -> Result<Self> {
        let dxgi: IDXGIDevice = device.cast()?;
        let dc =
            D2D1CreateDevice(&dxgi, None)?.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
        dc.SetDpi(96., 96.);
        dc.SetAntialiasMode(D2D1_ANTIALIAS_MODE_ALIASED);
        let format = DXGI_FORMAT_B8G8R8A8_UNORM;
        let texture = |bind: u32, usage, access| -> Result<ID3D11Texture2D> {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: width,
                Height: height,
                MipLevels: 1,
                ArraySize: 1,
                Format: format,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: usage,
                BindFlags: bind,
                CPUAccessFlags: access,
                MiscFlags: 0,
            };
            let mut tex = None;
            device.CreateTexture2D(&desc, None, Some(&mut tex))?;
            Ok(tex.unwrap())
        };
        let surface = |target: bool| -> Result<Surface> {
            let tex = texture(
                if target {
                    D3D11_BIND_RENDER_TARGET
                } else {
                    D3D11_BIND_SHADER_RESOURCE
                }
                .0 as u32,
                D3D11_USAGE_DEFAULT,
                0,
            )?;
            let shared: IDXGISurface = tex.cast()?;
            let props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format,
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
            let bitmap = dc.CreateBitmapFromDxgiSurface(&shared, Some(&props))?;
            Ok(Surface {
                texture: tex,
                bitmap,
            })
        };
        let src = surface(false)?;
        let dst = surface(true)?;
        let staging = texture(0, D3D11_USAGE_STAGING, D3D11_CPU_ACCESS_READ.0 as u32)?;
        dc.SetTarget(&dst.bitmap);
        let mask = dc.CreateSolidColorBrush(
            &D2D1_COLOR_F {
                r: 0.,
                g: 0.,
                b: 0.,
                a: 0.5,
            },
            None,
        )?;
        Ok(Self {
            ctx,
            dc,
            src,
            dst,
            staging,
            mask,
            width,
            height,
        })
    }
    unsafe fn draw(&self, rect: [u32; 4]) -> Result<()> {
        paint(
            &self.dc,
            &self.src.bitmap,
            &self.mask,
            self.width,
            self.height,
            rect,
        )
    }
    // Map is the synchronization point. The returned timing includes GPU work
    // and a full staging copy. Never count EndDraw alone as display latency.
    unsafe fn read<T>(
        &self,
        tex: &ID3D11Texture2D,
        inspect: impl FnOnce(&[u8], usize) -> T,
    ) -> Result<T> {
        self.ctx.CopyResource(&self.staging, tex);
        let mut map = D3D11_MAPPED_SUBRESOURCE::default();
        self.ctx
            .Map(&self.staging, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
        let pitch = map.RowPitch as usize;
        let bytes = std::slice::from_raw_parts(
            map.pData.cast::<u8>(),
            pitch * (self.height as usize - 1) + self.width as usize * 4,
        );
        let result = inspect(bytes, pitch);
        self.ctx.Unmap(&self.staging, 0);
        Ok(result)
    }
    unsafe fn verify(&self, rect: [u32; 4]) -> Result<()> {
        let [l, t, r, b] = rect;
        let (original, stride) = self.read(&self.src.texture, |bytes, p| (bytes.to_owned(), p))?;
        let (mut inside, mut outside) = (0usize, 0usize);
        self.read(&self.dst.texture, |pixels, pitch| {
            for y in 0..self.height {
                for x in 0..self.width {
                    let i = y as usize * stride + x as usize * 4;
                    let j = y as usize * pitch + x as usize * 4;
                    if (l..r).contains(&x) && (t..b).contains(&y) {
                        inside += usize::from(original[i..i + 3] != pixels[j..j + 3]);
                    } else {
                        outside += usize::from(
                            (0..3).any(|k| (original[i + k] / 2).abs_diff(pixels[j + k]) > 1),
                        );
                    }
                }
            }
        })?;
        println!("check rect={rect:?} selection_mismatch={inside} mask_error_gt1={outside}");
        assert_eq!((inside, outside), (0, 0));
        Ok(())
    }
}
unsafe fn trial(adapter: &IDXGIAdapter1, output: &IDXGIOutput1, n: usize) -> Result<()> {
    let start = Instant::now();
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
    let created = start.elapsed().as_micros();
    if let Ok(d) = output.cast::<IDXGIOutput6>()?.GetDesc1() {
        println!("color_space={} bits={}", d.ColorSpace.0, d.BitsPerColor);
    }
    let dup = output.cast::<IDXGIOutput5>()?.DuplicateOutput1(
        &device,
        0,
        &[DXGI_FORMAT_B8G8R8A8_UNORM],
    )?;
    let duplicate = start.elapsed().as_micros();
    let desc = dup.GetDesc();
    println!(
        "format={} rotation={}",
        desc.ModeDesc.Format.0, desc.Rotation.0
    );
    let (w, h) = (desc.ModeDesc.Width, desc.ModeDesc.Height);
    if desc.Rotation != DXGI_MODE_ROTATION_IDENTITY {
        return Err(windows::Win32::Foundation::E_NOTIMPL.into());
    }
    let renderer = Renderer::new(&device, ctx.unwrap(), w, h)?;
    let ready = start.elapsed().as_micros();
    acquire(&renderer, &dup, true)?;
    let acquired = start.elapsed().as_micros();
    drop(dup);
    let rect = [w / 4, h / 4, 3 * w / 4, 3 * h / 4];
    renderer.draw(rect)?;
    let submitted = start.elapsed().as_micros();
    renderer.read(&renderer.dst.texture, |_, _| ())?;
    println!("cold_us device={created} duplicate={duplicate} ready={ready} acquired={acquired} submitted={submitted} synced={} size={w}x{h}",start.elapsed().as_micros());
    renderer.verify(rect)?;
    for rect in [
        [0, 0, w, h],
        [0, 0, 1, 1],
        [w - 1, h - 1, w, h],
        [0, 0, 0, 0],
    ] {
        renderer.draw(rect)?;
        renderer.verify(rect)?;
    }
    for i in 0..n {
        let x = (i as u32 * 71) % (w / 2);
        let t = Instant::now();
        renderer.draw([x, h / 4, x + w / 2, h - 1])?;
        let submit = t.elapsed().as_micros();
        renderer.read(&renderer.dst.texture, |_, _| ())?;
        println!(
            "redraw={i} submitted_us={submit} synced_us={}",
            t.elapsed().as_micros()
        );
    }
    Ok(())
}
unsafe fn acquire(renderer: &Renderer, dup: &IDXGIOutputDuplication, log: bool) -> Result<()> {
    acquire_into(
        &renderer.ctx,
        &renderer.src.texture,
        renderer.width,
        renderer.height,
        dup,
        log,
        (0, 0),
    )
}
unsafe fn acquire_into(
    ctx: &ID3D11DeviceContext,
    dst: &ID3D11Texture2D,
    w: u32,
    h: u32,
    dup: &IDXGIOutputDuplication,
    log: bool,
    origin: (u32, u32),
) -> Result<()> {
    if dup.GetDesc().Rotation != DXGI_MODE_ROTATION_IDENTITY {
        return Err(windows::Win32::Foundation::E_NOTIMPL.into());
    }
    let mut frame = None;
    let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
    dup.AcquireNextFrame(500, &mut info, &mut frame)?;

    let copy = frame.unwrap().cast::<ID3D11Texture2D>();
    if let Ok(tex) = &copy {
        let mut td = D3D11_TEXTURE2D_DESC::default();
        tex.GetDesc(&mut td);
        if log {
            println!(
                "actual_format={} size={}x{}",
                td.Format.0, td.Width, td.Height
            );
        }
        if (td.Width, td.Height, td.Format) != (w, h, DXGI_FORMAT_B8G8R8A8_UNORM) {
            dup.ReleaseFrame()?;
            return Err(windows::Win32::Foundation::E_NOTIMPL.into());
        }
        ctx.CopySubresourceRegion(dst, 0, origin.0, origin.1, 0, tex, 0, None);
    }
    dup.ReleaseFrame()?;
    copy?;

    Ok(())
}

// Separate surfaces per monitor. Share a D3D device on the adapter and
// recreate duplication handles only on request to avoid an idle capture loop.
unsafe fn group(adapter: &IDXGIAdapter1, outputs: &[IDXGIOutput5], n: usize) -> Result<()> {
    let start = Instant::now();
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
    let created = start.elapsed().as_micros();
    let mut surfaces = Vec::new();
    let mut bounds = Vec::new();
    for out in outputs {
        let r = out.GetDesc()?.DesktopCoordinates;
        bounds.push(r);
        surfaces.push(Renderer::new(
            &device,
            ctx.clone(),
            (r.right - r.left) as u32,
            (r.bottom - r.top) as u32,
        )?);
    }
    let left = bounds.iter().map(|r| r.left).min().unwrap();
    let top = bounds.iter().map(|r| r.top).min().unwrap();
    let right = bounds.iter().map(|r| r.right).max().unwrap();
    let bottom = bounds.iter().map(|r| r.bottom).max().unwrap();
    let rects = bounds
        .iter()
        .map(|r| {
            let x = |v: i32| (v.clamp(r.left, r.right) - r.left) as u32;
            let y = |v: i32| (v.clamp(r.top, r.bottom) - r.top) as u32;
            [
                x(left + (right - left) / 4),
                y(top + (bottom - top) / 4),
                x(right - (right - left) / 4),
                y(bottom - (bottom - top) / 4),
            ]
        })
        .collect::<Vec<_>>();
    println!(
        "adapter_device_us={created} ready_us={} outputs={}",
        start.elapsed().as_micros(),
        outputs.len()
    );
    let interval = std::env::args()
        .nth(2)
        .map(|v| v.parse::<u64>().unwrap())
        .unwrap_or_default();
    let report = || -> Result<()> {
        let a = adapter.cast::<IDXGIAdapter3>()?;
        for segment in [
            DXGI_MEMORY_SEGMENT_GROUP_LOCAL,
            DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL,
        ] {
            let mut info = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
            a.QueryVideoMemoryInfo(0, segment, &mut info)?;
            println!("segment={} usage_bytes={}", segment.0, info.CurrentUsage);
        }
        Ok(())
    };
    println!("interval_ms={interval}");
    report()?;
    for i in 0..=n {
        if i > 0 {
            std::thread::sleep(std::time::Duration::from_millis(interval));
        }
        let t = Instant::now();
        let handles = outputs
            .iter()
            .map(|o| o.DuplicateOutput1(&device, 0, &[DXGI_FORMAT_B8G8R8A8_UNORM]))
            .collect::<Result<Vec<_>>>()?;
        let opened = t.elapsed().as_micros();
        for (renderer, dup) in surfaces.iter().zip(&handles) {
            acquire(renderer, dup, false)?;
        }
        drop(handles);
        let grabbed = t.elapsed().as_micros();
        for (renderer, rect) in surfaces.iter().zip(&rects) {
            renderer.draw(*rect)?;
        }
        let submitted = t.elapsed().as_micros();
        for renderer in &surfaces {
            renderer.read(&renderer.dst.texture, |_, _| ())?;
        }
        println!("group={i} opened_us={opened} grabbed_us={grabbed} submitted_us={submitted} synced_us={}",t.elapsed().as_micros());
        if i == 0 || i == n {
            report()?;
            for (renderer, rect) in surfaces.iter().zip(&rects) {
                renderer.verify(*rect)?;
            }
        }
    }
    Ok(())
}

fn main() -> Result<()> {
    if std::env::args().nth(1).as_deref() == Some("--present") {
        return unsafe { present::run() };
    }
    let n = std::env::args()
        .nth(1)
        .map(|s| s.parse::<usize>().unwrap())
        .unwrap_or(30);
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)?;
        let factory: IDXGIFactory1 = CreateDXGIFactory1()?;
        let (mut total, mut passed) = (0, 0);
        for a in 0.. {
            let adapter = match factory.EnumAdapters1(a) {
                Ok(v) => v,
                Err(e) if e.code() == DXGI_ERROR_NOT_FOUND => break,
                Err(e) => return Err(e),
            };
            let mut outputs = vec![];
            for o in 0.. {
                let out = match adapter.EnumOutputs(o) {
                    Ok(v) => v,
                    Err(e) if e.code() == DXGI_ERROR_NOT_FOUND => break,
                    Err(e) => return Err(e),
                };
                let desc = out.GetDesc()?;
                if !desc.AttachedToDesktop.as_bool() {
                    continue;
                }
                let r = desc.DesktopCoordinates;
                println!(
                    "output={a}/{o} origin={},{} size={}x{}",
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top
                );
                outputs.push(out.cast::<IDXGIOutput5>()?);
                total += 1;
                match trial(&adapter, &out.cast()?, n) {
                    Ok(()) => passed += 1,
                    Err(e) => println!("unavailable={:?}", e.code()),
                }
            }
            if !outputs.is_empty() {
                group(&adapter, &outputs, n)?;
            }
        }
        println!("passed={passed} total={total}");
        if passed != total || total == 0 {
            std::process::exit(1);
        }
    }
    Ok(())
}
