#![allow(unsafe_code)]

use std::ffi::c_void;
use std::sync::atomic::{AtomicUsize, Ordering};

use core_foundation::base::TCFType;
use core_foundation::boolean::CFBoolean;
use core_foundation::dictionary::{CFDictionary, CFDictionaryRef};
use core_foundation::runloop::{CFRunLoop, kCFRunLoopCommonModes};
use core_foundation::string::{CFString, CFStringRef};
use core_graphics::display::CGDisplay;
use core_graphics::event::{
    CGEvent, CGEventTap, CGEventTapLocation, CGEventTapOptions, CGEventTapPlacement, CGEventType, CallbackResult,
    EventField,
};
use core_graphics::geometry::CGPoint;
use crossglide_core::clipboard::Clipboard;
use crossglide_core::host::Input;
use crossglide_core::keys::{Button, Key, mac_modifier_is_down};
use crossglide_core::pointer::{Point, Rect};
use objc2::rc::Retained;
use objc2_app_kit::{NSPasteboard, NSPasteboardTypeString};
use objc2_foundation::NSString;

const CAPS_LOCK_KEYCODE: u16 = 0x39;

static TAP_PORT: AtomicUsize = AtomicUsize::new(0);

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    static kAXTrustedCheckOptionPrompt: CFStringRef;
    fn AXIsProcessTrusted() -> u8;
    fn AXIsProcessTrustedWithOptions(options: CFDictionaryRef) -> u8;
    fn CGPreflightListenEventAccess() -> bool;
    fn CGRequestListenEventAccess() -> bool;
    fn CGEventTapEnable(tap: *mut c_void, enable: bool);
    fn CGSetLocalEventsSuppressionInterval(seconds: f64) -> i32;
    fn CGSSetConnectionProperty(connection: u32, target: u32, key: CFStringRef, value: *const c_void) -> i32;
    fn _CGSDefaultConnection() -> u32;
}

pub fn accessibility_granted(prompt: bool) -> bool {
    unsafe {
        if !prompt {
            return AXIsProcessTrusted() != 0;
        }
        let key = CFString::wrap_under_get_rule(kAXTrustedCheckOptionPrompt);
        let options = CFDictionary::from_CFType_pairs(&[(key, CFBoolean::true_value())]);
        AXIsProcessTrustedWithOptions(options.as_concrete_TypeRef()) != 0
    }
}

pub fn input_monitoring_granted(prompt: bool) -> bool {
    unsafe {
        if prompt {
            CGRequestListenEventAccess()
        } else {
            CGPreflightListenEventAccess()
        }
    }
}

pub fn displays() -> Vec<Rect> {
    CGDisplay::active_displays()
        .unwrap_or_default()
        .into_iter()
        .map(|id| {
            let bounds = CGDisplay::new(id).bounds();
            Rect {
                x: bounds.origin.x,
                y: bounds.origin.y,
                w: bounds.size.width,
                h: bounds.size.height,
            }
        })
        .collect()
}

pub fn prepare_cursor_control() {
    let key = CFString::from_static_string("SetsCursorInBackground");
    unsafe {
        let connection = _CGSDefaultConnection();
        CGSSetConnectionProperty(
            connection,
            connection,
            key.as_concrete_TypeRef(),
            CFBoolean::true_value().as_CFTypeRef(),
        );
        CGSetLocalEventsSuppressionInterval(0.0);
    }
}

pub fn warp(to: Point) {
    let _ = CGDisplay::warp_mouse_cursor_position(CGPoint::new(to.x, to.y));
}

pub fn capture_cursor(pin: Point) {
    let _ = CGDisplay::main().hide_cursor();
    warp(pin);
    let _ = CGDisplay::associate_mouse_and_mouse_cursor_position(false);
}

pub fn release_cursor(to: Option<Point>) {
    let _ = CGDisplay::associate_mouse_and_mouse_cursor_position(true);
    if let Some(to) = to {
        warp(to);
    }
    let _ = CGDisplay::main().show_cursor();
}

const PRIVATE_PASTEBOARD_TYPES: [&str; 2] = ["org.nspasteboard.ConcealedType", "org.nspasteboard.TransientType"];

pub struct Pasteboard {
    board: Retained<NSPasteboard>,
    seen: isize,
}

impl Pasteboard {
    pub fn general() -> Self {
        Self::watching(NSPasteboard::generalPasteboard())
    }

    fn watching(board: Retained<NSPasteboard>) -> Self {
        let seen = board.changeCount();
        Self { board, seen }
    }

    fn is_private(&self) -> bool {
        self.board.types().is_some_and(|types| {
            (0..types.count()).any(|i| PRIVATE_PASTEBOARD_TYPES.contains(&types.objectAtIndex(i).to_string().as_str()))
        })
    }
}

impl Clipboard for Pasteboard {
    fn take_change(&mut self) -> Option<String> {
        let count = self.board.changeCount();
        if count == self.seen {
            return None;
        }
        self.seen = count;
        if self.is_private() {
            return None;
        }
        self.board
            .stringForType(unsafe { NSPasteboardTypeString })
            .map(|text| text.to_string())
    }

    fn set(&mut self, text: &str) {
        self.board.clearContents();
        self.board
            .setString_forType(&NSString::from_str(text), unsafe { NSPasteboardTypeString });
        self.seen = self.board.changeCount();
    }
}

fn translate(kind: CGEventType, event: &CGEvent) -> (Option<Input>, Option<Input>) {
    let integer = |field| event.get_integer_value_field(field);
    let button = |button, down| (Some(Input::Button { button, down }), None);
    let other_button = |down| match integer(EventField::MOUSE_EVENT_BUTTON_NUMBER) {
        2 => button(Button::Middle, down),
        3 => button(Button::Back, down),
        4 => button(Button::Forward, down),
        _ => (None, None),
    };
    let key = |down| {
        let key = Key::from_mac_keycode(integer(EventField::KEYBOARD_EVENT_KEYCODE) as u16);
        (key.map(|key| Input::Key { key, down }), None)
    };
    match kind {
        CGEventType::MouseMoved
        | CGEventType::LeftMouseDragged
        | CGEventType::RightMouseDragged
        | CGEventType::OtherMouseDragged => {
            let at = event.location();
            let dx = integer(EventField::MOUSE_EVENT_DELTA_X) as f64;
            let dy = integer(EventField::MOUSE_EVENT_DELTA_Y) as f64;
            (
                Some(Input::Move {
                    x: at.x,
                    y: at.y,
                    dx,
                    dy,
                }),
                None,
            )
        }
        CGEventType::LeftMouseDown => button(Button::Left, true),
        CGEventType::LeftMouseUp => button(Button::Left, false),
        CGEventType::RightMouseDown => button(Button::Right, true),
        CGEventType::RightMouseUp => button(Button::Right, false),
        CGEventType::OtherMouseDown => other_button(true),
        CGEventType::OtherMouseUp => other_button(false),
        CGEventType::ScrollWheel => {
            let continuous = integer(EventField::SCROLL_WHEEL_EVENT_IS_CONTINUOUS) != 0;
            let (dv, dh) = if continuous {
                (
                    integer(EventField::SCROLL_WHEEL_EVENT_POINT_DELTA_AXIS_1) as f64,
                    integer(EventField::SCROLL_WHEEL_EVENT_POINT_DELTA_AXIS_2) as f64,
                )
            } else {
                (
                    event.get_double_value_field(EventField::SCROLL_WHEEL_EVENT_FIXED_POINT_DELTA_AXIS_1),
                    event.get_double_value_field(EventField::SCROLL_WHEEL_EVENT_FIXED_POINT_DELTA_AXIS_2),
                )
            };
            (Some(Input::Scroll { continuous, dv, dh }), None)
        }
        CGEventType::KeyDown => key(true),
        CGEventType::KeyUp => key(false),
        CGEventType::FlagsChanged => {
            let keycode = integer(EventField::KEYBOARD_EVENT_KEYCODE) as u16;
            let Some(key) = Key::from_mac_keycode(keycode) else {
                return (None, None);
            };
            if keycode == CAPS_LOCK_KEYCODE {
                return (
                    Some(Input::Key { key, down: true }),
                    Some(Input::Key { key, down: false }),
                );
            }
            let down = mac_modifier_is_down(keycode, event.get_flags().bits());
            (down.map(|down| Input::Key { key, down }), None)
        }
        _ => (None, None),
    }
}

pub fn run_event_tap(handler: impl Fn(Option<Input>, Option<Input>) -> bool + Send + 'static) -> Result<(), String> {
    let events = vec![
        CGEventType::LeftMouseDown,
        CGEventType::LeftMouseUp,
        CGEventType::RightMouseDown,
        CGEventType::RightMouseUp,
        CGEventType::OtherMouseDown,
        CGEventType::OtherMouseUp,
        CGEventType::MouseMoved,
        CGEventType::LeftMouseDragged,
        CGEventType::RightMouseDragged,
        CGEventType::OtherMouseDragged,
        CGEventType::ScrollWheel,
        CGEventType::KeyDown,
        CGEventType::KeyUp,
        CGEventType::FlagsChanged,
    ];
    let tap = CGEventTap::new(
        CGEventTapLocation::Session,
        CGEventTapPlacement::HeadInsertEventTap,
        CGEventTapOptions::Default,
        events,
        move |_proxy, kind, event| {
            if matches!(
                kind,
                CGEventType::TapDisabledByTimeout | CGEventType::TapDisabledByUserInput
            ) {
                let port = TAP_PORT.load(Ordering::SeqCst);
                if port != 0 {
                    unsafe { CGEventTapEnable(port as *mut c_void, true) };
                }
                return CallbackResult::Keep;
            }
            let (first, second) = translate(kind, event);
            if handler(first, second) {
                CallbackResult::Drop
            } else {
                CallbackResult::Keep
            }
        },
    )
    .map_err(|()| "macOS refused to create the event tap; grant Accessibility permission and try again".to_owned())?;
    let source = tap
        .mach_port()
        .create_runloop_source(0)
        .map_err(|()| "cannot attach the event tap to the run loop".to_owned())?;
    CFRunLoop::get_current().add_source(&source, unsafe { kCFRunLoopCommonModes });
    tap.enable();
    TAP_PORT.store(tap.mach_port().as_concrete_TypeRef() as usize, Ordering::SeqCst);
    CFRunLoop::run_current();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pasteboard_reports_foreign_copies_but_not_its_own_writes() {
        let board = NSPasteboard::pasteboardWithUniqueName();
        let mut ours = Pasteboard::watching(board.clone());
        assert_eq!(ours.take_change(), None);

        ours.set("written by crossglide ✓\n第二行");
        assert_eq!(ours.take_change(), None);
        let stored = board
            .stringForType(unsafe { NSPasteboardTypeString })
            .map(|text| text.to_string());
        assert_eq!(stored.as_deref(), Some("written by crossglide ✓\n第二行"));

        board.clearContents();
        board.setString_forType(&NSString::from_str("copied by the user"), unsafe {
            NSPasteboardTypeString
        });
        assert_eq!(ours.take_change().as_deref(), Some("copied by the user"));
        assert_eq!(ours.take_change(), None);

        board.clearContents();
        board.setString_forType(&NSString::from_str("hunter2"), unsafe { NSPasteboardTypeString });
        board.setString_forType(
            &NSString::from_str(""),
            &NSString::from_str("org.nspasteboard.ConcealedType"),
        );
        assert_eq!(ours.take_change(), None, "a password manager's copy was shared");
    }
}
