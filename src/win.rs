//! Win32 helpers gpui does not expose.

use std::sync::atomic::{AtomicIsize, Ordering};

use gpui::{Pixels, Point, Window};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, POINT, RECT,
};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, GW_HWNDNEXT, GWL_STYLE, GetCursorPos, GetTopWindow, GetWindow, GetWindowLongPtrW,
    GetWindowRect, HWND_NOTOPMOST, HWND_TOP, HWND_TOPMOST, IsIconic, SW_RESTORE, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SetForegroundWindow, SetWindowLongPtrW,
    SetWindowPos, ShowWindow, WS_MAXIMIZEBOX,
};
use windows::core::w;

/// The single-instance mutex handle, kept so the updater can release it before the installer runs.
static MUTEX: AtomicIsize = AtomicIsize::new(0);

/// The window's native handle as a plain integer, so it can be stored and sent around.
pub fn hwnd(window: &Window) -> Option<isize> {
    // Fully qualified: `Window::window_handle` (gpui's own) shadows the trait method.
    let handle = HasWindowHandle::window_handle(window).ok()?;
    match handle.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get()),
        _ => None,
    }
}

fn handle(hwnd: isize) -> HWND {
    HWND(hwnd as *mut _)
}

/// Pin the window above all others (or release it). WindowKind cannot do this on Windows.
pub fn set_topmost(window: &Window, on: bool) {
    if let Some(hwnd) = hwnd(window) {
        set_topmost_hwnd(hwnd, on);
    }
}

pub fn set_topmost_hwnd(hwnd: isize, on: bool) {
    let after = if on { HWND_TOPMOST } else { HWND_NOTOPMOST };
    // SAFETY: hwnd belongs to a live window; flags leave position/size alone.
    // A failure only means the window stays in its current z-band, so it is ignored.
    let _ = unsafe {
        SetWindowPos(
            handle(hwnd),
            Some(after),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        )
    };
}

/// Drop the maximize box so caption double-clicks never maximize. (Win+Up / snap-to-top still can;
/// blocking those needs a WndProc hook on WM_GETMINMAXINFO + SC_MAXIMIZE.)
/// gpui only swallows the double-clicks its own click counter agrees with; the rest reach
/// DefWindowProc, which maximizes any window that has WS_MAXIMIZEBOX.
pub fn no_maximize(hwnd: isize) {
    // SAFETY: hwnd is a live window; only one style bit is cleared.
    unsafe {
        let style = GetWindowLongPtrW(handle(hwnd), GWL_STYLE);
        SetWindowLongPtrW(
            handle(hwnd),
            GWL_STYLE,
            style & !(WS_MAXIMIZEBOX.0 as isize),
        );
    }
}

/// Cursor position in physical screen pixels.
pub fn cursor_px() -> Option<(i32, i32)> {
    let mut p = POINT::default();
    // SAFETY: `p` outlives the call.
    unsafe { GetCursorPos(&mut p).ok()? };
    Some((p.x, p.y))
}

/// Is the left mouse button down right now (whichever window has capture)?
pub fn lbutton_down() -> bool {
    // SAFETY: plain query; the high bit means "currently down".
    unsafe { GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000 != 0 }
}

/// Outer rectangle in physical screen pixels (`left, top, right, bottom`).
pub fn outer_rect(hwnd: isize) -> Option<RECT> {
    let mut r = RECT::default();
    // SAFETY: `r` outlives the call.
    unsafe { GetWindowRect(handle(hwnd), &mut r).ok()? };
    Some(r)
}

/// Move only (no resize, no z-order change, no activation): cheap enough for every drag tick.
pub fn move_to(hwnd: isize, x: i32, y: i32) {
    // SAFETY: hwnd is a live window; a failed move is just a missed frame.
    let _ = unsafe {
        SetWindowPos(
            handle(hwnd),
            None,
            x,
            y,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        )
    };
}

/// Show a window created hidden at an outer rectangle `(x, y, w, h)` in physical px, without
/// taking focus.
pub fn show_at(hwnd: isize, (x, y, w, h): (i32, i32, i32, i32), topmost: bool) {
    let after = if topmost { HWND_TOPMOST } else { HWND_TOP };
    // SAFETY: hwnd is a live window.
    let _ = unsafe {
        SetWindowPos(
            handle(hwnd),
            Some(after),
            x,
            y,
            w,
            h,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        )
    };
}

/// Of the windows in `candidates` whose rectangle contains `at`, the one highest in z-order.
pub fn topmost_at(candidates: &[isize], at: (i32, i32)) -> Option<isize> {
    let hit: Vec<isize> = candidates
        .iter()
        .copied()
        .filter(|&h| {
            outer_rect(h).is_some_and(|r| {
                (r.left..r.right).contains(&at.0) && (r.top..r.bottom).contains(&at.1)
            })
        })
        .collect();
    if hit.len() < 2 {
        return hit.first().copied();
    }
    // SAFETY: walking the desktop's top-level z-order; every handle is only compared.
    unsafe {
        let mut w = GetTopWindow(None).ok();
        while let Some(h) = w {
            if hit.contains(&(h.0 as isize)) {
                return Some(h.0 as isize);
            }
            w = GetWindow(h, GW_HWNDNEXT).ok();
        }
    }
    hit.first().copied()
}

/// Move the window so its client origin is `want`. gpui places a frameless window slightly off
/// (it assumes symmetric invisible borders), which would make the window creep on every restart.
pub fn place_client_origin(window: &Window, want: Point<Pixels>) {
    let Some(hwnd) = hwnd(window).map(handle) else {
        return;
    };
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
