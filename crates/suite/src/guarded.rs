//! A surface in memory with a pattern in the padding of each row, which a check reads pixel by pixel.

use crate::*;
use libgfx_ref::framebuf::Format;
use std::cell::{Cell, RefCell, RefMut};

pub(crate) struct Guarded {
    fb: RefCell<FrameBuf>,
    pub width: usize,
    pub height: usize,
    pub stride: usize,
    pub bpp: usize,
    pub bgr: bool,
    /// Whether a check has read its pixels: then it is what the case judged.
    pub read: Cell<bool>,
    pub reference: RefCell<Option<Vec<u8>>>,
}

fn sentinel(row: usize, i: usize) -> u8 {
    (0xA5 ^ (row as u8).wrapping_mul(29) ^ (i as u8).wrapping_mul(7)) | 1
}

impl Guarded {
    pub fn new(width: usize, height: usize, stride: usize, bpp: usize, bgr: bool) -> Guarded {
        let format = Format { bpp, is_bgr: bgr, premultiplied: false };
        let fb = FrameBuf::over(vec![0; stride * height], width, height, stride, format).expect("a surface for a case");
        let g = Guarded { fb: RefCell::new(fb), width, height, stride, bpp, bgr, read: Cell::new(false), reference: RefCell::new(None) };
        g.fill(Color::rgb(0, 0, 0));
        g
    }

    /// Four bytes to a pixel, BGRX, without padding.
    pub fn bgrx(width: usize, height: usize) -> Guarded {
        Guarded::new(width, height, width * 4, 4, true)
    }

    /// Every pixel `c` and every byte of padding its pattern again.
    pub fn reset(&mut self, c: Color) {
        self.fill(c);
    }

    fn fill(&self, c: Color) {
        let channels = if self.bgr { [c.b, c.g, c.r, 255] } else { [c.r, c.g, c.b, 255] };
        let mut fb = self.fb.borrow_mut();
        for (y, row) in fb.memory_mut().chunks_mut(self.stride).enumerate() {
            let (pixels, padding) = row.split_at_mut(self.width * self.bpp);
            pixels.chunks_exact_mut(self.bpp).for_each(|pixel| pixel.copy_from_slice(&channels[..self.bpp]));
            padding.iter_mut().enumerate().for_each(|(i, byte)| *byte = sentinel(y, pixels.len() + i));
        }
    }

    pub fn fb(&self) -> RefMut<'_, FrameBuf> {
        self.fb.borrow_mut()
    }

    /// The bytes of a pixel, as they are in memory.
    pub fn bytes(&self, x: usize, y: usize) -> Vec<u8> {
        self.read.set(true);
        self.fb.borrow().memory()[y * self.stride + x * self.bpp..][..self.bpp].to_vec()
    }

    pub fn rgb(&self, x: usize, y: usize) -> [u8; 3] {
        self.read.set(true);
        let fb = self.fb.borrow();
        let p = &fb.memory()[y * self.stride + x * self.bpp..];
        if self.bgr { [p[2], p[1], p[0]] } else { [p[0], p[1], p[2]] }
    }

    pub fn color(&self, x: usize, y: usize) -> Color {
        let [r, g, b] = self.rgb(x, y);
        Color::rgb(r, g, b)
    }

    pub fn x_byte(&self, x: usize, y: usize) -> u8 {
        self.read.set(true);
        self.fb.borrow().memory()[y * self.stride + x * self.bpp + 3]
    }

    /// The padding of each row is as it was.
    pub fn sentinels(&self) -> Result<(), String> {
        let fb = self.fb.borrow();
        for (y, row) in fb.memory().chunks(self.stride).enumerate() {
            let pixels = self.width * self.bpp;
            if let Some(i) = (pixels..self.stride).find(|&i| row[i] != sentinel(y, i)) {
                return Err(format!("byte {} of row {y}'s padding was written", i - pixels));
            }
        }
        Ok(())
    }

    /// Keep this surface, as it is now, as what the case judged.
    pub fn judge(&self) {
        if self.width > 0 && self.height > 0 {
            remember_frame(&canonical_pixels(self), self.width, self.height, self.reference.borrow().clone());
        }
    }

    /// The first pixel whose color is not `want(x, y)`, as a message.
    pub fn compare(&self, what: &str, want: impl Fn(usize, usize) -> Color) -> Result<(), String> {
        let all = || (0..self.height).flat_map(|y| (0..self.width).map(move |x| (x, y)));
        *self.reference.borrow_mut() = Some(all().flat_map(|(x, y)| {
            let c = want(x, y);
            [c.b, c.g, c.r, 255]
        }).collect());
        self.judge();
        for (x, y) in all() {
            let (got, want) = (self.color(x, y), want(x, y));
            if got != want {
                return Err(format!("{what}: pixel ({x},{y}) is {} where the contract gives {}", hex(got), hex(want)));
            }
        }
        self.sentinels()
    }
}

impl Drop for Guarded {
    /// A surface that a check has read is what the case judged, unless the case named one itself.
    fn drop(&mut self) {
        if !EXPLICIT_FRAME.load(Relaxed) && self.read.get() && self.width > 0 && self.height > 0 {
            let judged = (self.width, self.height, canonical_pixels(self), self.reference.borrow_mut().take());
            *LAST_JUDGED.lock().unwrap_or_else(|e| e.into_inner()) = Some(judged);
        }
    }
}

/// A surface's pixels as BGRX rows, with X 255.
pub(crate) fn canonical_pixels(g: &Guarded) -> Vec<u8> {
    let mut pixels = Vec::with_capacity(g.width * g.height * 4);
    for y in 0..g.height {
        for x in 0..g.width {
            let [r, green, b] = g.rgb(x, y);
            pixels.extend_from_slice(&[b, green, r, 255]);
        }
    }
    pixels
}

/// How many pixels are not `background`: that a drawing drew something.
pub(crate) fn drawn_pixels(g: &Guarded, background: Color) -> usize {
    (0..g.height).flat_map(|y| (0..g.width).map(move |x| (x, y))).filter(|&(x, y)| g.color(x, y) != background).count()
}
