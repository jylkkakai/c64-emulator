//! Window features that minifb doesn't have: fullscreen, dropping files, capturing the mouse, and
//! the Alt key on Windows. The first three are only for Windows so far. Elsewhere the mouse works
//! while it is over the window, and the others do nothing.

use std::path::PathBuf;

/// Files that were dropped on the window.
pub struct Drop {
    pub files: Vec<PathBuf>,
    pub shift: bool,
    pub control: bool,
}

#[cfg(windows)]
pub use windows::Native;

#[cfg(windows)]
mod windows {
    use super::Drop;
    use minifb::Window;
    use std::cell::{Cell, RefCell};
    use std::ffi::OsString;
    use std::mem::{size_of, transmute, zeroed};
    use std::os::windows::ffi::OsStringExt;
    use std::ptr::{null, null_mut};
    use winapi::shared::minwindef::{LPARAM, LRESULT, UINT, WPARAM};
    use winapi::shared::windef::{HWND, POINT, RECT};
    use winapi::um::shellapi::{DragAcceptFiles, DragFinish, DragQueryFileW, HDROP};
    use winapi::um::winuser::*;

    const ALT_SCAN_CODE: isize = 0x38;

    // The window procedure runs on the thread that updates the window, but Windows passes it no
    // data of ours.
    thread_local! {
        static ORIGINAL: Cell<isize> = const { Cell::new(0) };
        static ALT: Cell<bool> = const { Cell::new(false) };
        static DROPPED: RefCell<Option<Drop>> = const { RefCell::new(None) };
    }

    pub struct Native {
        window: HWND,
        /// The window's style and place before it filled the screen.
        normal: Option<(isize, WINDOWPLACEMENT)>,
        /// Where the captured mouse was last seen.
        mouse: Option<POINT>,
    }

    impl Native {
        /// Use only one, and keep the window as long.
        pub fn new(window: &Window) -> Self {
            let window = window.get_window_handle() as HWND;
            // SAFETY: the window exists and belongs to this thread. `procedure` passes on all
            // messages to the original procedure, which is stored before any can arrive.
            unsafe {
                ORIGINAL.set(GetWindowLongPtrW(window, GWLP_WNDPROC));
                SetWindowLongPtrW(window, GWLP_WNDPROC, procedure as *const () as isize);
                DragAcceptFiles(window, 1);
            }
            Native {
                window,
                normal: None,
                mouse: None,
            }
        }

        /// Whether the left Alt key is down.
        pub fn alt(&self, _: &Window) -> bool {
            ALT.get()
        }

        pub fn dropped(&self) -> Option<Drop> {
            DROPPED.take()
        }

        /// Keeps the mouse inside the window, or lets it go.
        pub fn capture_mouse(&mut self, capture: bool) {
            self.mouse = None;
            if !capture {
                // SAFETY: no rectangle means the whole screen.
                unsafe { ClipCursor(null()) };
            }
        }

        /// How far the captured mouse has moved to the right and down since the last call, in
        /// window pixels. None if another window is in front.
        pub fn mouse_motion(&mut self, _: &Window) -> Option<[f32; 2]> {
            let area = self.inside()?;
            let center = POINT {
                x: (area.left + area.right) / 2,
                y: (area.top + area.bottom) / 2,
            };
            // SAFETY: these only read and write the given structures.
            unsafe {
                if GetForegroundWindow() != self.window {
                    return None;
                }
                // Windows forgets this when the window changes.
                ClipCursor(&area);
                let now = cursor()?;
                let last = self.mouse.unwrap_or(now);
                self.mouse = Some(now);
                // Go back before the edge stops it.
                if (now.x - center.x).abs() > (area.right - area.left) / 4
                    || (now.y - center.y).abs() > (area.bottom - area.top) / 4
                {
                    SetCursorPos(center.x, center.y);
                    self.mouse = cursor();
                }
                Some([(now.x - last.x) as f32, (now.y - last.y) as f32])
            }
        }

        /// Whether the mouse is over the picture.
        pub fn mouse_is_inside(&self, _: &Window) -> bool {
            match (self.inside(), cursor()) {
                (Some(area), Some(mouse)) => {
                    (area.left..area.right).contains(&mouse.x)
                        && (area.top..area.bottom).contains(&mouse.y)
                }
                _ => false,
            }
        }

        /// The place of the window's inside on the screen.
        fn inside(&self) -> Option<RECT> {
            // SAFETY: the window exists, and both functions fill in the structures.
            unsafe {
                let mut area: RECT = zeroed();
                let mut corner: POINT = zeroed();
                if GetClientRect(self.window, &mut area) == 0
                    || ClientToScreen(self.window, &mut corner) == 0
                    || area.right == 0
                {
                    return None;
                }
                area.left += corner.x;
                area.right += corner.x;
                area.top += corner.y;
                area.bottom += corner.y;
                Some(area)
            }
        }

        /// Returns whether the window now fills the screen.
        pub fn toggle_fullscreen(&mut self) -> bool {
            let window = self.window;
            // SAFETY: the window exists, and the structures have their sizes filled in.
            unsafe {
                if let Some((style, placement)) = self.normal.take() {
                    SetWindowLongPtrW(window, GWL_STYLE, style);
                    SetWindowPlacement(window, &placement);
                    let keep = SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED;
                    SetWindowPos(window, null_mut(), 0, 0, 0, 0, keep);
                    return false;
                }
                let mut placement: WINDOWPLACEMENT = zeroed();
                placement.length = size_of::<WINDOWPLACEMENT>() as u32;
                let mut monitor: MONITORINFO = zeroed();
                monitor.cbSize = size_of::<MONITORINFO>() as u32;
                let screen = MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST);
                if GetWindowPlacement(window, &mut placement) == 0
                    || GetMonitorInfoW(screen, &mut monitor) == 0
                {
                    return false;
                }
                let style = GetWindowLongPtrW(window, GWL_STYLE);
                self.normal = Some((style, placement));
                let borderless = style & !(WS_OVERLAPPEDWINDOW as isize);
                SetWindowLongPtrW(window, GWL_STYLE, borderless);
                let area = monitor.rcMonitor;
                SetWindowPos(
                    window,
                    HWND_TOP,
                    area.left,
                    area.top,
                    area.right - area.left,
                    area.bottom - area.top,
                    SWP_FRAMECHANGED,
                );
                true
            }
        }
    }

    fn cursor() -> Option<POINT> {
        // SAFETY: it fills in the structure.
        unsafe {
            let mut position: POINT = zeroed();
            (GetCursorPos(&mut position) != 0).then_some(position)
        }
    }

    unsafe extern "system" fn procedure(
        window: HWND,
        message: UINT,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        // SAFETY: this is the procedure that minifb set, and WM_DROPFILES brings a valid HDROP.
        unsafe {
            let original: WNDPROC = transmute(ORIGINAL.get());
            match message {
                WM_DROPFILES => {
                    let shift = GetAsyncKeyState(VK_SHIFT) < 0;
                    let control = GetAsyncKeyState(VK_CONTROL) < 0;
                    let files = dropped_files(wparam as HDROP);
                    DROPPED.set(Some(Drop {
                        files,
                        shift,
                        control,
                    }));
                    SetForegroundWindow(window);
                    return 0;
                }
                // Bit 24 is set for the right Alt key.
                WM_KEYDOWN | WM_SYSKEYDOWN | WM_KEYUP | WM_SYSKEYUP
                    if lparam >> 16 & 0x1FF == ALT_SCAN_CODE =>
                {
                    ALT.set(matches!(message, WM_KEYDOWN | WM_SYSKEYDOWN));
                }
                // Windows would beep, because there is no menu.
                WM_SYSCHAR => return 0,
                // Keys that are let go in another window would otherwise stay down.
                WM_KILLFOCUS => {
                    ALT.set(false);
                    for scan_code in 0..0x200 {
                        CallWindowProcW(original, window, WM_KEYUP, 0, scan_code << 16);
                    }
                }
                _ => {}
            }
            CallWindowProcW(original, window, message, wparam, lparam)
        }
    }

    unsafe fn dropped_files(drop: HDROP) -> Vec<std::path::PathBuf> {
        // SAFETY: each buffer has room for the length asked for, and the final zero.
        unsafe {
            let count = DragQueryFileW(drop, u32::MAX, null_mut(), 0);
            let files = (0..count)
                .map(|i| {
                    let length = DragQueryFileW(drop, i, null_mut(), 0);
                    let mut name = vec![0; length as usize + 1];
                    DragQueryFileW(drop, i, name.as_mut_ptr(), length + 1);
                    OsString::from_wide(&name[..length as usize]).into()
                })
                .collect();
            DragFinish(drop);
            files
        }
    }
}

#[cfg(not(windows))]
pub struct Native {
    mouse: Option<(f32, f32)>,
}

#[cfg(not(windows))]
impl Native {
    pub fn new(_: &minifb::Window) -> Self {
        Native { mouse: None }
    }

    pub fn alt(&self, window: &minifb::Window) -> bool {
        window.is_key_down(minifb::Key::LeftAlt)
    }

    pub fn dropped(&self) -> Option<Drop> {
        None
    }

    pub fn toggle_fullscreen(&mut self) -> bool {
        false
    }

    pub fn capture_mouse(&mut self, _: bool) {
        self.mouse = None;
    }

    pub fn mouse_motion(&mut self, window: &minifb::Window) -> Option<[f32; 2]> {
        if !window.is_active() {
            return None;
        }
        let now = window.get_unscaled_mouse_pos(minifb::MouseMode::Discard);
        let motion = match (self.mouse, now) {
            (Some(last), Some(now)) => [now.0 - last.0, now.1 - last.1],
            _ => [0.0, 0.0],
        };
        self.mouse = now;
        Some(motion)
    }

    pub fn mouse_is_inside(&self, window: &minifb::Window) -> bool {
        window
            .get_unscaled_mouse_pos(minifb::MouseMode::Discard)
            .is_some()
    }
}
