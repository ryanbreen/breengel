//! The numbers that BreenGL's other systems take for events and for a window's state are the kernel's own.
use breengel_system::window::abi as window;

#[allow(dead_code)]
#[path = "../../../crates/system/src/window_abi.rs"]
mod window_abi;

#[test]
fn the_numbers_are_the_kernel_s() {
    macro_rules! same {
        ($a:path, $b:path: $($name:ident)*) => {{ use $a as a; use $b as b; $(assert_eq!(a::$name, b::$name, stringify!($name));)* }};
    }
    same!(window_abi::op, window::op: EVENT_FD);
    same!(window_abi::limits, window::limits: MAX_DIMENSION MAX_TITLE MAX_DAMAGE EVENT_TEXT);
    same!(window_abi::win_flags, window::win_flags: REGISTERED VISIBLE MINIMIZED FOCUSED COVERED);
    same!(window_abi::event_kind, window::event_kind: KEY_PRESS KEY_RELEASE TEXT POINTER_MOVE POINTER_BUTTON SCROLL FOCUS_GAINED FOCUS_LOST CLOSE_REQUESTED RESIZED RESIZE_FAILED FONT_CHANGED COMPOSITOR_CHANGED OVERFLOW RESIZE_REQUESTED POINTER_ENTER POINTER_LEAVE POINTER_CANCEL DRAG_OVER DRAG_LEAVE DRAG_DROP DRAG_ENDED);
    same!(window_abi::modifier, window::modifier: SHIFT CTRL ALT SUPER);
    same!(window_abi::button, window::button: LEFT RIGHT MIDDLE);
    same!(window_abi::cursor_shape, window::cursor_shape: ARROW RESIZE_NS RESIZE_EW RESIZE_NWSE RESIZE_NESW HIDDEN TEXT HAND);
    assert!(window::event_kind::LAST < breengel_system::window::more::kind::SCROLL_FINE, "the kernel's events end before the added ones");
}
