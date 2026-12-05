#![allow(unsafe_code)]

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crossglide_core::agent::Injector;
use crossglide_core::clipboard::Clipboard;
use crossglide_core::frame::Screen;
use crossglide_core::keys::{Button, Key, windows_absolute};
use windows_sys::Win32::System::Console::SetConsoleCtrlHandler;
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, GetClipboardSequenceNumber, IsClipboardFormatAvailable,
    OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows_sys::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, HIGH_PRIORITY_CLASS, SetPriorityClass};
use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForSystem, SetProcessDpiAwarenessContext,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP,
    KEYEVENTF_SCANCODE, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
    MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP,
    MOUSEEVENTF_VIRTUALDESK, MOUSEEVENTF_WHEEL, MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, MOUSEINPUT, SendInput,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};
use windows_sys::core::BOOL;

const EXTRA_INFO: usize = 0x5345_414D;
const XBUTTON_BACK: u32 = 1;
const XBUTTON_FORWARD: u32 = 2;
const BASE_DPI: u32 = 96;
const STOP_GRACE: Duration = Duration::from_millis(300);
const MODIFIERS: [Key; 8] = [
    Key::LEFT_CTRL,
    Key::LEFT_SHIFT,
    Key::LEFT_ALT,
    Key::LEFT_GUI,
    Key::RIGHT_CTRL,
    Key::RIGHT_SHIFT,
    Key::RIGHT_ALT,
    Key::RIGHT_GUI,
];

static STOP: AtomicBool = AtomicBool::new(false);

unsafe extern "system" fn on_console_event(_event: u32) -> BOOL {
    STOP.store(true, Ordering::SeqCst);
    std::thread::sleep(STOP_GRACE);
    1
}

pub fn stop_on_console_close() -> &'static AtomicBool {
    unsafe { SetConsoleCtrlHandler(Some(on_console_event), 1) };
    &STOP
}

const CF_UNICODETEXT: u32 = 13;
const CLIPBOARD_OPEN_ATTEMPTS: u32 = 20;
const CLIPBOARD_RETRY: Duration = Duration::from_millis(5);
const EXCLUDED_FORMAT: &str = "ExcludeClipboardContentFromMonitorProcessing";

fn with_open_clipboard<T>(body: impl FnOnce() -> T) -> Option<T> {
    for _ in 0..CLIPBOARD_OPEN_ATTEMPTS {
        if unsafe { OpenClipboard(std::ptr::null_mut()) } != 0 {
            let result = body();
            unsafe { CloseClipboard() };
            return Some(result);
        }
        std::thread::sleep(CLIPBOARD_RETRY);
    }
    None
}

fn read_clipboard_text() -> Option<String> {
    with_open_clipboard(|| unsafe {
        let excluded: Vec<u16> = EXCLUDED_FORMAT.encode_utf16().chain(std::iter::once(0)).collect();
        if IsClipboardFormatAvailable(RegisterClipboardFormatW(excluded.as_ptr())) != 0 {
            return None;
        }
        let handle = GetClipboardData(CF_UNICODETEXT);
        if handle.is_null() {
            return None;
        }
        let data = GlobalLock(handle).cast::<u16>();
        if data.is_null() {
            return None;
        }
        let units = std::slice::from_raw_parts(data, GlobalSize(handle) / size_of::<u16>());
        let text = String::from_utf16_lossy(units.split(|unit| *unit == 0).next().unwrap_or_default());
        GlobalUnlock(handle);
        Some(text.replace("\r\n", "\n"))
    })
    .flatten()
}

fn write_clipboard_text(text: &str) -> bool {
    let windows_text = text.replace("\r\n", "\n").replace('\n', "\r\n");
    let units: Vec<u16> = windows_text.encode_utf16().chain(std::iter::once(0)).collect();
    with_open_clipboard(|| unsafe {
        let handle = GlobalAlloc(GMEM_MOVEABLE, units.len() * size_of::<u16>());
        if handle.is_null() {
            return false;
        }
        let data = GlobalLock(handle).cast::<u16>();
        if data.is_null() {
            return false;
        }
        std::ptr::copy_nonoverlapping(units.as_ptr(), data, units.len());
        GlobalUnlock(handle);
        EmptyClipboard() != 0 && !SetClipboardData(CF_UNICODETEXT, handle).is_null()
    })
    .unwrap_or(false)
}

pub struct SystemClipboard {
    seen: u32,
}

impl SystemClipboard {
    pub fn new() -> Self {
        Self {
            seen: unsafe { GetClipboardSequenceNumber() },
        }
    }
}

impl Clipboard for SystemClipboard {
    fn take_change(&mut self) -> Option<String> {
        let sequence = unsafe { GetClipboardSequenceNumber() };
        if sequence == self.seen {
            return None;
        }
        self.seen = sequence;
        read_clipboard_text()
    }

    fn set(&mut self, text: &str) {
        write_clipboard_text(text);
        self.seen = unsafe { GetClipboardSequenceNumber() };
    }
}

pub struct SendInputInjector;

impl SendInputInjector {
    pub fn new() -> Self {
        unsafe {
            SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            SetPriorityClass(GetCurrentProcess(), HIGH_PRIORITY_CLASS);
        }
        let mut injector = Self;
        for key in MODIFIERS {
            injector.key(key, false);
        }
        injector
    }
}

fn virtual_screen() -> (i32, i32, i32, i32) {
    unsafe {
        (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
        )
    }
}

fn send(input: INPUT) -> bool {
    unsafe { SendInput(1, &input, size_of::<INPUT>() as i32) == 1 }
}

fn mouse(dx: i32, dy: i32, data: u32, flags: u32) -> bool {
    send(INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                mouseData: data,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: EXTRA_INFO,
            },
        },
    })
}

impl Injector for SendInputInjector {
    fn move_to(&mut self, x: i32, y: i32) -> bool {
        let (left, top, width, height) = virtual_screen();
        mouse(
            windows_absolute(x, left, width),
            windows_absolute(y, top, height),
            0,
            MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
        )
    }

    fn wheel(&mut self, vertical: i32, horizontal: i32) -> bool {
        let vertical_ok = vertical == 0 || mouse(0, 0, vertical as u32, MOUSEEVENTF_WHEEL);
        let horizontal_ok = horizontal == 0 || mouse(0, 0, horizontal as u32, MOUSEEVENTF_HWHEEL);
        vertical_ok && horizontal_ok
    }

    fn key(&mut self, key: Key, down: bool) -> bool {
        let Some((scan, extended)) = key.windows_scan() else {
            return true;
        };
        let mut flags = KEYEVENTF_SCANCODE;
        if extended {
            flags |= KEYEVENTF_EXTENDEDKEY;
        }
        if !down {
            flags |= KEYEVENTF_KEYUP;
        }
        send(INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: 0,
                    wScan: scan,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: EXTRA_INFO,
                },
            },
        })
    }

    fn button(&mut self, button: Button, down: bool) -> bool {
        let (flags, data) = match (button, down) {
            (Button::Left, true) => (MOUSEEVENTF_LEFTDOWN, 0),
            (Button::Left, false) => (MOUSEEVENTF_LEFTUP, 0),
            (Button::Right, true) => (MOUSEEVENTF_RIGHTDOWN, 0),
            (Button::Right, false) => (MOUSEEVENTF_RIGHTUP, 0),
            (Button::Middle, true) => (MOUSEEVENTF_MIDDLEDOWN, 0),
            (Button::Middle, false) => (MOUSEEVENTF_MIDDLEUP, 0),
            (Button::Back, true) => (MOUSEEVENTF_XDOWN, XBUTTON_BACK),
            (Button::Back, false) => (MOUSEEVENTF_XUP, XBUTTON_BACK),
            (Button::Forward, true) => (MOUSEEVENTF_XDOWN, XBUTTON_FORWARD),
            (Button::Forward, false) => (MOUSEEVENTF_XUP, XBUTTON_FORWARD),
        };
        mouse(0, 0, data, flags)
    }

    fn screen(&mut self) -> Screen {
        let (x, y, width, height) = virtual_screen();
        let scale = unsafe { GetDpiForSystem() }.saturating_mul(1000) / BASE_DPI;
        Screen {
            x,
            y,
            w: width.max(0) as u32,
            h: height.max(0) as u32,
            scale_permille: scale.min(u32::from(u16::MAX)) as u16,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;

    const SETTLE: Duration = Duration::from_millis(500);
    const VK_F13: i32 = 0x7C;
    const VK_LSHIFT: i32 = 0xA0;
    const VK_RSHIFT: i32 = 0xA1;
    const VK_LCONTROL: i32 = 0xA2;
    const VK_RCONTROL: i32 = 0xA3;
    const KEY_F13: Key = Key(0x68);

    fn cursor() -> (i32, i32) {
        let mut point = POINT { x: 0, y: 0 };
        unsafe { GetCursorPos(&mut point) };
        (point.x, point.y)
    }

    fn is_down(virtual_key: i32) -> bool {
        unsafe { GetAsyncKeyState(virtual_key) < 0 }
    }

    fn settle(check: impl Fn() -> Result<(), String>) {
        let start = Instant::now();
        while let Err(problem) = check() {
            assert!(start.elapsed() < SETTLE, "{problem}");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn the_clipboard_reports_foreign_copies_but_not_its_own_writes() {
        let mut ours = SystemClipboard::new();
        assert_eq!(ours.take_change(), None);

        ours.set("written by crossglide ✓\n第二行");
        assert_eq!(ours.take_change(), None);
        assert_eq!(
            read_clipboard_text().as_deref(),
            Some("written by crossglide ✓\n第二行")
        );

        assert!(write_clipboard_text("copied by the user\r\nsecond line"));
        assert_eq!(ours.take_change().as_deref(), Some("copied by the user\nsecond line"));
        assert_eq!(ours.take_change(), None);
    }

    #[test]
    fn windows_observes_exactly_what_is_injected() {
        let mut injector = SendInputInjector::new();
        let screen = injector.screen();
        assert!(
            screen.w > 0 && screen.h > 0 && screen.scale_permille >= 1000,
            "{screen:?}"
        );
        let (width, height) = (screen.w as i32, screen.h as i32);
        let mut targets = vec![
            (screen.x, screen.y),
            (screen.x + width - 1, screen.y),
            (screen.x, screen.y + height - 1),
            (screen.x + width - 1, screen.y + height - 1),
        ];
        targets.extend(
            (0..width)
                .step_by(37)
                .map(|dx| (screen.x + dx, screen.y + (dx * 7) % height)),
        );
        for (x, y) in targets {
            assert!(
                injector.move_to(x, y),
                "SendInput rejected the move to {x},{y} on {screen:?}"
            );
            settle(|| {
                let at = cursor();
                if at == (x, y) {
                    Ok(())
                } else {
                    Err(format!("asked for {x},{y} on {screen:?}, cursor is at {at:?}"))
                }
            });
        }

        let keys = [
            (KEY_F13, VK_F13, None),
            (Key::LEFT_SHIFT, VK_LSHIFT, Some(VK_RSHIFT)),
            (Key::RIGHT_SHIFT, VK_RSHIFT, Some(VK_LSHIFT)),
            (Key::LEFT_CTRL, VK_LCONTROL, Some(VK_RCONTROL)),
            (Key::RIGHT_CTRL, VK_RCONTROL, Some(VK_LCONTROL)),
        ];
        for (key, virtual_key, twin) in keys {
            assert!(injector.key(key, true), "SendInput rejected key {key:?}");
            settle(|| {
                if is_down(virtual_key) {
                    Ok(())
                } else {
                    Err(format!("{key:?} never went down"))
                }
            });
            if let Some(twin) = twin {
                assert!(!is_down(twin), "{key:?} also pressed its left/right twin");
            }
            assert!(injector.key(key, false));
            settle(|| {
                if is_down(virtual_key) {
                    Err(format!("{key:?} never came back up"))
                } else {
                    Ok(())
                }
            });
        }
    }
}
