//! One optional duplication session per recording. A timeout samples GDI;
//! a lost device disables duplication for the rest of this recording.
use parking_lot::Mutex;
use std::sync::Arc;
type Area = (i32, i32, u32, u32);

#[derive(Clone, Default)]
pub(crate) struct Continuous {
    #[cfg(windows)]
    state: Arc<Mutex<State>>,
}

impl Continuous {
    pub fn sample(&self, area: Area, mut spare: Vec<u8>, gif: bool) -> Result<Vec<u8>, String> {
        #[cfg(windows)]
        if self.state.lock().sample(area, &mut spare) {
            return Ok(spare);
        }
        let (x, y, w, h) = area;
        if gif {
            super::capture_gif_region(x, y, w, h, spare)
        } else {
            super::capture_region_rgba(x, y, w, h)
        }
    }
}

#[cfg(windows)]
use platform::State;
#[cfg(windows)]
mod platform {
    use super::Area;
    use windows::{
        core::Interface,
        Win32::{
            Foundation::HMODULE,
            Graphics::{
                Direct3D::D3D_DRIVER_TYPE_UNKNOWN,
                Direct3D11::*,
                Dxgi::{Common::*, *},
            },
        },
    };

    pub(super) enum State {
        Init,
        Disabled,
        Live(Session),
    }
    impl Default for State {
        fn default() -> Self {
            if std::env::var("YEAHSHOT_DXGI").as_deref() == Ok("1") {
                Self::Init
            } else {
                Self::Disabled
            }
        }
    }
    // A timeout is normal for a still desktop. All other acquisition
    // failures invalidate this session; the next recording starts fresh.
    fn retryable(hr: windows::core::HRESULT) -> bool {
        hr == DXGI_ERROR_WAIT_TIMEOUT
    }

    fn fits_output(
        area: Area,
        r: windows::Win32::Foundation::RECT,
        attached: bool,
        rotation: DXGI_MODE_ROTATION,
    ) -> bool {
        let (x, y, w, h) = area;
        attached
            && rotation == DXGI_MODE_ROTATION_IDENTITY
            && x >= r.left
            && y >= r.top
            && w > 0
            && h > 0
            && i64::from(x) + i64::from(w) <= i64::from(r.right)
            && i64::from(y) + i64::from(h) <= i64::from(r.bottom)
    }
    impl State {
        pub(super) fn sample(&mut self, area: Area, dst: &mut Vec<u8>) -> bool {
            if matches!(self, Self::Init) {
                *self = Session::open(area)
                    .map(Self::Live)
                    .unwrap_or(Self::Disabled);
            }
            if let Self::Live(session) = self {
                if area == session.area {
                    match session.copy(dst) {
                        Ok(()) => return true,
                        Err(e) if retryable(e.code()) => return false,
                        _ => {}
                    }
                }
                *self = Self::Disabled;
            }
            false
        }
    }

    pub(super) struct Session {
        area: Area,
        region: D3D11_BOX,
        dup: IDXGIOutputDuplication,
        ctx: ID3D11DeviceContext,
        staging: ID3D11Texture2D,
    }
    impl Session {
        fn open(area: Area) -> Option<Self> {
            let (x, y, w, h) = area;
            if w == 0 || h == 0 || u64::from(w) * u64::from(h) > 64 * 1024 * 1024 {
                return None;
            }
            let right = x.checked_add(w as i32)?;
            let bottom = y.checked_add(h as i32)?;
            unsafe {
                let factory: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
                for ai in 0..32 {
                    let Ok(adapter) = factory.EnumAdapters1(ai) else {
                        break;
                    };
                    for oi in 0..32 {
                        let Ok(output) = adapter.EnumOutputs(oi) else {
                            break;
                        };
                        let Ok(desc) = output.GetDesc() else { continue };
                        let r = desc.DesktopCoordinates;
                        if !fits_output(area, r, desc.AttachedToDesktop.as_bool(), desc.Rotation) {
                            continue;
                        }
                        let (mut device, mut context) = (None, None);
                        D3D11CreateDevice(
                            &adapter.cast::<IDXGIAdapter>().ok()?,
                            D3D_DRIVER_TYPE_UNKNOWN,
                            HMODULE::default(),
                            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                            None,
                            D3D11_SDK_VERSION,
                            Some(&mut device),
                            None,
                            Some(&mut context),
                        )
                        .ok()?;
                        let device = device?;
                        let dup = output
                            .cast::<IDXGIOutput1>()
                            .ok()?
                            .DuplicateOutput(&device)
                            .ok()?;
                        // HDR desktops can return scRGB float surfaces. Never copy a
                        // format-incompatible texture into the 8-bit staging buffer.
                        if dup.GetDesc().ModeDesc.Format != DXGI_FORMAT_B8G8R8A8_UNORM {
                            return None;
                        }
                        let mut texture = None;
                        device
                            .CreateTexture2D(
                                &D3D11_TEXTURE2D_DESC {
                                    Width: w,
                                    Height: h,
                                    MipLevels: 1,
                                    ArraySize: 1,
                                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                                    SampleDesc: DXGI_SAMPLE_DESC {
                                        Count: 1,
                                        Quality: 0,
                                    },
                                    Usage: D3D11_USAGE_STAGING,
                                    CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                                    ..Default::default()
                                },
                                None,
                                Some(&mut texture),
                            )
                            .ok()?;
                        let region = D3D11_BOX {
                            left: (x - r.left) as u32,
                            top: (y - r.top) as u32,
                            right: (right - r.left) as u32,
                            bottom: (bottom - r.top) as u32,
                            front: 0,
                            back: 1,
                        };
                        return Some(Self {
                            area,
                            region,
                            dup,
                            ctx: context?,
                            staging: texture?,
                        });
                    }
                }
            }
            None
        }
        fn copy(&self, dst: &mut Vec<u8>) -> windows::core::Result<()> {
            let (_, _, w, h) = self.area;
            let row = w as usize * 4;
            dst.resize(row * h as usize, 0);
            unsafe {
                let mut resource = None;
                self.dup
                    .AcquireNextFrame(2, &mut Default::default(), &mut resource)?;
                let result = (|| -> windows::core::Result<()> {
                    let src = resource
                        .ok_or_else(|| {
                            windows::core::Error::new(
                                windows::Win32::Foundation::E_FAIL,
                                "缺少桌面帧",
                            )
                        })?
                        .cast::<ID3D11Texture2D>()?;
                    let mut desc = Default::default();
                    src.GetDesc(&mut desc);
                    if desc.Width < self.region.right
                        || desc.Height < self.region.bottom
                        || desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM
                    {
                        return Err(windows::core::Error::new(
                            windows::Win32::Foundation::E_FAIL,
                            format!(
                                "不支持的桌面帧 {}×{} 格式 {}",
                                desc.Width, desc.Height, desc.Format.0
                            ),
                        ));
                    }
                    self.ctx.CopySubresourceRegion(
                        &self.staging,
                        0,
                        0,
                        0,
                        0,
                        &src,
                        0,
                        Some(&self.region),
                    );
                    Ok(())
                })();
                self.dup.ReleaseFrame()?;
                result?;
                let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                self.ctx
                    .Map(&self.staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
                let pitch = mapped.RowPitch as usize;
                let valid = !mapped.pData.is_null() && pitch >= row;
                if valid {
                    // Staging surface is exactly w x h. Driver padding is not pixel data.
                    for (y, line) in dst.chunks_exact_mut(row).enumerate() {
                        std::ptr::copy_nonoverlapping(
                            mapped.pData.cast::<u8>().add(y * pitch),
                            line.as_mut_ptr(),
                            row,
                        );
                    }
                }
                self.ctx.Unmap(&self.staging, 0);
                if !valid {
                    return Err(windows::core::Error::new(
                        windows::Win32::Foundation::E_FAIL,
                        "无法读取桌面帧",
                    ));
                }
            }
            super::super::pixels::convert::<true>(dst);
            Ok(())
        }
    }

    #[test]
    fn rotation_and_device_loss_fall_back_without_repeated_duplication() {
        use windows::Win32::Foundation::RECT;
        let display = RECT {
            left: -1920,
            top: -220,
            right: 0,
            bottom: 860,
        };
        for (area, attached, rotation, expected) in [
            (
                (-1920, -220, 1920, 1080),
                true,
                DXGI_MODE_ROTATION_IDENTITY,
                true,
            ),
            (
                (-1900, 0, 200, 240),
                true,
                DXGI_MODE_ROTATION_ROTATE90,
                false,
            ),
            (
                (-100, 0, 200, 240),
                true,
                DXGI_MODE_ROTATION_IDENTITY,
                false,
            ),
            (
                (-1200, 0, 1000, 400),
                false,
                DXGI_MODE_ROTATION_IDENTITY,
                false,
            ),
            (
                (-1200, 0, u32::MAX, 400),
                true,
                DXGI_MODE_ROTATION_IDENTITY,
                false,
            ),
        ] {
            assert_eq!(fits_output(area, display, attached, rotation), expected);
        }
        assert!(retryable(DXGI_ERROR_WAIT_TIMEOUT));
        for code in [
            DXGI_ERROR_ACCESS_LOST,
            DXGI_ERROR_DEVICE_REMOVED,
            DXGI_ERROR_NOT_CURRENTLY_AVAILABLE,
            DXGI_ERROR_DEVICE_RESET,
        ] {
            assert!(!retryable(code));
        }
    }

    #[test]
    fn rejects_invalid_areas() {
        assert!(Session::open((0, 0, 0, 10)).is_none());
        assert!(Session::open((i32::MAX, 0, 10, 10)).is_none());
    }
    #[test]
    #[ignore = "requires interactive desktop"]
    fn live_capture_matrix() {
        let monitors = crate::capture::list_monitors().unwrap();
        assert!(!monitors.is_empty());
        let mut cases = Vec::new();
        for m in &monitors {
            println!(
                "display {}x{} origin=({}, {}) scale={}",
                m.width, m.height, m.x, m.y, m.scale_factor
            );
            cases.push(((m.x + 8, m.y + 8, 97, 39), false));
            for b in &monitors {
                let top = m.y.max(b.y);
                let bottom = (m.y + m.height as i32).min(b.y + b.height as i32);
                if m.x + m.width as i32 == b.x && bottom - top >= 39 {
                    cases.push(((b.x - 48, top, 97, 39), true));
                }
                let left = m.x.max(b.x);
                let right = (m.x + m.width as i32).min(b.x + b.width as i32);
                if m.y + m.height as i32 == b.y && right - left >= 97 {
                    cases.push(((left, b.y - 20, 97, 39), true));
                }
            }
        }
        for (area, cross) in cases {
            let source = super::Continuous {
                state: std::sync::Arc::new(parking_lot::Mutex::new(State::Init)),
            };
            let mut buf = vec![];
            for i in 0..20 {
                buf = source.sample(area, buf, i % 2 == 0).unwrap();
                assert_eq!(buf.len(), 97 * 39 * 4);
                assert!(buf.chunks_exact(4).all(|p| p[3] == 255));
            }
            let live = matches!(*source.state.lock(), State::Live(_));
            println!("region {:?}, cross={cross}, DXGI session={live}", area);
            if cross {
                assert!(!live);
            }
        }
    }
    #[test]
    #[ignore = "requires interactive desktop"]
    fn live_duplication() {
        let area = (0, 0, 97, 39);
        let Some(session) = Session::open(area) else {
            eprintln!("No BGRA8 duplication surface, checking GIF and panorama fallback");
            let source = super::Continuous {
                state: std::sync::Arc::new(parking_lot::Mutex::new(State::Init)),
            };
            for gif in [false, true] {
                let pixels = source.sample(area, vec![], gif).expect("desktop fallback");
                assert_eq!(pixels.len(), 97 * 39 * 4);
                assert!(pixels.chunks_exact(4).all(|v| v[3] == 255));
            }
            return;
        };
        let mut buf = vec![];
        for _ in 0..50 {
            match session.copy(&mut buf) {
                Ok(()) => {
                    assert_eq!(buf.len(), 97 * 39 * 4);
                    assert!(buf.chunks_exact(4).all(|v| v[3] == 255));
                    return;
                }
                Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => continue,
                Err(e) => panic!("{e}"),
            }
        }
        panic!("desktop timed out");
    }
}
