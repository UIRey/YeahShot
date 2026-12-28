//! Platform-abstracted `FrameTransport` for delivering frozen `CapturedFrame` buffers
//! to the top-level overlay renderer without coupling upper capture orchestration to
//! platform-specific WebView internals.
//!
//! - Windows: `WebView2SharedBufferTransport` (`ICoreWebView2Environment12::CreateSharedBuffer`)
//! - Non-Windows / Fallback: `ProtocolFallbackTransport` (defers cleanly to `capture://localhost/frame/{id}`)

use crate::capture::CapturedFrame;
use std::sync::Arc;
use tauri::WebviewWindow;

pub trait FrameTransport {
    fn transport_name() -> &'static str;
    fn send_frame(
        window: WebviewWindow,
        frame: Arc<CapturedFrame>,
    ) -> impl std::future::Future<Output = bool> + Send;
}

#[cfg(windows)]
struct WebView2SharedBufferTransport;

// Kept on the WebView STA. Busy slots can be discarded, never overwritten.
// Chromium keeps its own reference until releaseBuffer or renderer shutdown.
#[cfg(windows)]
struct Slot {
    mapping: webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2SharedBuffer,
    size: usize,
    token: u64,
    released: bool,
}
#[cfg(windows)]
thread_local! {
    static SLOT: std::cell::RefCell<Option<Slot>> = const { std::cell::RefCell::new(None) };
}
#[cfg(windows)]
pub(crate) fn clear_slot() {
    SLOT.with(|s| {
        s.take();
    });
}

#[tauri::command]
pub async fn release_capture_mapping(window: WebviewWindow, token: String) {
    #[cfg(windows)]
    if window.label() == "overlay" {
        let Ok(id) = token.parse::<u64>() else { return };
        let _ = window.with_webview(move |_| {
            SLOT.with(|s| {
                if let Some(slot) = s.borrow_mut().as_mut().filter(|v| v.token == id) {
                    slot.released = true;
                }
            });
        });
    }
}

#[cfg(windows)]
fn post_webview2_shared_buffer(
    view: tauri::webview::PlatformWebview,
    frame: &CapturedFrame,
    pool: bool,
    window: &WebviewWindow,
) -> windows_core::Result<bool> {
    use tauri::Manager;
    use webview2_com::Microsoft::Web::WebView2::Win32::*;
    use windows_core::{Interface, HSTRING, PWSTR};
    // SAFETY: Tauri dispatches this closure on the owning WebView thread.
    // No COM object or borrowed mapping leaves the owning thread.
    unsafe {
        let web = view.controller().CoreWebView2()?;
        let mut uri = PWSTR::null();
        web.Source(&mut uri)?;
        let source = webview2_com::take_pwstr(uri);
        if source != "http://tauri.localhost/overlay.html"
            && source != "https://tauri.localhost/overlay.html"
        {
            return Ok(false);
        }
        let web = web.cast::<ICoreWebView2_17>()?;
        let env = view.environment().cast::<ICoreWebView2Environment12>()?;
        let size = frame.rgba.len();
        if size == 0 || size > 256 * 1024 * 1024 {
            return Ok(false);
        }
        let old = SLOT.with(|s| s.take());
        let buffer = match old.filter(|slot| pool && slot.released && slot.size == size) {
            Some(slot) => slot.mapping,
            None => env.CreateSharedBuffer(size as u64)?,
        };
        let mut dst = std::ptr::null_mut();
        buffer.Buffer(&mut dst)?;
        if dst.is_null() {
            return Ok(false);
        }
        // Only reuse an exact-size mapping after script detached the previous view.
        std::ptr::copy_nonoverlapping(frame.rgba.as_ptr(), dst, size);
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let token = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let tag = if pool {
            HSTRING::from(format!(
                r#"{{"yeahshotFrame":"{}","lease":"{}"}}"#,
                frame.id, token
            ))
        } else {
            HSTRING::from(format!(r#"{{"yeahshotFrame":"{}"}}"#, frame.id))
        };
        web.PostSharedBufferToScript(&buffer, COREWEBVIEW2_SHARED_BUFFER_ACCESS_READ_ONLY, &tag)?;
        if pool {
            SLOT.with(|s| {
                s.replace(Some(Slot {
                    mapping: buffer,
                    size,
                    token,
                    released: false,
                }))
            });
            let app = window.app_handle().clone();
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_secs(8)).await;
                let _ = app.run_on_main_thread(move || {
                    SLOT.with(|s| {
                        if s.borrow().as_ref().is_some_and(|v| v.token == token) {
                            s.take();
                        }
                    })
                });
            });
        }
        Ok(true)
    }
}

#[cfg(windows)]
impl FrameTransport for WebView2SharedBufferTransport {
    fn transport_name() -> &'static str {
        "windows-webview2-shared-buffer"
    }

    async fn send_frame(window: WebviewWindow, frame: Arc<CapturedFrame>) -> bool {
        if window.label() != "overlay" {
            return false;
        }
        use tauri::Manager;
        let owner = window.clone();
        let pool = std::env::var("YEAHSHOT_FRAME_POOL").as_deref() == Ok("1")
            && (4 * 1024 * 1024..=96 * 1024 * 1024).contains(&frame.rgba.len())
            && !window
                .state::<crate::commands::AppState>()
                .settings
                .read()
                .incognito_mode;
        let (tx, rx) = tokio::sync::oneshot::channel();
        if window
            .with_webview(move |view| {
                let _ = tx
                    .send(post_webview2_shared_buffer(view, &frame, pool, &owner).unwrap_or(false));
            })
            .is_err()
        {
            return false;
        }
        rx.await.unwrap_or(false)
    }
}

#[cfg(not(windows))]
struct ProtocolFallbackTransport;

#[cfg(not(windows))]
impl FrameTransport for ProtocolFallbackTransport {
    fn transport_name() -> &'static str {
        "capture-protocol-fallback"
    }

    async fn send_frame(_window: WebviewWindow, _frame: Arc<CapturedFrame>) -> bool {
        false
    }
}

#[cfg(windows)]
type ActivePlatformTransport = WebView2SharedBufferTransport;
#[cfg(not(windows))]
type ActivePlatformTransport = ProtocolFallbackTransport;

pub fn active_transport_name() -> &'static str {
    ActivePlatformTransport::transport_name()
}

pub async fn send(window: WebviewWindow, frame: Arc<CapturedFrame>) -> bool {
    ActivePlatformTransport::send_frame(window, frame).await
}

#[tauri::command]
pub async fn post_capture_frame(window: WebviewWindow, session_id: u64) -> bool {
    if std::env::var_os("YEAHSHOT_DISABLE_SHARED_FRAME").is_some() {
        return false;
    }
    use tauri::Manager;
    let current = window
        .state::<crate::commands::AppState>()
        .active_frame
        .read()
        .clone();
    if let Some(frame) = current.filter(|frame| frame.id == session_id) {
        let ok = send(window, frame).await;
        if ok {
            crate::capture::perf::mark_frame_transferred(session_id);
        }
        return ok;
    }
    false
}
