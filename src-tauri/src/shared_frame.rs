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

#[cfg(windows)]
fn post_webview2_shared_buffer(
    view: tauri::webview::PlatformWebview,
    frame: &CapturedFrame,
) -> windows_core::Result<bool> {
    use webview2_com::Microsoft::Web::WebView2::Win32::*;
    use windows_core::{Interface, HSTRING, PWSTR};
    // SAFETY: Tauri dispatches this closure on the owning WebView thread.
    // No COM object or borrowed mapping leaves the closure.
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
        let buffer = env.CreateSharedBuffer(size as u64)?;
        let mut dst = std::ptr::null_mut();
        buffer.Buffer(&mut dst)?;
        if dst.is_null() {
            return Ok(false);
        }
        // The fresh mapping has exactly size bytes and has not yet been
        // published to script. The source is a separate immutable Vec.
        std::ptr::copy_nonoverlapping(frame.rgba.as_ptr(), dst, size);
        let tag = HSTRING::from(format!(r#"{{"yeahshotFrame":"{}"}}"#, frame.id));
        web.PostSharedBufferToScript(&buffer, COREWEBVIEW2_SHARED_BUFFER_ACCESS_READ_ONLY, &tag)?;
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
        let (tx, rx) = tokio::sync::oneshot::channel();
        if window
            .with_webview(move |view| {
                let _ = tx.send(post_webview2_shared_buffer(view, &frame).unwrap_or(false));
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
