//! Events and window properties past those of Breenix's kernel interface. Every system names them
//! alike. Breenix's compositor does not send these events yet (`docs/backends.md`).

/// Kinds of events, from 64 on, where the kernel's own kinds do not reach.
pub mod kind {
    /// Scrolling as a touchpad gives it: `scroll_x` and `scroll_y` in 64ths of a device pixel, and the
    /// `phase` in `button`. It comes in place of `SCROLL` for a window that asked for it.
    pub const SCROLL_FINE: u16 = 64;
    /// Two fingers apart or together at `x`, `y`: `scroll_y` is the change of size in millionths, and
    /// the `phase` is in `button`.
    pub const MAGNIFY: u16 = 65;
    /// Two fingers turning at `x`, `y`: `scroll_y` is the turn in thousandths of a degree, left positive.
    pub const ROTATE: u16 = 66;
    /// Text that an input method has not settled: `text`, with the selected part from byte `x` to byte
    /// `y`. Empty text says that there is none any more.
    pub const MARKED: u16 = 67;
    /// The window is on a screen with `width` device pixels to the logical unit. A `RESIZE_REQUESTED`
    /// with its size in the new pixels follows.
    pub const SCALE: u16 = 68;
    /// The system's appearance: `pressed` is 1 when it is dark.
    pub const APPEARANCE: u16 = 69;
    /// `pressed` is 1 when the window fills its screen now.
    pub const FULL_SCREEN: u16 = 70;
    /// The user opens a file with this program: its path in `text`. `flags` bit 0 says that the path
    /// goes on in the next event.
    pub const OPEN: u16 = 71;
}

/// Where a movement on a touchpad stands.
pub mod phase {
    /// A wheel, which has no beginning and no end.
    pub const NONE: u32 = 0;
    pub const BEGAN: u32 = 1;
    pub const CHANGED: u32 = 2;
    pub const ENDED: u32 = 3;
    /// The fingers are up, and the movement runs out.
    pub const MOMENTUM: u32 = 4;
    pub const MOMENTUM_ENDED: u32 = 5;
}
