//! Blits (docs/breengel.md section 5.8): a GPU region copy (`copy`), source-over of a
//! premultiplied source (`over`), of a straight-alpha source premultiplied once (`over_straight`),
//! and integer scaling (`copy_scaled`). A source is a surface or a texture; each blit clips
//! the destination rectangle in i64 and anchors the pipeline's origins at the visible box, so
//! the parameters stay small whatever the coordinates.

use bgl::{pipeline, DeclaredFixture};
use breengel_system::gpu::{self, abi};

use crate::device;
use crate::surface::{params, steps, Box64, Format, Rect, Surface, SurfaceError};

/// A resource a blit can sample.
pub trait Source {
    /// The resource handle.
    fn resource(&self) -> u64;
    fn width(&self) -> usize;
    fn height(&self) -> usize;
    fn format(&self) -> Format;
}

impl Source for Surface {
    fn format(&self) -> Format { Surface::format(self) }
    fn resource(&self) -> u64 {
        self.handle()
    }
    fn width(&self) -> usize {
        Surface::width(self)
    }
    fn height(&self) -> usize {
        Surface::height(self)
    }
}

/// How the bytes of pixels lie that a program gives. All end up premultiplied, blue first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    /// Premultiplied, as all pictures here are.
    Bgra,
    Rgba,
    /// Colors that are not multiplied by their alpha, as in a PNG file.
    BgraStraight,
    RgbaStraight,
    /// Opaque, with a fourth byte that means nothing.
    Bgrx,
    Rgbx,
    Bgr,
    Rgb,
}
impl Layout {
    pub const fn bytes(self) -> usize {
        match self { Layout::Bgr | Layout::Rgb => 3, _ => 4 }
    }
    /// The layout of an upload that the device takes as it is.
    fn direct(self) -> Option<u32> {
        use abi::upload_source as s;
        match self {
            Layout::Bgra => Some(s::B8G8R8A8),
            Layout::Rgba => Some(s::R8G8B8A8),
            Layout::Bgr => Some(s::B8G8R8),
            Layout::Rgb => Some(s::R8G8B8),
            _ => None,
        }
    }
    /// The others, one pixel at a time.
    fn pixel(self, p: [u8; 4]) -> [u8; 4] {
        let [b, g, r] = match self {
            Layout::RgbaStraight | Layout::Rgbx => [p[2], p[1], p[0]],
            _ => [p[0], p[1], p[2]],
        };
        if matches!(self, Layout::Bgrx | Layout::Rgbx) {
            return [b, g, r, 255];
        }
        let by = |v: u8| {
            let x = u32::from(v) * u32::from(p[3]) + 128;
            ((x + (x >> 8)) >> 8) as u8
        };
        [by(b), by(g), by(r), p[3]]
    }
}

/// A picture that the device holds: one that was decoded, a declared static table (docs/stream.md), or pixels that
/// the program made.
pub struct Texture {
    handle: u64,
    width: usize,
    height: usize,
    owner: u64,
    format: Format,
}

impl Texture {
    /// Upload only decoder-owned pixels through BGL's sanctioned image site.
    pub fn from_decoded(image: libimg::Decoded) -> Result<Texture, SurfaceError> {
        let texture=device::with(|d| bgl::Texture::from_decoded(&d.context, image)).map_err(SurfaceError::Device)?;
        let (handle,width,height)=texture.into_resource();
        Ok(Texture {handle,width:width as usize,height:height as usize,owner:device::pid(),format:Format::BGRA_PREMULTIPLIED})
    }

    /// A `width × height` texture holding `table`, whose rows are `width × layout.bpp` bytes
    /// in `layout` (straight or premultiplied as the blit that samples it expects).
    pub fn from_fixture(table: DeclaredFixture, width: usize, height: usize, layout: Format) -> Result<Texture, SurfaceError> {
        Surface::validate_layout(width, height, width * layout.bpp, layout)?;
        if table.len() != width * height * layout.bpp {
            return Err(SurfaceError::SizeOverflow);
        }
        let handle = gpu::texture_create(abi::format::B8G8R8A8, width as u32, height as u32).map_err(SurfaceError::Device)?;
        let texture = Texture { handle, width, height, owner: device::pid(), format: layout };
        let rect = [0, 0, width as u32, height as u32];
        let stride = (width * layout.bpp) as u32;
        device::with(|d| {
            bgl::fixture_upload(table, &d.context, handle, rect, stride, layout.upload_source())?;
            d.declared += (width * height * layout.bpp) as u64;
            Ok(())
        })
        .map_err(SurfaceError::Device)?;
        Ok(texture)
    }
}

impl Texture {
    /// A picture from pixels: `height` rows, `stride` bytes apart.
    pub fn from_pixels(width: usize, height: usize, pixels: &[u8], stride: usize, layout: Layout) -> Result<Texture, SurfaceError> {
        Surface::validate_layout(width, height, width.saturating_mul(4), Format::BGRA_PREMULTIPLIED)?;
        let handle = gpu::texture_create(abi::format::B8G8R8A8, width as u32, height as u32).map_err(SurfaceError::Device)?;
        let texture = Texture { handle, width, height, owner: device::pid(), format: Format::BGRA_PREMULTIPLIED };
        texture.replace(Rect { x: 0, y: 0, w: width as i32, h: height as i32 }, pixels, stride, layout)?;
        Ok(texture)
    }

    /// Write `pixels` over the part `rect` of this picture, which lies inside it. What was drawn from it before has
    /// what it held then.
    pub fn replace(&self, rect: Rect, pixels: &[u8], stride: usize, layout: Layout) -> Result<(), SurfaceError> {
        let at = |v: i32| usize::try_from(v).ok();
        let (Some(x), Some(y), Some(w), Some(h)) = (at(rect.x), at(rect.y), at(rect.w), at(rect.h)) else { return Err(SurfaceError::SizeOverflow) };
        if x + w > self.width || y + h > self.height {
            return Err(SurfaceError::SizeOverflow);
        }
        if w == 0 || h == 0 {
            return Ok(());
        }
        let row = w * layout.bytes();
        let needed = stride.checked_mul(h - 1).and_then(|n| n.checked_add(row)).ok_or(SurfaceError::SizeOverflow)?;
        if stride < row || pixels.len() < needed || stride > u32::MAX as usize {
            return Err(SurfaceError::SizeOverflow);
        }
        // What draws from it and was kept for later sees the old pixels.
        device::settle();
        let send = |y: usize, h: usize, bytes: &[u8], stride: usize, source: u32| device::with(|d| {
            let rect = [x, y, w, h].map(|v| v as u32);
            match gpu::uninterrupted(|| gpu::upload(d.context.handle(), self.handle, rect, bytes, stride as u32, source, abi::purpose::IMAGE).0) {
                0 => Ok(()),
                e => Err(e),
            }
        }).map_err(SurfaceError::Device);
        if let Some(source) = layout.direct() {
            return send(y, h, pixels, stride, source);
        }
        // A piece at a time, so that a large picture is not in memory twice.
        let rows = ((4 << 20) / (4 * w)).clamp(1, h);
        let mut piece = alloc::vec::Vec::new();
        piece.try_reserve_exact(4 * w * rows).map_err(|_| SurfaceError::Device(-abi::errno::ENOMEM))?;
        for first in (0..h).step_by(rows) {
            let count = rows.min(h - first);
            piece.clear();
            for line in pixels[first * stride..].chunks(stride).take(count) {
                piece.extend(line[..row].chunks_exact(4).flat_map(|p| layout.pixel([p[0], p[1], p[2], p[3]])));
            }
            send(y + first, count, &piece, 4 * w, abi::upload_source::B8G8R8A8)?;
        }
        Ok(())
    }
}

impl Source for Texture {
    fn format(&self) -> Format { self.format }
    fn resource(&self) -> u64 {
        self.handle
    }
    fn width(&self) -> usize {
        self.width
    }
    fn height(&self) -> usize {
        self.height
    }
}

impl Drop for Texture {
    fn drop(&mut self) {
        if self.owner == device::pid() {
            device::settle();
            gpu::resource_destroy(self.handle);
        }
    }
}

/// The visible destination box of `src` placed at `(x, y)`, scaled by `n`, and that box.
fn placed(dst: &Surface, src: &dyn Source, x: i32, y: i32, n: i64) -> (Box64, Box64) {
    let whole = Box64::wide(x as i64, y as i64, src.width() as i64 * n, src.height() as i64 * n);
    (whole, whole.intersect(&dst.clip_box()))
}

/// A sampling pipeline over `visible`: `origins` are its parameters, already anchored.
fn sampled(dst: &mut Surface, pipe: u32, texture: u64, visible: Box64, origins: &[i64], flags: u32) {
    dst.draw(pipe, flags, texture, steps(pipe), [(visible, params(origins))]);
}

/// Destination pixel `(x + i, y + j)` becomes source pixel `(i, j)`, converted by channel,
/// for each source pixel whose destination is visible: one `copy` instance.
pub fn blit(dst: &mut Surface, src: &dyn Source, x: i32, y: i32) {
    let (whole, v) = placed(dst, src, x, y, 1);
    if v.is_empty() {
        return;
    }
    let (sx, sy) = ((v.x0 - x as i64) as i32, (v.y0 - y as i64) as i32);
    let [x0, y0, _, _] = v.corners();
    let force_opaque = !(src.format().premultiplied && dst.format().premultiplied);
    sampled(dst, pipeline::COPY, src.resource(), v,
        &[(sx as i64) - x0 as i64, (sy as i64) - y0 as i64, i64::from(force_opaque)], 0);
    dst.mark(whole);
}

/// Source-over of a premultiplied BGRA source (section 2): one `over` instance.
pub fn blit_over(dst: &mut Surface, src: &dyn Source, x: i32, y: i32) {
    blend(dst, src, x, y, pipeline::OVER);
}

/// Source-over of a straight-alpha source, each pixel premultiplied once: one `over_straight`
/// instance.
pub fn blit_straight(dst: &mut Surface, src: &dyn Source, x: i32, y: i32) {
    blend(dst, src, x, y, pipeline::OVER_STRAIGHT);
}

fn over_flags(dst: &Surface, src: &dyn Source) -> u32 {
    (if src.format().premultiplied { 0 } else { gpu::abi::draw::SOURCE_OPAQUE }) | if dst.format().premultiplied { 0 } else { gpu::abi::draw::DESTINATION_OPAQUE }
}

fn blend(dst: &mut Surface, src: &dyn Source, x: i32, y: i32, pipe: u32) {
    let (whole, v) = placed(dst, src, x, y, 1);
    if v.is_empty() {
        return;
    }
    let flags = if pipe == pipeline::OVER { over_flags(dst, src) } else if dst.format().premultiplied { 0 } else { gpu::abi::draw::DESTINATION_OPAQUE };
    sampled(dst, pipe, src.resource(), v, &[v.x0, v.y0, v.x0 - x as i64, v.y0 - y as i64], flags);
    dst.mark(whole);
}

/// Source pixel `(i, j)` fills the `n × n` square at `(x + i·n, y + j·n)`, `n ≥ 1`.
/// A `copy_scaled` origin moves by whole source pixels to the visible box's first
/// covered pixel.
pub fn blit_scaled(dst: &mut Surface, src: &dyn Source, x: i32, y: i32, n: i32) {
    if n < 1 {
        return;
    }
    let n64 = n as i64;
    let (whole, v) = placed(dst, src, x, y, n64);
    if v.is_empty() {
        return;
    }
    let flags = if src.format().premultiplied && dst.format().premultiplied { 0 } else { gpu::abi::draw::SOURCE_OPAQUE };
    let (kx, ky) = ((v.x0 - x as i64) / n64, (v.y0 - y as i64) / n64);
    let (ox, oy) = (x as i64 + kx * n64, y as i64 + ky * n64);
    sampled(dst, pipeline::COPY_SCALED, src.resource(), v, &[ox, oy, kx, ky, n64], flags);
    dst.mark(whole);
}

/// The part `from` of the source fills the rectangle `to`, whatever the two sizes are: a larger one repeats pixels,
/// and one that is smaller both ways has the mean of those that fall on each of its own, which is opaque. Which these are
/// depends on the two rectangles alone and not on the clip, so a part that is drawn again meets what is round it.
pub fn blit_stretched(dst: &mut Surface, src: &dyn Source, to: Rect, from: Rect) {
    if to.w < 1 || to.h < 1 || from.w < 1 || from.h < 1 {
        return;
    }
    // The box filter writes no alpha, so a plain copy, which a transparent source may need, is not its work.
    let shrinks = from.w >= to.w && from.h >= to.h && (from.w, from.h) != (to.w, to.h);
    let whole = Box64::of(to.x, to.y, to.w, to.h);
    let v = whole.intersect(&dst.clip_box());
    if v.is_empty() {
        return;
    }
    let shrinking = |texel| abi::draw::box_steps([from.w, from.h, to.w, to.h].map(|side| side as u32), texel);
    let (pipe, cost) = if shrinks {
        (pipeline::BOX_FILTER, shrinking(steps(pipeline::BOX_FILTER)))
    } else {
        (pipeline::NEAREST_SCALED, steps(pipeline::NEAREST_SCALED))
    };
    // A device gives up on a pixel that is the mean of too many (docs/stream.md): that is shrunk twice, each time by
    // at most 128, which takes a picture as large as there is to one pixel.
    if shrinks && abi::draw::steps(pipe).is_some_and(|texel| shrinking(texel) > abi::limits::PIXEL) {
        let once = |from: i32, to: i32| (to as i64 * 128).min(from as i64) as i32;
        let between = Rect { x: 0, y: 0, w: once(from.w, to.w), h: once(from.h, to.h) };
        let small = Surface::storage(between.w as usize, between.h as usize, Format::BGRX).map_err(|e| match e {
            SurfaceError::Device(e) => e,
            _ => -abi::errno::EINVAL,
        }).and_then(|mut small| {
            small.batch(|small| blit_stretched(small, src, between, from));
            // A second pass over pixels that the first one did not draw would show something else as the picture.
            small.wait().map(|()| small)
        });
        match small {
            Ok(small) => blit_stretched(dst, &small, to, between),
            Err(e) => dst.fail(e),
        }
        return;
    }
    let flags = if src.format().premultiplied && dst.format().premultiplied { 0 } else { gpu::abi::draw::SOURCE_OPAQUE };
    let origins = [to.x, to.y, to.w, to.h, from.x, from.y, from.w, from.h].map(i64::from);
    dst.draw(pipe, flags, src.resource(), cost, [(v, params(&origins))]);
    dst.mark(whole);
}

/// Copy parts of `src`: each rectangle takes the pixels from the source place beside it on, each of
/// them an `n × n` square. They share a draw as far as its work allows, so a shape of many rows
/// filled from one picture costs little more than a rectangle. A part leaves out what the
/// source does not have.
pub fn blit_parts(dst: &mut Surface, src: &dyn Source, parts: &[(Rect, (i32, i32))], n: i32) {
    if n < 1 {
        return;
    }
    let premultiplied = src.format().premultiplied && dst.format().premultiplied;
    let (pipe, flags) = if n == 1 { (pipeline::COPY, 0) } else { (pipeline::COPY_SCALED, if premultiplied { 0 } else { gpu::abi::draw::SOURCE_OPAQUE }) };
    sample_parts(dst, src, parts, n, pipe, flags, |[x, y], [ox, oy], [sx, sy]| {
        if n == 1 { [sx - x, sy - y, i64::from(!premultiplied), 0, 0] } else { [ox, oy, sx, sy, n as i64] }
    });
}

/// Source-over of parts of a premultiplied source, each as `blit_parts` takes it, in their order:
/// where two of them meet the later one lies over the earlier.
pub fn blit_over_parts(dst: &mut Surface, src: &dyn Source, parts: &[(Rect, (i32, i32))]) {
    let flags = over_flags(dst, src);
    sample_parts(dst, src, parts, 1, pipeline::OVER, flags, |_, [ox, oy], [sx, sy]| [ox, oy, sx, sy, 0]);
}

/// Draw parts of `src` with one pipeline. `values` makes an instance's parameters from the place of
/// its rectangle, the first pixel it draws, and the source's pixel there.
fn sample_parts(dst: &mut Surface, src: &dyn Source, parts: &[(Rect, (i32, i32))], n: i32, pipe: u32, flags: u32,
                values: impl Fn([i64; 2], [i64; 2], [i64; 2]) -> [i64; 5]) {
    let (n, clip) = (n as i64, dst.clip_box());
    let mut whole = Box64::EMPTY;
    let visible: alloc::vec::Vec<_> = parts.iter().filter_map(|&(r, (sx, sy))| {
        let (x, y, sx, sy) = (r.x as i64, r.y as i64, sx as i64, sy as i64);
        // What the source has, on the destination.
        let there = Box64 { x0: x - sx * n, y0: y - sy * n, x1: x + (src.width() as i64 - sx) * n, y1: y + (src.height() as i64 - sy) * n };
        let v = Box64::of(r.x, r.y, r.w, r.h).intersect(&there).intersect(&clip);
        if v.is_empty() {
            return None;
        }
        whole = if whole.is_empty() { v } else { whole.union(&v) };
        let (kx, ky) = ((v.x0 - x) / n, (v.y0 - y) / n);
        Some((v, params(&values([x, y], [x + kx * n, y + ky * n], [sx + kx, sy + ky]))))
    }).collect();
    dst.draw(pipe, flags, src.resource(), steps(pipe), visible);
    dst.mark(whole);
}
