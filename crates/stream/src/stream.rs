//! The stream of commands that a submission carries, and its validator.
//!
//! A stream is a sequence of 32-bit words. Each command starts with two words, its [`cmd`] code and its
//! length in words counting both. Its index is its place among the commands, from 0. `docs/stream.md` has
//! the layouts.
//!
//! [`walk`] reads a whole stream before anything of it is drawn: it finds the resources through the
//! caller's [`Resolver`], clips rectangles to their targets, adds up draws, instances, buffer bytes, and
//! work against [`super::limits`], and returns the first refusal with its command's index. What it finds
//! good it tells to a [`Sink`], which a device's translator is: one pass both checks and translates, and a
//! refusal drops what the sink has collected. Each limit is looked at before the sink hears of what would
//! pass it, so that a refused stream costs no more than a good one.
//!
//! A stream may come from a stranger. Nobody may change its words or its buffers while it is walked: a caller
//! that shares them with another process copies them first.

#[cfg(feature = "alloc")]
use super::blend::Group;
use super::{limits, pipeline};

/// Command codes.
pub mod cmd {
    /// `[BEGIN, 4, target_lo, target_hi]`: later commands draw into this target.
    pub const BEGIN: u32 = 1;
    /// `[CLEAR, 3, color]`: every pixel of the current target becomes `color`.
    pub const CLEAR: u32 = 2;
    /// `[DRAW, 5 + 4n, pipeline, color, n, (x0, y0, x1, y1) * n]`: `n` half-open
    /// rectangles of signed 32-bit coordinates.
    pub const DRAW: u32 = 3;
    /// `[DRAW_BUFFER, 8, pipeline, color, buffer_lo, buffer_hi, offset, n]`: `n`
    /// rectangles read from a buffer at a byte offset (16 bytes each, as in `DRAW`).
    pub const DRAW_BUFFER: u32 = 4;
    /// `[COPY, 12, source_lo, source_hi, sx, sy, w, h, destination_lo, destination_hi, dx,
    /// dy]`: a region copy of the source rectangle to the destination point, unsigned.
    pub const COPY: u32 = 5;
    /// `[DRAW_SAMPLED, 6 + 6n, pipeline, texture_lo, texture_hi, n, (x0, y0, x1, y1, sx,
    /// sy) * n]`: `n` half-open rectangles of the current target drawn from the texture,
    /// pixel `(x, y)` reading texel `(sx + x - x0, sy + y - y0)`; signed 32-bit.
    pub const DRAW_SAMPLED: u32 = 6;
    /// Set the half-open drawing scissor; BEGIN restores the target bounds.
    pub const SCISSOR: u32 = 8;
}

/// Why a stream was refused (`Submit::error`).
pub mod error {
    pub const NONE: u32 = 0;
    /// A command's length runs past the stream's end or is shorter than its layout.
    pub const TRUNCATED: u32 = 1;
    pub const UNKNOWN_COMMAND: u32 = 2;
    /// A drawing command other than `COPY` before any `BEGIN`.
    pub const NO_TARGET: u32 = 3;
    /// A handle that names nothing this process owns.
    pub const BAD_HANDLE: u32 = 4;
    /// A pipeline that is not in the catalog or not built yet.
    pub const BAD_PIPELINE: u32 = 5;
    /// A rectangle with `x1 < x0` or `y1 < y0`.
    pub const BAD_RECT: u32 = 6;
    /// A command whose length disagrees with its rectangle count.
    pub const BAD_LENGTH: u32 = 7;
    /// A buffer range outside the buffer, or not 16-byte aligned.
    pub const BAD_RANGE: u32 = 8;
    pub const DRAW_LIMIT: u32 = 9;
    pub const INSTANCE_LIMIT: u32 = 10;
    pub const BUFFER_LIMIT: u32 = 11;
    /// The work estimate passed its cap (EDQUOT).
    pub const WORK_LIMIT: u32 = 12;
    /// The stream is longer than `limits::STREAM_BYTES`, empty, or not whole words.
    pub const STREAM_LENGTH: u32 = 13;
    /// A command that samples a target or texture the device left invalid: a `COPY` source or a `DRAW_SAMPLED` texture. Drawing into an
    /// invalid target is allowed.
    pub const INVALID_TARGET: u32 = 14;
    /// A `COPY` between resources of different formats.
    pub const FORMAT_MISMATCH: u32 = 15;
    /// A sampling pipeline in `DRAW` or `DRAW_BUFFER`, or another pipeline in
    /// `DRAW_SAMPLED`.
    pub const WRONG_COMMAND: u32 = 16;
    /// A `DRAW_SAMPLED` whose texture is the target it draws into.
    pub const SAMPLES_TARGET: u32 = 17;
    pub const FILTERED_SAMPLER: u32 = 19;
    /// Fallible validation scratch allocation failed (ENOMEM).
    pub const NO_MEMORY: u32 = 22;
    /// A source rectangle that is not inside its texture.
    pub const SOURCE_RECT: u32 = 23;
}

/// The words of a stream.
pub trait Words {
    fn len(&self) -> usize;
    fn word(&self, index: usize) -> u32;
}

impl Words for [u32] {
    fn len(&self) -> usize {
        <[u32]>::len(self)
    }
    fn word(&self, index: usize) -> u32 {
        self[index]
    }
}

/// A target as the validator needs it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TargetInfo {
    pub width: u32,
    pub height: u32,
    /// The device left it invalid: it may be drawn into, and sampling it is refused
    /// until a whole write completes OK.
    pub invalid: bool,
    /// Its BGL format.
    pub format: u32,
}

/// A target or texture a command reads from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SourceInfo {
    pub width: u32,
    pub height: u32,
    pub format: u32,
    /// The device left it invalid, so it may not be sampled.
    pub invalid: bool,
}

/// The submitting process's resources, as the validator sees them.
pub trait Resolver {
    /// The target `handle` names, if the process owns one by that handle.
    fn target(&self, handle: u64) -> Option<TargetInfo>;
    /// The target or texture `handle` names, if the process owns one by that handle.
    fn source(&self, handle: u64) -> Option<SourceInfo>;
    /// The size of the buffer `handle` names, if the process owns one by that handle.
    fn buffer_size(&self, handle: u64) -> Option<u64>;
    /// The rectangle at byte `offset` of a buffer the resolver already named, read from
    /// the submission's one copy of that range, taken before validation.
    fn buffer_rect(&self, handle: u64, offset: u64) -> [i32; 4];
    fn buffer_word(&self, handle: u64, offset: u64) -> u32 {
        self.buffer_rect(handle, offset & !15)[((offset & 15) / 4) as usize] as u32
    }
}

/// What a valid stream will do, for the counters and the translator.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Plan {
    pub commands: u32,
    pub draws: u64,
    pub instances: u64,
    /// Pixels written, after clipping.
    pub area: u64,
    /// Rectangles that keep pixels after clipping: the ones the device draws.
    pub drawn: u64,
    /// Copies that keep pixels after clipping, which some devices draw too.
    pub copied: u64,
    /// The times that a blended draw needs a copy of the target, made once for it and the ones after it that share it
    /// ([`super::blend`]).
    pub shared: u64,
    /// The largest copy that goes through a scratch texture, per target format
    /// (B8G8R8A8, R8G8B8A8): width and height, 0 when no copy in that format is staged.
    pub scratch: [[u32; 2]; 2],
    /// Fragment-steps (`draw::steps`).
    pub estimate: u64,
    /// The steps of commands, instances, and passes (`limits::COMMAND` and the two after it).
    pub overhead: u64,
    /// Bytes of the distinct buffers the stream names.
    pub buffer_bytes: u64,
    /// Largest snapshotted parameter buffer encoded as a device data texture.
    pub data_bytes: u32,
}

/// A refusal: the command's index and its [`error`] code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Refusal {
    pub index: u32,
    pub error: u32,
}

impl Refusal {
    /// Whether the refusal is the work cap's (EDQUOT) rather than EINVAL.
    pub fn is_work_limit(&self) -> bool {
        self.error == error::WORK_LIMIT
    }
}

const MAX_NAMED_BUFFERS: usize = limits::BUFFERS;

/// A rectangle clipped to a `width` x `height` target, or `None` when nothing remains.
pub fn clip(rect: [i32; 4], width: u32, height: u32) -> Option<[u32; 4]> {
    let [x0, y0, x1, y1] = rect;
    let cx0 = (x0 as i64).clamp(0, width as i64);
    let cy0 = (y0 as i64).clamp(0, height as i64);
    let cx1 = (x1 as i64).clamp(0, width as i64);
    let cy1 = (y1 as i64).clamp(0, height as i64);
    if cx1 <= cx0 || cy1 <= cy0 {
        return None;
    }
    Some([cx0 as u32, cy0 as u32, cx1 as u32, cy1 as u32])
}

/// A `COPY`'s rectangle `[sx, sx + w) x [sy, sy + h)`, which is inside its source, after clipping at
/// `(dx, dy)` to a `destination` of that size. Returns `(sx, sy, w, h, dx, dy)`, or no rectangle when the
/// clipped one is empty.
pub fn copy_clip(r: [u32; 6], destination: [u32; 2]) -> Option<[u32; 6]> {
    let [sx, sy, w, h, dx, dy] = r.map(|v| v as u64);
    let (dw, dh) = (destination[0] as u64, destination[1] as u64);
    if dx >= dw || dy >= dh {
        return None;
    }
    let w = w.min(dw - dx);
    let h = h.min(dh - dy);
    if w == 0 || h == 0 {
        return None;
    }
    Some([sx as u32, sy as u32, w as u32, h as u32, dx as u32, dy as u32])
}

/// Whether a copy within one resource reads pixels it also writes.
pub fn copy_overlaps(c: [u32; 6]) -> bool {
    let [sx, sy, w, h, dx, dy] = c;
    sx < dx + w && dx < sx + w && sy < dy + h && dy < sy + h
}

fn handle_at(words: &(impl Words + ?Sized), at: usize) -> u64 {
    words.word(at) as u64 | (words.word(at + 1) as u64) << 32
}

/// Fallibly allocated open-addressed set of immutable coverage tables.
#[cfg(feature = "alloc")]
#[derive(Default)]
struct CoverageTables {
    slots: alloc::vec::Vec<Option<[u64; 3]>>,
    len: usize,
}
#[cfg(feature = "alloc")]
impl CoverageTables {
    fn hash(key: [u64; 3]) -> usize {
        let mut h = 0x9e3779b97f4a7c15u64;
        for v in key { h = (h ^ v).wrapping_mul(0xbf58476d1ce4e5b9); h ^= h >> 31; }
        h as usize
    }
    fn insert(&mut self, key: [u64; 3]) -> Result<bool, alloc::collections::TryReserveError> {
        if self.slots.is_empty() || self.len * 2 >= self.slots.len() {
            let size = (self.slots.len() * 2).max(16);
            let mut slots = alloc::vec::Vec::new();
            slots.try_reserve_exact(size)?;
            slots.resize(size, None);
            for k in self.slots.iter().flatten() {
                let mut i = Self::hash(*k) & (size-1);
                while slots[i].is_some() { i = (i+1) & (size-1); }
                slots[i] = Some(*k);
            }
            self.slots = slots;
        }
        let mut i = Self::hash(key) & (self.slots.len()-1);
        while let Some(k) = self.slots[i] {
            if k == key { return Ok(false); }
            i = (i+1) & (self.slots.len()-1);
        }
        self.slots[i] = Some(key);
        self.len += 1;
        Ok(true)
    }
}

/// What a good stream draws, command by command. Rectangles are clipped and never empty.
pub trait Sink {
    /// Whether it listens at all. A check alone does not read a word again for it.
    const LISTENS: bool = true;
    /// The steps of work, beyond a command's own price, that the next clear, draw, or copy is counted with.
    fn costs(&mut self, _steps: u64) {}
    /// Clips that hold from here on, until the next target or the next clips: 20 words each (`paint::block::SHAPE`).
    fn clips(&mut self, _shapes: &[u32]) {}
    /// Draw `rect` by a `PAINT` command. Its block is the same for all its rectangles.
    fn paint(&mut self, _source: u32, _flags: u32, _texture: u64, _block: &[u32], _rect: [u32; 4]) {}
    /// The target of what follows.
    fn target(&mut self, _target: u64) {}
    /// Fill `rect` of the target, or all of it.
    fn clear(&mut self, _color: u32, _rect: Option<[u32; 4]>) {}
    /// Draw `rect` with a pipeline of the catalog. `texture` and `buffer` are 0 where it has none.
    fn draw(&mut self, _pipeline: u32, _color: u32, _texture: u64, _buffer: u64, _rect: [u32; 4], _params: &[u32; 16]) {}
    /// Copy `[sx, sy, w, h, dx, dy]` from a target or a texture to a target. `staged` says that it
    /// writes pixels that it also reads.
    fn copy(&mut self, _source: u64, _destination: u64, _rect: [u32; 6], _staged: bool) {}
}
impl Sink for () {
    const LISTENS: bool = false;
}

/// How a device blends draws that lie over each other.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Blending {
    /// It reads the target as it was before the draw: the rectangles of one blended draw may not overlap.
    Apart,
    /// It blends in the order of the rectangles.
    InOrder,
}

/// What the contract of one system has otherwise, or besides. `()` has nothing of the kind.
pub trait Rules {
    /// Steps of work in one pixel of one instance, by the numbers of [`super::draw::steps`].
    const PIXEL: u64 = limits::PIXEL;
    /// What [`super::draw::steps`] says, or more, where the system's device takes longer for a pipeline.
    fn steps(pipe: u32) -> Option<u64> {
        super::draw::steps(pipe)
    }
    /// What a rectangle counts beside that for each texel (`BOX_FILTER`) or crossing (`COVERAGE_SPANS`) of the pixel of it
    /// that has the most: a device comes to them one after another, however little else it has to do.
    fn depth(_pipe: u32) -> u64 {
        0
    }
    /// The pipelines of the catalog that the system has are those below this number.
    const PIPELINES: u32 = pipeline::COUNT;
    /// Whether the system takes `PAINT` and `CLIP` ([`super::paint`]). One that does not say so refuses them.
    const PAINTS: bool = false;
    /// A pipeline that only a command of the system's own draws with.
    const OWN_PIPELINE: Option<u32> = None;
    /// Check a command that is not in this module, whose words `word` reads, and return the rectangle that it draws
    /// and the steps of one pixel of it.
    fn command(_code: u32, _length: usize, _has_target: bool, _word: &dyn Fn(usize) -> u32) -> Result<([i32; 4], u64), u32> {
        Err(error::UNKNOWN_COMMAND)
    }
}
impl Rules for () {
    const PAINTS: bool = true;
}

/// Walk `words` and return its plan, or the first refusal.
#[cfg(feature = "alloc")]
pub fn validate(words: &(impl Words + ?Sized), resolver: &impl Resolver) -> Result<Plan, Refusal> {
    walk(words, resolver, Blending::Apart, &mut ())
}

/// Check `words`, and tell `sink` what they draw.
#[cfg(feature = "alloc")]
pub fn walk(words: &(impl Words + ?Sized), resolver: &impl Resolver, blending: Blending, sink: &mut impl Sink) -> Result<Plan, Refusal> {
    walk_by::<()>(words, resolver, blending, sink)
}

/// As [`walk`], by the rules of a system.
#[cfg(feature = "alloc")]
pub fn walk_by<S: Rules>(words: &(impl Words + ?Sized), resolver: &impl Resolver, blending: Blending, sink: &mut impl Sink) -> Result<Plan, Refusal> {
    // A system's limit is in the steps of this crate. One that was written for other prices does not build.
    const { assert!(S::PIXEL <= limits::PIXEL) };
    let mut plan = Plan::default();
    match each::<S, _>(words, resolver, blending, sink, &mut plan) {
        Ok(()) => Ok(plan),
        Err(error) => Err(Refusal { index: plan.commands, error }),
    }
}

impl Plan {
    /// Every step that the stream is counted with.
    pub fn work(&self) -> u64 {
        self.estimate.saturating_add(self.overhead)
    }
    fn within(&self) -> Result<(), u32> {
        if self.work() > limits::WORK { Err(error::WORK_LIMIT) } else { Ok(()) }
    }
    /// Count steps that are not a pixel's.
    fn price(&mut self, steps: u64) -> Result<(), u32> {
        self.overhead = self.overhead.saturating_add(steps);
        self.within()
    }
    fn pixels(&mut self, steps: u64) -> Result<(), u32> {
        self.estimate = self.estimate.saturating_add(steps);
        self.within()
    }
    /// Count one draw with its instances, before any of them is read.
    fn draw(&mut self, instances: usize) -> Result<(), u32> {
        self.draws += 1;
        if self.draws > limits::DRAWS {
            return Err(error::DRAW_LIMIT);
        }
        self.instances += instances as u64;
        if self.instances > limits::INSTANCES {
            return Err(error::INSTANCE_LIMIT);
        }
        self.price(limits::INSTANCE * instances as u64)
    }
    /// Count the boxes that `rect` names, clipped to `bounds`, with `weight` steps a pixel, and tell `hit` each one
    /// that keeps pixels: its number, as it was named, clipped, and the steps of a pass that began with it. Frames
    /// have thousands of them, so what is the same for all is worked out once.
    #[inline(always)]
    fn boxes(&mut self, count: usize, weight: u64, bounds: Option<[u32; 4]>, at_it: &mut bool, rect: impl Fn(usize) -> Result<[i32; 4], u32>, mut hit: impl FnMut(usize, [i32; 4], [u32; 4], u64)) -> Result<(), u32> {
        let bounds = bounds.unwrap_or_default().map(|v| v as i32);
        let room = |plan: &Plan| (limits::WORK - plan.work()) / weight;
        let (mut most, mut pixels, mut drawn) = (room(self), 0, 0);
        for n in 0..count {
            let r = rect(n)?;
            if r[2] < r[0] || r[3] < r[1] {
                return Err(error::BAD_RECT);
            }
            let (x0, y0) = (r[0].max(bounds[0]), r[1].max(bounds[1]));
            let (x1, y1) = (r[2].min(bounds[2]), r[3].min(bounds[3]));
            if x1 <= x0 || y1 <= y0 {
                continue;
            }
            let mut pass = 0;
            if !*at_it {
                pass = self.begin(at_it)?;
                most = room(self);
            }
            pixels += (x1 - x0) as u64 * (y1 - y0) as u64;
            if pixels > most {
                return Err(error::WORK_LIMIT);
            }
            drawn += 1;
            hit(n, r, [x0 as u32, y0 as u32, x1 as u32, y1 as u32], pass);
        }
        self.estimate += pixels * weight;
        self.area += pixels;
        self.drawn += drawn;
        Ok(())
    }
    /// Count the copy of the target that a blended command reads, whose boxes lie in `u`. `was_at_it` says whether the
    /// device was at the target before the command.
    #[cfg(feature = "alloc")]
    fn copy_for(&mut self, group: &mut Group, u: [u32; 4], format: u32, was_at_it: bool) -> Result<(), u32> {
        let slot = &mut self.scratch[usize::from(format == super::format::R8G8B8A8)];
        // Preserve pixel coordinates in the destination view.
        *slot = [slot[0].max(u[2]), slot[1].max(u[3])];
        let copied = match group.blended(u) {
            Some(copied) => copied,
            None => {
                self.shared += 1;
                // The device ends its pass for the copy, and begins on the target again.
                if was_at_it { self.price(limits::PASS)?; }
                group.begin(u)
            }
        };
        self.pixels(copied)
    }
    /// Count that the device begins on a target, if it is not at it. Returns the steps of that.
    fn begin(&mut self, at_it: &mut bool) -> Result<u64, u32> {
        if core::mem::replace(at_it, true) {
            return Ok(0);
        }
        self.price(limits::PASS)?;
        Ok(limits::PASS)
    }
}

/// The distinct buffers of a stream.
struct Named {
    handles: [u64; MAX_NAMED_BUFFERS],
    count: usize,
}
impl Named {
    fn add(&mut self, plan: &mut Plan, buffer: u64, size: u64) -> Result<(), u32> {
        if self.handles[..self.count].contains(&buffer) {
            return Ok(());
        }
        if self.count == MAX_NAMED_BUFFERS {
            return Err(error::BUFFER_LIMIT);
        }
        self.handles[self.count] = buffer;
        self.count += 1;
        plan.buffer_bytes = plan.buffer_bytes.saturating_add(size);
        if plan.buffer_bytes > limits::BUFFER_BYTES { Err(error::BUFFER_LIMIT) } else { Ok(()) }
    }
}

fn area([x0, y0, x1, y1]: [u32; 4]) -> u64 {
    (x1 - x0) as u64 * (y1 - y0) as u64
}

/// Copy `count` words from `at` on into `out`.
#[cfg(feature = "alloc")]
fn read(words: &(impl Words + ?Sized), at: usize, count: usize, out: &mut alloc::vec::Vec<u32>) -> Result<(), u32> {
    out.clear();
    out.try_reserve(count).map_err(|_| error::NO_MEMORY)?;
    out.extend((at..at + count).map(|i| words.word(i)));
    Ok(())
}

/// The walk itself. On a refusal, `plan.commands` is the index of the command.
#[cfg(feature = "alloc")]
fn each<S: Rules, K: Sink>(words: &(impl Words + ?Sized), resolver: &impl Resolver, blending: Blending, sink: &mut K, plan: &mut Plan) -> Result<(), u32> {
    let total = words.len();
    if total == 0 || total as u64 * 4 > limits::STREAM_BYTES {
        return Err(error::STREAM_LENGTH);
    }
    let mut coverage_tables = CoverageTables::default();
    let mut target: Option<TargetInfo> = None;
    let mut target_handle = 0u64;
    let mut scissor = None;
    // The clips that hold, and what each pixel pays for them.
    let mut clips = 0u64;
    let mut block = alloc::vec::Vec::new();
    // Whether the device is at the target: it went there, and no copy or other target came since.
    let mut at_it = false;
    // The draws that share a copy of the target for what they blend with.
    let mut group = Group::new();
    // The boxes of one blended draw.
    let mut apart = super::draw::Apart::default();
    let mut named = Named { handles: [0; MAX_NAMED_BUFFERS], count: 0 };
    let mut data_buffers = [(0u64, 0u32); MAX_NAMED_BUFFERS];
    let mut data_count = 0usize;
    // The bytes of the distinct coverage tables named in each data buffer: together at most
    // its data_bytes, so tables cannot reread the snapshot.
    let mut table_bytes = [0u64; MAX_NAMED_BUFFERS];
    let mut at = 0usize;
    while at < total {
        if total - at < 2 {
            return Err(error::TRUNCATED);
        }
        let code = words.word(at);
        let len = words.word(at + 1) as usize;
        if len < 2 || len > total - at {
            return Err(error::TRUNCATED);
        }
        plan.price(limits::COMMAND)?;
        match code {
            super::draw::COMMAND => {
                use super::draw as d;
                if len < d::HEADER { return Err(error::BAD_LENGTH); }
                let t = target.ok_or(error::NO_TARGET)?;
                let pipe = words.word(at + 2);
                if pipe & 0x8000_0000 != 0 { return Err(error::FILTERED_SAMPLER); }
                let listed = d::steps(pipe).filter(|_| pipe < S::PIPELINES).ok_or(error::BAD_PIPELINE)?;
                let weight = S::steps(pipe).unwrap_or(listed);
                let color = words.word(at + 3);
                let texture = handle_at(words, at + 4);
                let buffer = handle_at(words, at + 6);
                let bytes = words.word(at + 8);
                let count = words.word(at + 9) as usize;
                if len as u64 != d::HEADER as u64 + d::INSTANCE as u64 * count as u64 { return Err(error::BAD_LENGTH); }
                plan.draw(count)?;
                let source = if d::sampled(pipe) {
                    let s = resolver.source(texture).ok_or(error::BAD_HANDLE)?;
                    if texture == target_handle { return Err(error::SAMPLES_TARGET); }
                    if s.invalid { return Err(error::INVALID_TARGET); }
                    Some(s)
                } else {
                    if texture != 0 { return Err(d::PARAMETERS); }
                    None
                };
                // The data buffer's slot, for a coverage_spans draw.
                let data_slot = if pipe == pipeline::COVERAGE_SPANS {
                    let size = resolver.buffer_size(buffer).ok_or(error::BAD_HANDLE)?;
                    if bytes == 0 || bytes % 4 != 0 || bytes as u64 > size { return Err(error::BAD_RANGE); }
                    named.add(plan, buffer, size)?;
                    let i = if let Some(i) = data_buffers[..data_count].iter().position(|&(h,_)| h == buffer) { i }
                        else { let i = data_count; data_count += 1; data_buffers[i].0 = buffer; i };
                    let previous = data_buffers[i].1;
                    data_buffers[i].1 = previous.max(bytes);
                    plan.data_bytes += data_buffers[i].1 - previous;
                    i
                } else if buffer != 0 || bytes != 0 { return Err(d::PARAMETERS); } else { 0 };
                // Every box of the draw that keeps pixels, in one.
                let mut union: Option<[u32; 4]> = None;
                let was_at_it = at_it;
                let blends = d::blended(pipe);
                let grouped = blends || group.is_open();
                apart.clear();
                for n in 0..count {
                    let base = at + d::HEADER + d::INSTANCE * n;
                    let rect = core::array::from_fn(|k| words.word(base + k) as i32);
                    let a: [u32; 16] = core::array::from_fn(|k| words.word(base + 4 + k));
                    if rect[2] < rect[0] || rect[3] < rect[1] { return Err(error::BAD_RECT); }
                    if !d::valid(pipe, &a, source) { return Err(d::PARAMETERS); }
                    if source.is_some_and(|s| !d::inside(pipe, rect, &a, s)) { return Err(error::SOURCE_RECT); }
                    if pipe == pipeline::COVERAGE_SPANS {
                        let start = a[4] as u64;
                        let rows = 8 * a[3] as u64;
                        if start + 4*(rows+1) > bytes as u64 { return Err(error::BAD_RANGE); }
                        let read = |i| resolver.buffer_word(buffer, start + 4*i);
                        let end = read(rows) as u64;
                        if start + 4*(rows+1) + 8*end > bytes as u64 { return Err(error::BAD_RANGE); }
                        if coverage_tables.insert([buffer, a[4] as u64, a[3] as u64]).map_err(|_| error::NO_MEMORY)? {
                            if read(0) != 0 { return Err(error::BAD_RANGE); }
                            table_bytes[data_slot] += 4*(rows+1) + 8*end;
                            if table_bytes[data_slot] > data_buffers[data_slot].1 as u64 { return Err(error::BAD_RANGE); }
                            for row in 0..rows {
                                let (lo, hi) = (read(row), read(row+1));
                                if lo > hi || hi as u64 > end { return Err(d::PARAMETERS); }
                                let mut previous = None;
                                for j in lo..hi {
                                    let offset = start + 4*(rows+1) + 8*j as u64;
                                    let x = resolver.buffer_word(buffer, offset);
                                    let winding = resolver.buffer_word(buffer, offset+4);
                                    if x & 0x7f800000 == 0x7f800000 || !matches!(winding, 1 | u32::MAX) { return Err(d::PARAMETERS); }
                                    let ordered = if x & 0x7fffffff == 0 { 0x80000000 } else if x >> 31 != 0 { !x } else { x ^ 0x80000000 };
                                    if previous.is_some_and(|p| p > ordered) { return Err(d::PARAMETERS); }
                                    previous = Some(ordered);
                                }
                            }
                        }
                    }
                    let Some(r) = d::clip(pipe, d::Instance { rect, params: a }, t.width, t.height, scissor) else { continue };
                    if grouped {
                        union = Some(match union { None => r, Some(u) => [u[0].min(r[0]),u[1].min(r[1]),u[2].max(r[2]),u[3].max(r[3])] });
                    }
                    let steps = if pipe == pipeline::COVERAGE_SPANS {
                        let (mut steps, mut most) = (0u64, 0);
                        for y in r[1]..r[3] {
                            // The clip is inside the glyph's box.
                            let row = a[4] as u64 + (y as i64 - a[1] as i32 as i64) as u64 * 32;
                            let crossings = (resolver.buffer_word(buffer, row + 32) - resolver.buffer_word(buffer, row)) as u64;
                            if (1 + crossings) * listed > S::PIXEL { return Err(error::WORK_LIMIT); }
                            steps = steps.saturating_add((1 + crossings) * weight * (r[2]-r[0]) as u64);
                            most = most.max(crossings);
                        }
                        steps.saturating_add(most * S::depth(pipe))
                    } else if pipe == pipeline::BOX_FILTER {
                        let sides = [a[6], a[7], a[2], a[3]];
                        if d::box_steps(sides, listed) > S::PIXEL { return Err(error::WORK_LIMIT); }
                        area(r).saturating_mul(d::box_steps(sides, weight)).saturating_add(d::box_steps(sides, S::depth(pipe)))
                    } else { area(r) * weight };
                    let steps = steps.saturating_add(area(r) * clips);
                    let pass = plan.begin(&mut at_it)?;
                    plan.pixels(steps)?;
                    plan.area += area(r);
                    plan.drawn += 1;
                    if blends && blending == Blending::Apart {
                        apart.push(r).map_err(|_| error::NO_MEMORY)?;
                    }
                    sink.costs(pass + steps);
                    sink.draw(pipe, color, texture, buffer, r, &a);
                }
                if !d::disjoint(apart.boxes()).map_err(|_| error::NO_MEMORY)? { return Err(d::OVERLAP); }
                if let Some(u) = union.filter(|_| !blends) {
                    group.plain(u);
                } else if let Some(u) = union {
                    plan.copy_for(&mut group, u, t.format, was_at_it)?;
                }
            }
            cmd::BEGIN => {
                if len != 4 {
                    return Err(error::BAD_LENGTH);
                }
                let handle = handle_at(words, at + 2);
                target = Some(resolver.target(handle).ok_or(error::BAD_HANDLE)?);
                at_it &= handle == target_handle;
                target_handle = handle;
                scissor = None;
                clips = 0;
                group.end();
                sink.target(handle);
            }
            cmd::CLEAR => {
                if len != 3 {
                    return Err(error::BAD_LENGTH);
                }
                let t = target.ok_or(error::NO_TARGET)?;
                plan.draw(1)?;
                group.end();
                if let Some(rect) = clipped([0, 0, t.width as i32, t.height as i32], t.width, t.height, scissor) {
                    if scissor.is_some() || clips > 0 {
                        plan.drawn += 1;
                    } else {
                        // The device begins again, with a target of that color.
                        at_it = false;
                    }
                    let pass = plan.begin(&mut at_it)?;
                    let steps = area(rect) * (1 + clips);
                    plan.pixels(steps)?;
                    plan.area += area(rect);
                    sink.costs(pass + steps);
                    sink.clear(words.word(at + 2), (scissor.is_some() || clips > 0).then_some(rect));
                }
            }
            cmd::DRAW | cmd::DRAW_BUFFER | cmd::DRAW_SAMPLED => {
                let header = match code { cmd::DRAW => 5, cmd::DRAW_BUFFER => 8, _ => 6 };
                if len < header {
                    return Err(if code == cmd::DRAW_BUFFER && len >= 5 { error::BAD_LENGTH } else { error::TRUNCATED });
                }
                let t = target.ok_or(error::NO_TARGET)?;
                let raw = words.word(at + 2);
                let pipe = raw & 0x7FFF_FFFF;
                let own = S::OWN_PIPELINE == Some(pipe);
                let weight = if own { 1 } else { pipeline::steps(pipe).ok_or(error::BAD_PIPELINE)? };
                if raw & 0x8000_0000 != 0 {
                    return Err(error::FILTERED_SAMPLER);
                }
                let weight = weight + clips;
                if own || pipeline::samples(pipe) != (code == cmd::DRAW_SAMPLED) {
                    return Err(error::WRONG_COMMAND);
                }
                // Words of an instance that are in the stream.
                let (each, count) = match code { cmd::DRAW => (4, words.word(at + 4)), cmd::DRAW_BUFFER => (0, words.word(at + 7)), _ => (6, words.word(at + 5)) };
                let count = count as usize;
                if len as u64 != header as u64 + each as u64 * count as u64 {
                    return Err(error::BAD_LENGTH);
                }
                let color = if code == cmd::DRAW_SAMPLED { 0 } else { words.word(at + 3) };
                let (mut source, mut texture, mut buffer, mut offset) = (None, 0, 0, 0);
                if code == cmd::DRAW_BUFFER {
                    buffer = handle_at(words, at + 4);
                    offset = words.word(at + 6) as u64;
                    let size = resolver.buffer_size(buffer).ok_or(error::BAD_HANDLE)?;
                    if offset % 16 != 0 || offset + 16 * count as u64 > size {
                        return Err(error::BAD_RANGE);
                    }
                    named.add(plan, buffer, size)?;
                } else if code == cmd::DRAW_SAMPLED {
                    texture = handle_at(words, at + 3);
                    let s = resolver.source(texture).ok_or(error::BAD_HANDLE)?;
                    if texture == target_handle {
                        return Err(error::SAMPLES_TARGET);
                    }
                    if s.invalid {
                        return Err(error::INVALID_TARGET);
                    }
                    source = Some(s);
                }
                plan.draw(count)?;
                let bounds = clipped([0, 0, t.width as i32, t.height as i32], t.width, t.height, scissor);
                let named = |n: usize, k: usize| words.word(at + header + each * n + k) as i32;
                let mut tell = |r: [u32; 4], pass: u64, params: &dyn Fn() -> [i32; 2]| {
                    if !K::LISTENS { return; }
                    let params = params();
                    sink.costs(pass + area(r) * weight);
                    let mut all = [0; 16];
                    (all[0], all[1]) = (params[0] as u32, params[1] as u32);
                    sink.draw(pipe, color, texture, 0, r, &all);
                };
                match source {
                    None if code == cmd::DRAW => {
                        let rect = |n: usize| Ok(core::array::from_fn(|k| named(n, k)));
                        if group.is_open() {
                            plan.boxes(count, weight, bounds, &mut at_it, rect, |_, _, r, pass| { group.plain(r); tell(r, pass, &|| [0; 2]) })?
                        } else {
                            plan.boxes(count, weight, bounds, &mut at_it, rect, |_, _, r, pass| tell(r, pass, &|| [0; 2]))?
                        }
                    }
                    None => plan.boxes(count, weight, bounds, &mut at_it, |n| Ok(resolver.buffer_rect(buffer, offset + 16 * n as u64)), |_, _, r, pass| tell(r, pass, &|| [0; 2]))?,
                    Some(s) => plan.boxes(count, weight, bounds, &mut at_it, |n| {
                        let rect: [i32; 4] = core::array::from_fn(|k| named(n, k));
                        let inside = |k: usize, side: u32| {
                            let first = named(n, 4 + k);
                            first >= 0 && first as i64 + rect[k + 2] as i64 - rect[k] as i64 <= side as i64
                        };
                        // A box without a pixel reads none, and `boxes` refuses one that is turned around.
                        if rect[2] > rect[0] && rect[3] > rect[1] && !(inside(0, s.width) && inside(1, s.height)) {
                            return Err(error::SOURCE_RECT);
                        }
                        Ok(rect)
                        // From a pixel to its texel, and in range even where the difference wraps.
                    }, |n, rect, r, pass| tell(r, pass, &|| [named(n, 4).wrapping_sub(rect[0]), named(n, 5).wrapping_sub(rect[1])]))?,
                }
                if code != cmd::DRAW { group.end(); }
            }
            cmd::COPY => {
                if len != 12 {
                    return Err(error::BAD_LENGTH);
                }
                let source = handle_at(words, at + 2);
                let destination = handle_at(words, at + 8);
                let s = resolver.source(source).ok_or(error::BAD_HANDLE)?;
                let d = resolver.target(destination).ok_or(error::BAD_HANDLE)?;
                if s.format != d.format {
                    return Err(error::FORMAT_MISMATCH);
                }
                if s.invalid {
                    return Err(error::INVALID_TARGET);
                }
                let r = [4, 5, 6, 7, 10, 11].map(|k| words.word(at + k));
                let inside = |first: u32, count: u32, side: u32| first as u64 + count as u64 <= side as u64;
                if r[2] > 0 && r[3] > 0 && !(inside(r[0], r[2], s.width) && inside(r[1], r[3], s.height)) {
                    return Err(error::SOURCE_RECT);
                }
                plan.draw(1)?;
                if source == destination || destination != target_handle { group.end(); }
                if let Some(c) = copy_clip(r, [d.width, d.height]) {
                    group.plain([c[4], c[5], c[4] + c[2], c[5] + c[3]]);
                    let staged = source == destination && copy_overlaps(c);
                    if staged {
                        let slot = &mut plan.scratch[usize::from(d.format == super::format::R8G8B8A8)];
                        slot[0] = slot[0].max(c[2]);
                        slot[1] = slot[1].max(c[3]);
                    }
                    // A copy stands by itself, and a draw after it begins on its target again.
                    at_it = false;
                    plan.price(limits::PASS)?;
                    let pixels = c[2] as u64 * c[3] as u64;
                    let steps = if staged { 2 * pixels } else { pixels };
                    plan.pixels(steps)?;
                    plan.area += pixels;
                    plan.copied += 1;
                    sink.costs(limits::PASS + steps);
                    sink.copy(source, destination, c, staged);
                }
            }
            cmd::SCISSOR => {
                if len != 6 {
                    return Err(error::BAD_LENGTH);
                }
                if target.is_none() {
                    return Err(error::NO_TARGET);
                }
                let r = [2, 3, 4, 5].map(|k| words.word(at + k) as i32);
                if r[2] < r[0] || r[3] < r[1] {
                    return Err(error::BAD_RECT);
                }
                scissor = Some(r);
            }
            super::paint::CLIP if S::PAINTS => {
                use super::paint as c;
                if len < 3 { return Err(error::BAD_LENGTH); }
                if target.is_none() { return Err(error::NO_TARGET); }
                let count = words.word(at + 2) as usize;
                if count > c::CLIPS || len != 3 + c::block::SHAPE * count { return Err(error::BAD_LENGTH); }
                read(words, at + 3, len - 3, &mut block)?;
                if !block.chunks(c::block::SHAPE).all(c::shape) { return Err(super::draw::PARAMETERS); }
                clips = c::CLIP_STEPS * count as u64;
                sink.clips(&block);
            }
            super::paint::PAINT if S::PAINTS => {
                use super::paint as c;
                if len < c::HEADER { return Err(error::BAD_LENGTH); }
                let t = target.ok_or(error::NO_TARGET)?;
                let (source, flags, texture) = (words.word(at + 2), words.word(at + 3), handle_at(words, at + 4));
                let (count, size) = (words.word(at + 6) as usize, words.word(at + 7) as usize);
                if size > c::block::WORDS + c::block::STOP * c::STOPS || len as u64 != c::HEADER as u64 + 4 * count as u64 + size as u64 {
                    return Err(error::BAD_LENGTH);
                }
                plan.draw(count)?;
                let from = if c::source::samples(source) {
                    let s = resolver.source(texture).ok_or(error::BAD_HANDLE)?;
                    if texture == target_handle { return Err(error::SAMPLES_TARGET); }
                    if s.invalid { return Err(error::INVALID_TARGET); }
                    Some(s)
                } else {
                    if texture != 0 { return Err(super::draw::PARAMETERS); }
                    None
                };
                read(words, at + c::HEADER + 4 * count, size, &mut block)?;
                if !c::valid(source, flags, &block, from) { return Err(super::draw::PARAMETERS); }
                let weight = c::steps(source, flags, &block) + clips;
                let was_at_it = at_it;
                let mut together: Option<[u32; 4]> = None;
                apart.clear();
                for n in 0..count {
                    let rect = core::array::from_fn(|k| words.word(at + c::HEADER + 4 * n + k) as i32);
                    if rect[2] < rect[0] || rect[3] < rect[1] { return Err(error::BAD_RECT); }
                    let Some(r) = clipped(rect, t.width, t.height, scissor) else { continue };
                    let pass = plan.begin(&mut at_it)?;
                    plan.pixels(area(r) * weight)?;
                    plan.area += area(r);
                    plan.drawn += 1;
                    if blending == Blending::Apart {
                        apart.push(r).map_err(|_| error::NO_MEMORY)?;
                    }
                    together = Some(together.map_or(r, |u| [u[0].min(r[0]), u[1].min(r[1]), u[2].max(r[2]), u[3].max(r[3])]));
                    sink.costs(pass + area(r) * weight);
                    sink.paint(source, flags, texture, &block, r);
                }
                if !super::draw::disjoint(apart.boxes()).map_err(|_| error::NO_MEMORY)? { return Err(super::draw::OVERLAP); }
                if let Some(u) = together {
                    plan.copy_for(&mut group, u, t.format, was_at_it)?;
                }
            }
            _ => {
                let (r, steps) = S::command(code, len, target.is_some(), &|k| words.word(at + k))?;
                let t = target.ok_or(error::NO_TARGET)?;
                if r[2] < r[0] || r[3] < r[1] {
                    return Err(error::BAD_RECT);
                }
                plan.draw(1)?;
                group.end();
                if let Some(r) = clipped(r, t.width, t.height, scissor) {
                    plan.begin(&mut at_it)?;
                    plan.pixels(area(r) * steps)?;
                    plan.area += area(r);
                    plan.drawn += 1;
                }
            }
        }
        at += len;
        plan.commands += 1;
    }
    Ok(())
}

/// Encoders for the commands, for userspace and tests.
pub mod encode {
    use super::cmd;

    pub fn begin(out: &mut impl Extend<u32>, target: u64) {
        out.extend([cmd::BEGIN, 4, target as u32, (target >> 32) as u32]);
    }

    pub fn clear(out: &mut impl Extend<u32>, color: u32) {
        out.extend([cmd::CLEAR, 3, color]);
    }

    /// `rects` are `(x0, y0, x1, y1)`.
    pub fn draw(out: &mut impl Extend<u32>, pipeline: u32, color: u32, rects: &[[i32; 4]]) {
        out.extend([cmd::DRAW, 5 + 4 * rects.len() as u32, pipeline, color, rects.len() as u32]);
        for r in rects {
            out.extend(r.iter().map(|&v| v as u32));
        }
    }

    pub fn draw_buffer(out: &mut impl Extend<u32>, pipeline: u32, color: u32, buffer: u64, offset: u32, count: u32) {
        out.extend([cmd::DRAW_BUFFER, 8, pipeline, color, buffer as u32, (buffer >> 32) as u32, offset, count]);
    }

    /// `rect` is `(sx, sy, w, h)` of `source`; it lands at `point` of `destination`.
    pub fn copy(out: &mut impl Extend<u32>, source: u64, rect: [u32; 4], destination: u64, point: [u32; 2]) {
        out.extend([cmd::COPY, 12, source as u32, (source >> 32) as u32, rect[0], rect[1], rect[2], rect[3]]);
        out.extend([destination as u32, (destination >> 32) as u32, point[0], point[1]]);
    }

    /// `instances` are `(x0, y0, x1, y1, sx, sy)`.
    pub fn draw_sampled(out: &mut impl Extend<u32>, pipeline: u32, texture: u64, instances: &[[i32; 6]]) {
        out.extend([cmd::DRAW_SAMPLED, 6 + 6 * instances.len() as u32, pipeline, texture as u32, (texture >> 32) as u32, instances.len() as u32]);
        for i in instances {
            out.extend(i.iter().map(|&v| v as u32));
        }
    }
}

/// Target and scissor intersection, shared by validation and geometry translation.
pub fn clipped(
    r: [i32; 4],
    width: u32,
    height: u32,
    scissor: Option<[i32; 4]>,
) -> Option<[u32; 4]> {
    let r = if let Some(s) = scissor {
        [
            r[0].max(s[0]),
            r[1].max(s[1]),
            r[2].min(s[2]),
            r[3].min(s[3]),
        ]
    } else {
        r
    };
    clip(r, width, height)
}

#[cfg(all(test, feature = "alloc"))]
mod tests {
    extern crate std;
    use super::*;
    use std::vec::Vec;

    struct One {
        target: u64,
        width: u32,
        height: u32,
        invalid: bool,
        buffers: Vec<(u64, u64)>,
        textures: Vec<(u64, SourceInfo)>,
    }

    impl Resolver for One {
        fn target(&self, handle: u64) -> Option<TargetInfo> {
            (handle == self.target).then_some(TargetInfo { width: self.width, height: self.height, invalid: self.invalid, format: super::super::format::B8G8R8A8 })
        }
        fn source(&self, handle: u64) -> Option<SourceInfo> {
            if handle == self.target {
                return Some(SourceInfo { width: self.width, height: self.height, format: super::super::format::B8G8R8A8, invalid: self.invalid });
            }
            self.textures.iter().find(|t| t.0 == handle).map(|t| t.1)
        }
        fn buffer_size(&self, handle: u64) -> Option<u64> {
            self.buffers.iter().find(|b| b.0 == handle).map(|b| b.1)
        }
        fn buffer_rect(&self, _handle: u64, _offset: u64) -> [i32; 4] {
            [0, 0, 1, 1]
        }
    }

    fn one() -> One {
        One { target: 0x1234_5678_9abc, width: 64, height: 32, invalid: false, buffers: Vec::new(), textures: Vec::new() }
    }

    #[test]
    fn a_clear_and_a_draw_are_planned() {
        let r = one();
        let mut s = Vec::new();
        encode::begin(&mut s, r.target);
        encode::clear(&mut s, 0xff00_00ff);
        encode::draw(&mut s, pipeline::SOLID, 1, &[[-5, -5, 10, 10], [60, 30, 100, 100], [3, 3, 3, 9]]);
        let plan = validate(&s[..], &r).unwrap();
        assert_eq!(plan.commands, 3);
        assert_eq!(plan.draws, 2);
        assert_eq!(plan.instances, 4);
        assert_eq!(plan.area, 64 * 32 + 100 + 8);
        assert_eq!(plan.estimate, plan.area);
        // The third rectangle is empty: two of the three keep pixels.
        assert_eq!(plan.drawn, 2);
    }

    #[test]
    fn refusals_name_their_command() {
        let r = one();
        let mut s = Vec::new();
        encode::begin(&mut s, r.target);
        encode::clear(&mut s, 0);
        encode::draw(&mut s, pipeline::SOLID, 1, &[[5, 5, 4, 9]]);
        assert_eq!(validate(&s[..], &r), Err(Refusal { index: 2, error: error::BAD_RECT }));

        let mut s = Vec::new();
        encode::clear(&mut s, 0);
        assert_eq!(validate(&s[..], &r), Err(Refusal { index: 0, error: error::NO_TARGET }));

        let mut s = Vec::new();
        encode::begin(&mut s, r.target + 1);
        assert_eq!(validate(&s[..], &r), Err(Refusal { index: 0, error: error::BAD_HANDLE }));

        let mut s = Vec::new();
        encode::begin(&mut s, r.target);
        s.extend([99, 2]);
        assert_eq!(validate(&s[..], &r), Err(Refusal { index: 1, error: error::UNKNOWN_COMMAND }));

        let mut s = Vec::new();
        encode::begin(&mut s, r.target);
        s.extend([cmd::CLEAR, 9, 0]);
        assert_eq!(validate(&s[..], &r), Err(Refusal { index: 1, error: error::TRUNCATED }));

        let mut s = Vec::new();
        encode::begin(&mut s, r.target);
        encode::draw(&mut s, pipeline::LINE, 1, &[[0, 0, 1, 1]]);
        assert_eq!(validate(&s[..], &r), Err(Refusal { index: 1, error: error::BAD_PIPELINE }));
        assert_eq!(validate(&[][..], &r), Err(Refusal { index: 0, error: error::STREAM_LENGTH }));
    }

    #[test]
    fn limits_refuse_the_command_that_passes_them() {
        let r = One { target: 7, width: 16_384, height: 16_384, invalid: false, buffers: std::vec![(9, 40 << 20), (10, 30 << 20)], textures: Vec::new() };
        let mut s = Vec::new();
        encode::begin(&mut s, 7);
        for _ in 0..limits::DRAWS {
            encode::draw(&mut s, pipeline::SOLID, 0, &[]);
        }
        assert!(validate(&s[..], &r).is_ok());
        encode::draw(&mut s, pipeline::SOLID, 0, &[]);
        assert_eq!(validate(&s[..], &r), Err(Refusal { index: limits::DRAWS as u32 + 1, error: error::DRAW_LIMIT }));

        let mut s = Vec::new();
        encode::begin(&mut s, 7);
        for _ in 0..7 {
            encode::clear(&mut s, 0);
        }
        // Eight 16384x16384 clears are 2^31 fragment-steps, and then there are the commands.
        assert_eq!(validate(&s[..], &r).unwrap().estimate, limits::WORK / 8 * 7);
        encode::clear(&mut s, 0);
        let refusal = validate(&s[..], &r).unwrap_err();
        assert_eq!(refusal, Refusal { index: 8, error: error::WORK_LIMIT });
        assert!(refusal.is_work_limit());

        let mut s = Vec::new();
        encode::begin(&mut s, 7);
        encode::draw_buffer(&mut s, pipeline::SOLID, 0, 9, 0, 1);
        encode::draw_buffer(&mut s, pipeline::SOLID, 0, 9, 16, 1);
        assert_eq!(validate(&s[..], &r).unwrap().buffer_bytes, 40 << 20);
        encode::draw_buffer(&mut s, pipeline::SOLID, 0, 10, 0, 1);
        assert_eq!(validate(&s[..], &r), Err(Refusal { index: 3, error: error::BUFFER_LIMIT }));

        let mut s = Vec::new();
        encode::begin(&mut s, 7);
        encode::draw_buffer(&mut s, pipeline::SOLID, 0, 9, 8, 1);
        assert_eq!(validate(&s[..], &r), Err(Refusal { index: 1, error: error::BAD_RANGE }));
    }

    #[test]
    fn an_invalid_target_may_be_drawn_into() {
        let r = One { invalid: true, ..one() };
        let mut s = Vec::new();
        encode::begin(&mut s, r.target);
        encode::draw(&mut s, pipeline::SOLID, 1, &[[0, 0, 4, 4]]);
        encode::clear(&mut s, 0);
        encode::draw(&mut s, pipeline::SOLID, 1, &[[1, 1, 2, 2]]);
        let plan = validate(&s[..], &r).unwrap();
        assert_eq!(plan.draws, 3);
        assert_eq!(plan.area, 16 + 64 * 32 + 1);
    }

    fn with_textures() -> One {
        let tex = |w, h, format, invalid| SourceInfo { width: w, height: h, format, invalid };
        One {
            textures: std::vec![
                (0x51, tex(10, 6, super::super::format::B8G8R8A8, false)),
                (0x52, tex(4, 4, super::super::format::R8G8B8A8, false)),
                (0x53, tex(4, 4, super::super::format::B8G8R8A8, true)),
                (0x54, tex(64, 2, super::super::format::R8, false)),
            ],
            ..one()
        }
    }

    #[test]
    fn copies_are_clipped_counted_and_staged_when_they_overlap() {
        let r = with_textures();
        let mut s = Vec::new();
        // Before any BEGIN: at x 60 clipped by the target to 4x5.
        encode::copy(&mut s, 0x51, [3, 1, 7, 5], r.target, [60, 0]);
        // Within the target, overlapping: staged.
        encode::copy(&mut s, r.target, [0, 0, 10, 10], r.target, [5, 5]);
        // Within the target, disjoint: direct.
        encode::copy(&mut s, r.target, [0, 0, 4, 4], r.target, [10, 0]);
        // Clipped away: counted, with no pixel copied.
        encode::copy(&mut s, 0x51, [6, 0, 4, 4], r.target, [64, 0]);
        let plan = validate(&s[..], &r).unwrap();
        assert_eq!(plan.draws, 4);
        assert_eq!(plan.instances, 4);
        assert_eq!(plan.area, 4 * 5 + 100 + 16);
        assert_eq!(plan.estimate, 20 + 2 * 100 + 16);
        assert_eq!(plan.scratch, [[10, 10], [0, 0]]);
        assert_eq!(plan.drawn, 0);
        assert_eq!(copy_clip([3, 1, 7, 5, 60, 30], [64, 32]), Some([3, 1, 4, 2, 60, 30]));
        assert_eq!(copy_clip([0, 0, 1, 1, 64, 0], [64, 32]), None);
        assert_eq!(copy_clip([0, 0, 0, 1, 0, 0], [64, 32]), None);
        assert_eq!(copy_clip([0, 0, 1, 1, u32::MAX, 0], [64, 32]), None);
        assert!(copy_overlaps([0, 0, 10, 10, 5, 5]) && !copy_overlaps([0, 0, 4, 4, 4, 0]) && copy_overlaps([1, 0, 4, 1, 0, 0]));
    }

    #[test]
    fn copy_refusals() {
        let r = with_textures();
        let mut s = Vec::new();
        encode::copy(&mut s, 0x52, [0, 0, 1, 1], r.target, [0, 0]);
        assert_eq!(validate(&s[..], &r), Err(Refusal { index: 0, error: error::FORMAT_MISMATCH }));
        let mut s = Vec::new();
        encode::copy(&mut s, 0x53, [0, 0, 1, 1], r.target, [0, 0]);
        assert_eq!(validate(&s[..], &r), Err(Refusal { index: 0, error: error::INVALID_TARGET }));
        let mut s = Vec::new();
        encode::copy(&mut s, r.target, [0, 0, 1, 1], 0x51, [0, 0]);
        assert_eq!(validate(&s[..], &r), Err(Refusal { index: 0, error: error::BAD_HANDLE }));
        let mut s = Vec::new();
        encode::copy(&mut s, 0x99, [0, 0, 1, 1], r.target, [0, 0]);
        assert_eq!(validate(&s[..], &r), Err(Refusal { index: 0, error: error::BAD_HANDLE }));
        let mut s = Vec::new();
        s.extend([cmd::COPY, 11, 0x51, 0, 0, 0, 1, 1, r.target as u32, (r.target >> 32) as u32, 0]);
        assert_eq!(validate(&s[..], &r), Err(Refusal { index: 0, error: error::BAD_LENGTH }));
    }

    #[test]
    fn sampled_draws_clip_to_the_target() {
        let r = with_textures();
        let mut s = Vec::new();
        encode::begin(&mut s, r.target);
        // 10x6 texture placed at (-2, 3): pixel (x, y) reads texel (x + 2, y - 3). The second has no pixel.
        encode::draw_sampled(&mut s, pipeline::COPY, 0x51, &[[-2, 3, 8, 9, 0, 0], [0, 0, 0, 5, 90, 90]]);
        let plan = validate(&s[..], &r).unwrap();
        assert_eq!(plan.area, 8 * 6);
        assert_eq!(plan.drawn, 1);
        assert_eq!(plan.instances, 2);
    }

    #[test]
    fn sampled_draw_refusals() {
        let r = with_textures();
        let refusal = |body: &dyn Fn(&mut Vec<u32>)| {
            let mut s = Vec::new();
            encode::begin(&mut s, r.target);
            body(&mut s);
            validate(&s[..], &r).unwrap_err()
        };
        let at1 = |error| Refusal { index: 1, error };
        assert_eq!(refusal(&|s| encode::draw_sampled(s, pipeline::SOLID, 0x51, &[])), at1(error::WRONG_COMMAND));
        assert_eq!(refusal(&|s| encode::draw(s, pipeline::COPY, 0, &[[0, 0, 1, 1]])), at1(error::WRONG_COMMAND));
        assert_eq!(refusal(&|s| encode::draw_buffer(s, pipeline::COPY, 0, 9, 0, 1)), at1(error::WRONG_COMMAND));
        assert_eq!(refusal(&|s| encode::draw_sampled(s, pipeline::COPY_SCALED, 0x51, &[])), at1(error::BAD_PIPELINE));
        assert_eq!(refusal(&|s| encode::draw_sampled(s, pipeline::COPY, r.target, &[])), at1(error::SAMPLES_TARGET));
        assert_eq!(refusal(&|s| encode::draw_sampled(s, pipeline::COPY, 0x53, &[])), at1(error::INVALID_TARGET));
        assert_eq!(refusal(&|s| encode::draw_sampled(s, pipeline::COPY, 0x77, &[])), at1(error::BAD_HANDLE));
        assert_eq!(refusal(&|s| encode::draw_sampled(s, pipeline::COPY, 0x51, &[[3, 0, 2, 1, 0, 0]])), at1(error::BAD_RECT));
        assert_eq!(refusal(&|s| s.extend([cmd::DRAW_SAMPLED, 7, pipeline::COPY, 0x51, 0, 1, 0])), at1(error::BAD_LENGTH));
        let mut s = Vec::new();
        encode::draw_sampled(&mut s, pipeline::COPY, 0x51, &[]);
        assert_eq!(validate(&s[..], &r), Err(Refusal { index: 0, error: error::NO_TARGET }));
    }

    #[test]
    fn clipping_keeps_only_the_target() {
        assert_eq!(clip([-10, -10, 5, 5], 4, 4), Some([0, 0, 4, 4]));
        assert_eq!(clip([4, 0, 9, 9], 4, 4), None);
        assert_eq!(clip([i32::MIN, i32::MIN, i32::MAX, i32::MAX], 7, 3), Some([0, 0, 7, 3]));
    }
}

#[cfg(all(test, feature = "alloc"))]
mod profile_tests {
    extern crate std;
    use self::std::vec::Vec;
    use super::*;
    struct Resources;
    impl Resolver for Resources {
        fn target(&self, h: u64) -> Option<TargetInfo> {
            if h == 1 {
                Some(TargetInfo {
                    width: 16384,
                    height: 3,
                    format: 0,
                    invalid: false,
                })
            } else {
                None
            }
        }
        fn source(&self, h: u64) -> Option<SourceInfo> {
            if h == 2 {
                Some(SourceInfo {
                    width: 16384,
                    height: 3,
                    format: 0,
                    invalid: false,
                })
            } else {
                None
            }
        }
        fn buffer_size(&self, h: u64) -> Option<u64> {
            if h == 3 {
                Some(16)
            } else {
                None
            }
        }
        fn buffer_rect(&self, _h: u64, _o: u64) -> [i32; 4] {
            [0, 0, 16384, 3]
        }
    }
    #[test]
    fn scissor_clips_a_clear_and_a_draw() {
        let mut s = Vec::new();
        encode::begin(&mut s, 1);
        s.extend([8, 6, 3, 1, 10, 3]);
        encode::clear(&mut s, 0);
        encode::draw(&mut s, 0, 0, &[[0, 0, 16384, 3]]);
        let p = validate(&s[..], &Resources).unwrap();
        assert_eq!((p.draws, p.instances, p.area, p.drawn), (2, 2, 28, 2));
        assert_eq!(p.estimate, 28);
        encode::begin(&mut s, 1);
        encode::clear(&mut s, 0);
        let p = validate(&s[..], &Resources).unwrap();
        assert_eq!(p.area, 28 + 49152);
        assert_eq!(p.drawn, 2);
    }
    #[test]
    fn filtered_modifier_is_refused_for_drawing_commands() {
        for (cmd, tail) in [
            (3, &[0, 1, 0, 0, 1, 1][..]),
            (4, &[0, 3, 0, 0, 1][..]),
            (6, &[2, 0, 1, 0, 0, 1, 1, 0, 0][..]),
        ] {
            let mut s = Vec::new();
            encode::begin(&mut s, 1);
            s.extend([
                cmd,
                3 + tail.len() as u32,
                0x80000000 | if cmd == 6 { 1 } else { 0 },
            ]);
            s.extend_from_slice(tail);
            let r = validate(&s[..], &Resources).unwrap_err();
            assert_eq!((r.index, r.error), (1, 19));
        }
    }
    #[test]
    fn a_sink_hears_clipped_draws_in_order_and_overlaps_only_where_the_device_orders_them() {
        #[derive(Default)]
        struct Heard(Vec<(u32, u32, [u32; 4], [u32; 2])>);
        impl Sink for Heard {
            fn clear(&mut self, color: u32, rect: Option<[u32; 4]>) {
                self.0.push((99, color, rect.unwrap_or([0; 4]), [0; 2]));
            }
            fn draw(&mut self, pipe: u32, color: u32, _: u64, _: u64, rect: [u32; 4], a: &[u32; 16]) {
                self.0.push((pipe, color, rect, [a[0], a[1]]));
            }
        }
        let mut s = Vec::new();
        encode::begin(&mut s, 1);
        encode::clear(&mut s, 5);
        encode::draw_sampled(&mut s, pipeline::COPY, 2, &[[-4, 0, 4, 2, 10, 1]]);
        let over = super::super::draw::Instance { rect: [0, 0, 2, 2], params: [0; 16] };
        super::super::draw::encode(&mut s, pipeline::OVER, 0, 2, 0, 0, &[over, over]);
        let mut heard = Heard::default();
        walk(&s[..], &Resources, Blending::InOrder, &mut heard).unwrap();
        assert_eq!(heard.0, [
            (99, 5, [0; 4], [0; 2]),
            (pipeline::COPY, 0, [0, 0, 4, 2], [14, 1]),
            (pipeline::OVER, 0, [0, 0, 2, 2], [0; 2]),
            (pipeline::OVER, 0, [0, 0, 2, 2], [0; 2]),
        ]);
        assert_eq!(validate(&s[..], &Resources), Err(Refusal { index: 3, error: super::super::draw::OVERLAP }));
    }
}
