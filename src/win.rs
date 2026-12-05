//! Win32 helpers gpui does not expose.

use gpui::Window;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{
    HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos,
};

/// Pin the window above all others (or release it). WindowKind cannot do this on Windows.
pub fn set_topmost(window: &Window, on: bool) {
    // Fully qualified: `Window::window_handle` (gpui's own) shadows the trait method.
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::Win32(h) = handle.as_raw() else {
        return;
    };
    let hwnd = HWND(h.hwnd.get() as *mut _);
    let after = if on { HWND_TOPMOST } else { HWND_NOTOPMOST };
    // SAFETY: hwnd belongs to the live window we were handed; flags leave position/size alone.
    // A failure only means the window stays in its current z-band, so it is ignored.
    let _ = unsafe {
        SetWindowPos(
            hwnd,
            Some(after),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        )
    };
}
