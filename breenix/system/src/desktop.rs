//! The desktop's appearance. Its settings name a look, and the looks that they can name are dark.

pub fn dark() -> bool {
    true
}

/// The compositor draws the frames of windows, in the desktop's look.
pub fn keep_dark(_dark: bool) {}
