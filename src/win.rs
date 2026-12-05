//! Win32 helpers gpui does not expose.

use std::sync::atomic::{AtomicIsize, Ordering};

use gpui::{Pixels, Point, Window};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, RECT,
};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, GetWindowRect, HWND_NOTOPMOST, HWND_TOPMOST, IsIconic, SW_RESTORE, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SetForegroundWindow, SetWindowPos, ShowWindow,
};
use windows::core::w;

/// The single-instance mutex handle, kept so the updater can release it before the installer runs.
static MUTEX: AtomicIsize = AtomicIsize::new(0);

fn hwnd(window: &Window) -> Option<HWND> {
    // Fully qualified: `Window::window_handle` (gpui's own) shadows the trait method.
    let handle = HasWindowHandle::window_handle(window).ok()?;
    match handle.as_raw() {
        RawWindowHandle::Win32(h) => Some(HWND(h.hwnd.get() as *mut _)),
        _ => None,
    }
}

/// Pin the window above all others (or release it). WindowKind cannot do this on Windows.
pub fn set_topmost(window: &Window, on: bool) {
    let Some(hwnd) = hwnd(window) else { return };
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

/// Move the window so its client origin is `want`. gpui places a frameless window slightly off
/// (it assumes symmetric invisible borders), which would make the window creep on every restart.
pub fn place_client_origin(window: &Window, want: Point<Pixels>) {
    let Some(hwnd) = hwnd(window) else { return };
    let got = window.bounds().origin;
    let scale = window.scale_factor();
    let dx = (f32::from(want.x - got.x) * scale).round() as i32;
    let dy = (f32::from(want.y - got.y) * scale).round() as i32;
    let mut rect = RECT::default();
    // SAFETY: hwnd is live and `rect` outlives the call. Failure leaves the window where it is.
    unsafe {
        if dx == 0 && dy == 0 || GetWindowRect(hwnd, &mut rect).is_err() {
            return;
        }
        let _ = SetWindowPos(
            hwnd,
            None,
            rect.left + dx,
            rect.top + dy,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

/// Claim the single-instance mutex (the installer's `AppMutex` uses the same name).
/// Returns false when another instance owns it, after bringing that instance's window forward.
/// Two instances would overwrite each other's `notes.json`.
pub fn claim_single_instance() -> bool {
    // SAFETY: plain Win32 calls with static arguments. The handle lives in `MUTEX` for the life
    // of the process; the OS releases it on exit.
    unsafe {
        let Ok(mutex) = CreateMutexW(None, false, w!("Local\\NotesApp-GitNimay")) else {
            return true;
        };
        if GetLastError() != ERROR_ALREADY_EXISTS {
            MUTEX.store(mutex.0 as isize, Ordering::Relaxed);
            return true;
        }
        let _ = CloseHandle(mutex);
        if let Ok(other) = FindWindowW(None, w!("Notes")) {
            if IsIconic(other).as_bool() {
                let _ = ShowWindow(other, SW_RESTORE);
            }
            let _ = SetForegroundWindow(other);
        }
        false
    }
}

/// Give up the single-instance mutex: the installer's `AppMutex` check aborts a silent upgrade
/// while it is held.
pub fn release_single_instance() {
    let handle = MUTEX.swap(0, Ordering::Relaxed);
    if handle != 0 {
        // SAFETY: `handle` came from CreateMutexW and was swapped out, so it is closed once.
        let _ = unsafe { CloseHandle(HANDLE(handle as *mut _)) };
    }
}
