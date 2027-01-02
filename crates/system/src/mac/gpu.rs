//! The graphics device: BreenGL's stream of commands on Metal.
//!
//! Every pipeline of the catalog is a fragment function of `pipelines.metal`. `submit` checks a stream
//! and writes its rectangles into memory that the device reads, in one pass, and then encodes runs of
//! them that share a pipeline and a texture. Submissions gather in one command buffer until somebody
//! waits, reads back, or shows a frame, or until there is enough for the device to begin with.
//!
//! When the device fails, every context and resource of it is gone: calls that name one say `ESTALE`,
//! and the next context comes from a new device.

use core::ffi::c_void;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Mutex, MutexGuard};

use super::objc::{pool, string, text, Id, MtlClearColor, MtlOrigin, MtlSize, Own, NIL};

/// The words of the stream and its limits.
pub mod abi {
    pub use breengel_stream::*;
}
use abi::stream::{Blending, Refusal, Resolver, Sink, SourceInfo, TargetInfo};
use abi::{errno::*, format, kind, pipeline, Mode, Modes, Present, Submit, Upload, Wait};

/// Whether draws that lie over each other may share a command: this device blends them in order.
pub const BLENDS_IN_ORDER: bool = true;
/// What a pixel of a pipeline counts as on this system.
pub fn steps(pipe: u32) -> Option<u64> {
    abi::draw::steps(pipe)
}
/// What a rectangle counts beside that (`abi::stream::Rules::depth`).
pub fn depth(_pipe: u32) -> u64 {
    0
}
/// Whether it has `PAINT`, `CLIP`, and the pipelines for colors with alpha (`abi::paint`).
pub fn paints() -> bool {
    !WITHOUT_PAINTS.load(Relaxed)
}
/// A test may ask for a device without them, to see what the libraries draw then.
#[doc(hidden)]
pub static WITHOUT_PAINTS: AtomicBool = AtomicBool::new(false);
/// What such a device takes.
struct Fewer;
impl abi::stream::Rules for Fewer {
    const PIPELINES: u32 = pipeline::COVERAGE_OVER;
}

#[link(name = "Metal", kind = "framework")]
unsafe extern "C" {
    fn MTLCreateSystemDefaultDevice() -> Id;
}

const BGRA8_UNORM: usize = 80;
const RGBA8_UNORM: usize = 70;
const R8_UNORM: usize = 10;
fn pixel_format(format: u32) -> usize {
    match format {
        format::B8G8R8A8 => BGRA8_UNORM,
        format::R8G8B8A8 => RGBA8_UNORM,
        _ => R8_UNORM,
    }
}

/// A rectangle as the vertex function reads it: `Draw` in pipelines.metal.
#[repr(C)]
#[derive(Clone, Copy)]
struct Instance {
    rect: [u16; 4],
    color: u32,
    table: u32,
    params: [u32; 8],
}
const INSTANCE: usize = size_of::<Instance>();
/// Instances in one piece of shared memory.
const CHUNK: usize = 16 * 1024;
/// A command buffer is sent when it has this many rectangles, or this much work (`limits::WORK` counts
/// it), so that the device begins while the program still draws, and none holds it for long. It is also
/// sent when it keeps this much memory that nothing else does: what was uploaded, and what the program
/// has let go of.
const SEND_INSTANCES: usize = 16 * 1024;
const SEND_WORK: u64 = 1 << 29;
const SEND_BYTES: u64 = 64 << 20;
/// The command buffers that may be under way before a program waits for the first of them.
const FLYING: usize = 3;
const SPARE_CHUNKS: usize = 8;

struct Image {
    texture: Own,
    kind: u32,
    format: u32,
    width: u32,
    height: u32,
    /// Nothing has been written: it reads as zeros, which the first use puts there.
    fresh: bool,
}

struct Buffer {
    buffer: Own,
    bytes: *mut u8,
    size: u64,
    /// The last submission that reads it.
    used: u64,
}
// SAFETY: the memory belongs to `buffer`, and is reached under the device's lock.
unsafe impl Send for Buffer {}

enum Resource {
    Image(Image),
    Buffer(Buffer),
}

/// Shared memory for instances.
struct Chunk {
    buffer: Own,
    base: *mut Instance,
}
// SAFETY: as for `Buffer`.
unsafe impl Send for Chunk {}

/// What is compiled: a pipeline of the catalog, or `PAINT` for one source, with or without a blend mode and a
/// hole, and either of them with or without clips.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Kind {
    pipeline: u32,
    moded: bool,
    holed: bool,
    clipped: bool,
}
/// Above the catalog's numbers: `PAINT` with the source that is added.
const PAINT: u32 = 1 << 8;
/// Some words of `Gpu::words`.
type Span = (usize, usize);

/// Rectangles in a row that one call draws.
#[derive(Clone, Copy, PartialEq)]
struct Run {
    kind: Kind,
    /// The block of a `PAINT`, and the clips with their count before them.
    block: Span,
    clips: Span,
    texture: u64,
    buffer: u64,
    chunk: usize,
    first: usize,
    count: usize,
}
enum Op {
    Target(u64),
    Clear(u32),
    Draw(Run),
    Copy { source: u64, destination: u64, rect: [u32; 6], staged: bool },
}
/// What to encode, and the work that it was counted with.
struct Step {
    op: Op,
    work: u64,
}

struct Encoder {
    encoder: Own,
    target: u64,
    format: u32,
    kind: Option<Kind>,
    texture: u64,
    buffer: u64,
    chunk: Option<usize>,
    clips: Option<Span>,
}

/// A command buffer that is being filled.
struct Batch {
    commands: Own,
    encoder: Option<Encoder>,
    chunks: Vec<Chunk>,
    /// Instances in the last chunk.
    filled: usize,
    /// What it was given so far: instances, work, and bytes of memory that it alone keeps.
    instances: usize,
    work: u64,
    bytes: u64,
}

struct Flying {
    commands: Own,
    fence: u64,
    chunks: Vec<Chunk>,
}

const PIPELINES: [(u32, &str); pipeline::COUNT as usize] = [
    (pipeline::SOLID, "solid"),
    (pipeline::COPY, "copy"),
    (pipeline::COPY_SCALED, "copy_scaled"),
    (pipeline::NEAREST_SCALED, "nearest_scaled"),
    (pipeline::BOX_FILTER, "box_filter"),
    (pipeline::OVER, "over"),
    (pipeline::OVER_STRAIGHT, "over_straight"),
    (pipeline::COVERAGE, "coverage"),
    (pipeline::COVERAGE_SPANS, "coverage_spans"),
    (pipeline::BITMAP_TEXT, "bitmap_text"),
    (pipeline::LINE, "line"),
    (pipeline::CIRCLE_FILL, "circle_fill"),
    (pipeline::CIRCLE_OUTLINE, "circle_outline"),
    (pipeline::ROUNDED_RECT, "rounded_rect"),
    (pipeline::GRADIENT_V, "gradient_v"),
    (pipeline::TRIANGLE, "triangle"),
    (pipeline::COVERAGE_OVER, "coverage_over"),
    (pipeline::SOLID_OVER, "solid_over"),
];
fn plain(pipeline: u32) -> Kind {
    Kind { pipeline, moded: false, holed: false, clipped: false }
}

/// Compile `kind` for targets of `format`.
fn make_state(device: &Own, library: &Own, kind: Kind, format: u32) -> Result<Own, i64> {
    let name = match PIPELINES.iter().find(|(known, _)| *known == kind.pipeline) {
        Some((_, name)) => name,
        None if kind.pipeline >= PAINT => "paint",
        None => return Err(-EINVAL),
    };
    let values = Own::given(msg![class!("MTLFunctionConstantValues"), "new"; Id]).ok_or(-ENOMEM)?;
    // MTLDataTypeBool and MTLDataTypeUInt.
    const BOOL: usize = 53;
    const UINT: usize = 33;
    let origin = kind.pipeline.saturating_sub(PAINT);
    for (at, flag) in [(0usize, &kind.clipped), (2, &kind.moded), (3, &kind.holed)] {
        msg![values.id(), "setConstantValue:type:atIndex:", &raw const *flag, BOOL, at];
    }
    msg![values.id(), "setConstantValue:type:atIndex:", &raw const origin, UINT, 1usize];
    let vertex = Own::given(msg![library.id(), "newFunctionWithName:", string("quad_corner"); Id]).ok_or(-EIO)?;
    let mut error = NIL;
    let fragment = msg![library.id(), "newFunctionWithName:constantValues:error:", string(name), values.id(), &raw mut error; Id];
    let Some(fragment) = Own::given(fragment) else {
        eprintln!("BreenGL's pipeline {name}: {}", text(msg![error, "localizedDescription"; Id]));
        return Err(-EIO);
    };
    let wanted = Own::given(msg![class!("MTLRenderPipelineDescriptor"), "new"; Id]).ok_or(-ENOMEM)?;
    msg![wanted.id(), "setVertexFunction:", vertex.id()];
    msg![wanted.id(), "setFragmentFunction:", fragment.id()];
    let colors = msg![wanted.id(), "colorAttachments"; Id];
    msg![msg![colors, "objectAtIndexedSubscript:", 0usize; Id], "setPixelFormat:", pixel_format(format)];
    let mut error = NIL;
    let state = msg![device.id(), "newRenderPipelineStateWithDescriptor:error:", wanted.id(), &raw mut error; Id];
    Own::given(state).ok_or_else(|| {
        eprintln!("BreenGL's pipeline {name}: {}", text(msg![error, "localizedDescription"; Id]));
        -EIO
    })
}

struct Metal {
    device: Own,
    queue: Own,
    library: Own,
    states: HashMap<(Kind, u32), Own>,
    batch: Option<Batch>,
    flying: VecDeque<Flying>,
    spare: Vec<Chunk>,
    scratch: HashMap<u32, (Own, u32, u32)>,
}

struct Gpu {
    metal: Option<Metal>,
    contexts: HashSet<u64>,
    lost: HashSet<u64>,
    resources: HashMap<u64, Resource>,
    /// The last handle and the last fence given out, and the last fence reached.
    handles: u64,
    fences: u64,
    done: u64,
    steps: Vec<Step>,
    /// The blocks and clips of the stream that is being drawn.
    words: Vec<u32>,
    work: Counters,
}

/// The work that this process has given the device since it began, and what it holds of it now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counters {
    pub submissions: u64,
    pub draws: u64,
    pub instances: u64,
    /// Pixels written, after clipping.
    pub fragment_area: u64,
    pub work_estimate: u64,
    /// Bytes uploaded as pictures, and as fixed tables of the library.
    pub uploads_image: u64,
    pub uploads_fixture: u64,
    pub resources: u64,
    pub resource_bytes: u64,
}

/// What the process has asked of the device so far.
pub fn counters() -> Counters {
    let gpu = gpu();
    let resource_bytes = gpu.resources.values().map(|resource| match resource {
        Resource::Image(image) => image_bytes(image),
        Resource::Buffer(buffer) => buffer.size,
    });
    Counters { resources: gpu.resources.len() as u64, resource_bytes: resource_bytes.sum(), ..gpu.work }
}

static GPU: Mutex<Option<Gpu>> = Mutex::new(None);

struct Lock(MutexGuard<'static, Option<Gpu>>);
impl core::ops::Deref for Lock {
    type Target = Gpu;
    fn deref(&self) -> &Gpu {
        self.0.as_ref().expect("made by `gpu`")
    }
}
impl core::ops::DerefMut for Lock {
    fn deref_mut(&mut self) -> &mut Gpu {
        self.0.as_mut().expect("made by `gpu`")
    }
}
fn gpu() -> Lock {
    let mut held = GPU.lock().unwrap_or_else(|e| e.into_inner());
    held.get_or_insert_with(|| Gpu {
        metal: None,
        contexts: HashSet::new(),
        lost: HashSet::new(),
        resources: HashMap::new(),
        handles: 0,
        fences: 0,
        done: 0,
        steps: Vec::new(),
        words: Vec::new(),
        work: Counters::default(),
    });
    Lock(held)
}

impl Metal {
    fn new() -> Result<Self, i64> {
        pool(|| {
            // SAFETY: Metal's own function; it returns a reference that is ours.
            let device = Own::given(unsafe { MTLCreateSystemDefaultDevice() }).ok_or(-ENODEV)?;
            // MTLGPUFamilyApple1: the families that read a target in its tile.
            const APPLE_1: isize = 1001;
            if !msg![device.id(), "supportsFamily:", APPLE_1; bool] {
                return Err(-ENODEV);
            }
            let options = Own::given(msg![class!("MTLCompileOptions"), "new"; Id]).ok_or(-ENOMEM)?;
            msg![options.id(), "setFastMathEnabled:", false];
            let mut error = NIL;
            let library = msg![device.id(), "newLibraryWithSource:options:error:", string(include_str!("pipelines.metal")), options.id(),
                &raw mut error; Id];
            let Some(library) = Own::given(library) else {
                eprintln!("BreenGL's pipelines: {}", text(msg![error, "localizedDescription"; Id]));
                return Err(-EIO);
            };
            // The first time on a Mac, a pipeline takes up to 100 ms. They are all compiled now, aside, so
            // that none waits for that when it is first drawn with: Metal keeps what it compiled.
            let (shared, source) = (device.clone(), library.clone());
            let aside = std::thread::Builder::new().name("breengel-pipelines".into());
            let _ = aside.spawn(move || pool(|| {
                let paints = (0..abi::paint::source::COUNT).map(|source| PAINT + source);
                for pipeline in PIPELINES.iter().map(|(pipeline, _)| *pipeline).chain(paints) {
                    let _ = make_state(&shared, &source, plain(pipeline), format::B8G8R8A8);
                }
            }));
            let queue = Own::given(msg![device.id(), "newCommandQueue"; Id]).ok_or(-ENOMEM)?;
            Ok(Self {
                device,
                queue,
                library,
                states: HashMap::new(),
                batch: None,
                flying: VecDeque::new(),
                spare: Vec::new(),
                scratch: HashMap::new(),
            })
        })
    }

    fn state(&mut self, kind: Kind, format: u32) -> Result<Id, i64> {
        if let Some(state) = self.states.get(&(kind, format)) {
            return Ok(state.id());
        }
        let state = make_state(&self.device, &self.library, kind, format)?;
        let id = state.id();
        self.states.insert((kind, format), state);
        Ok(id)
    }

    fn texture(&self, format: u32, width: u32, height: u32) -> Result<Own, i64> {
        let wanted = msg![class!("MTLTextureDescriptor"), "texture2DDescriptorWithPixelFormat:width:height:mipmapped:",
            pixel_format(format), width as usize, height as usize, false; Id];
        const PRIVATE: usize = 2;
        const SHADER_READ_AND_RENDER_TARGET: usize = 1 | 4;
        msg![wanted, "setStorageMode:", PRIVATE];
        msg![wanted, "setUsage:", SHADER_READ_AND_RENDER_TARGET];
        Own::given(msg![self.device.id(), "newTextureWithDescriptor:", wanted; Id]).ok_or(-ENOMEM)
    }

    /// Memory that the program and the device both see.
    fn shared(&self, size: usize) -> Result<(Own, *mut u8), i64> {
        // MTLResourceStorageModeShared, with the default cache mode.
        const SHARED: usize = 0;
        let buffer = Own::given(msg![self.device.id(), "newBufferWithLength:options:", size.max(4), SHARED; Id]).ok_or(-ENOMEM)?;
        let bytes = msg![buffer.id(), "contents"; *mut c_void].cast();
        Ok((buffer, bytes))
    }

    fn batch(&mut self) -> Result<&mut Batch, i64> {
        if self.batch.is_none() {
            let commands = Own::share(msg![self.queue.id(), "commandBuffer"; Id]).ok_or(-ENOMEM)?;
            self.batch = Some(Batch { commands, encoder: None, chunks: Vec::new(), filled: CHUNK, instances: 0, work: 0, bytes: 0 });
        }
        Ok(self.batch.as_mut().expect("made above"))
    }

    /// The command buffer, with no encoder open.
    fn outside(&mut self) -> Result<Id, i64> {
        let batch = self.batch()?;
        if let Some(open) = batch.encoder.take() {
            msg![open.encoder.id(), "endEncoding"];
        }
        Ok(batch.commands.id())
    }

    /// Run `f` with an encoder for copies.
    fn copying(&mut self, f: impl FnOnce(Id)) -> Result<(), i64> {
        let commands = self.outside()?;
        let encoder = msg![commands, "blitCommandEncoder"; Id];
        if encoder.is_null() {
            return Err(-ENOMEM);
        }
        f(encoder);
        msg![encoder, "endEncoding"];
        Ok(())
    }

    /// Begin to draw into `texture`, over what it holds, or over `clear`.
    fn pass(&mut self, texture: Id, clear: Option<u32>) -> Result<Own, i64> {
        let commands = self.outside()?;
        let pass = msg![class!("MTLRenderPassDescriptor"), "renderPassDescriptor"; Id];
        let color = msg![msg![pass, "colorAttachments"; Id], "objectAtIndexedSubscript:", 0usize; Id];
        const LOAD: usize = 1;
        const CLEAR: usize = 2;
        const STORE: usize = 1;
        msg![color, "setTexture:", texture];
        msg![color, "setLoadAction:", if clear.is_some() { CLEAR } else { LOAD }];
        msg![color, "setStoreAction:", STORE];
        if let Some(word) = clear {
            let channel = |shift: u32| f64::from(word >> shift & 255) / 255.0;
            msg![color, "setClearColor:", MtlClearColor { red: channel(16), green: channel(8), blue: channel(0), alpha: channel(24) }];
        }
        Own::share(msg![commands, "renderCommandEncoderWithDescriptor:", pass; Id]).ok_or(-ENOMEM)
    }

    /// Hand the open command buffer to the device; what it does is over when `fence` is reached.
    fn send(&mut self, fence: u64) {
        if self.batch.is_none() {
            return;
        }
        let _ = self.outside();
        if let Some(batch) = self.batch.take() {
            msg![batch.commands.id(), "commit"];
            self.flying.push_back(Flying { commands: batch.commands, fence, chunks: batch.chunks });
        }
    }

    /// Hand over what is encoded of a stream whose instances are all written. They stay with the command
    /// buffer that comes next, because what is still to be encoded reads them too.
    fn send_part(&mut self, fence: u64) -> Result<(), i64> {
        let (chunks, filled) = match &mut self.batch {
            Some(batch) => (core::mem::take(&mut batch.chunks), batch.filled),
            None => return Ok(()),
        };
        self.send(fence);
        let batch = self.batch()?;
        (batch.chunks, batch.filled) = (chunks, filled);
        Ok(())
    }

    /// Whether the open command buffer has enough for the device to begin with.
    fn enough(&self) -> bool {
        self.batch.as_ref().is_some_and(|b| b.instances >= SEND_INSTANCES || b.work >= SEND_WORK || b.bytes >= SEND_BYTES)
    }

    /// Count memory that the open command buffer alone keeps.
    fn holds(&mut self, bytes: u64) {
        if let Some(batch) = &mut self.batch {
            batch.bytes += bytes;
        }
    }
}

const COMPLETED: usize = 4;
const FAILED: usize = 5;

impl Gpu {
    /// The device, for a context that it still runs.
    fn metal(&mut self, context: u64) -> Result<&mut Metal, i64> {
        self.reap();
        self.known(context)?;
        self.metal.as_mut().ok_or(-ESTALE)
    }
    fn known(&self, context: u64) -> Result<(), i64> {
        match () {
            _ if self.contexts.contains(&context) => Ok(()),
            _ if self.lost.contains(&context) => Err(-ESTALE),
            _ => Err(-EINVAL),
        }
    }

    /// See which command buffers are done, and lose the device when one failed.
    fn reap(&mut self) {
        let Some(metal) = &mut self.metal else { return };
        while let Some(first) = metal.flying.front() {
            match msg![first.commands.id(), "status"; usize] {
                FAILED => {
                    pool(|| {
                        let error = msg![first.commands.id(), "error"; Id];
                        eprintln!("BreenGL: the graphics device failed: {}", text(msg![error, "localizedDescription"; Id]));
                    });
                    return self.lose();
                }
                COMPLETED => {
                    let first = metal.flying.pop_front().expect("seen above");
                    self.done = first.fence;
                    metal.spare.extend(first.chunks);
                    metal.spare.truncate(SPARE_CHUNKS);
                }
                _ => return,
            }
        }
    }

    /// The device is gone, with all that it held.
    fn lose(&mut self) {
        if let Some(metal) = &mut self.metal {
            let _ = metal.outside();
        }
        self.metal = None;
        self.lost.extend(self.contexts.drain());
        self.resources.clear();
    }

    fn insert(&mut self, resource: Resource) -> u64 {
        self.handles += 1;
        self.resources.insert(self.handles, resource);
        self.handles
    }

    fn image(&self, handle: u64) -> Result<&Image, i64> {
        match self.resources.get(&handle) {
            Some(Resource::Image(image)) => Ok(image),
            _ => Err(-EINVAL),
        }
    }

    /// An image for a use that reads it, or writes a part of it: what nobody wrote is zeros first.
    fn ready(&mut self, handle: u64) -> Result<Id, i64> {
        let image = match self.resources.get_mut(&handle) {
            Some(Resource::Image(image)) => image,
            _ => return Err(-EINVAL),
        };
        let texture = image.texture.id();
        if core::mem::take(&mut image.fresh) {
            let metal = self.metal.as_mut().ok_or(-ESTALE)?;
            let encoder = metal.pass(texture, Some(0))?;
            msg![encoder.id(), "endEncoding"];
        }
        Ok(texture)
    }

    /// An encoder that draws into `target`.
    fn drawing(&mut self, target: u64, clear: Option<u32>) -> Result<&mut Encoder, i64> {
        let metal = self.metal.as_mut().ok_or(-ESTALE)?;
        let open = metal.batch()?.encoder.as_ref().is_some_and(|open| open.target == target);
        if !open || clear.is_some() {
            let image = match self.resources.get_mut(&target) {
                Some(Resource::Image(image)) => image,
                _ => return Err(-EINVAL),
            };
            let clear = clear.or(core::mem::take(&mut image.fresh).then_some(0));
            image.fresh = false;
            let encoder = metal.pass(image.texture.id(), clear)?;
            let size = [image.width as f32, image.height as f32];
            msg![encoder.id(), "setVertexBytes:length:atIndex:", size.as_ptr(), 8usize, 1usize];
            metal.batch()?.encoder = Some(Encoder { encoder, target, format: image.format, kind: None, texture: 0, buffer: 0, chunk: None, clips: None });
        }
        Ok(metal.batch()?.encoder.as_mut().expect("made above"))
    }

    fn draw(&mut self, target: u64, run: Run) -> Result<(), i64> {
        let texture = if run.texture == 0 { NIL } else { self.ready(run.texture)? };
        let fence = self.fences;
        let format = self.drawing(target, None)?.format;
        let state = self.metal.as_mut().ok_or(-ESTALE)?.state(run.kind, format)?;
        let data = match self.resources.get_mut(&run.buffer) {
            Some(Resource::Buffer(buffer)) => {
                buffer.used = fence;
                buffer.buffer.id()
            }
            _ => NIL,
        };
        let batch = self.metal.as_mut().ok_or(-ESTALE)?.batch()?;
        let chunk = batch.chunks[run.chunk].buffer.id();
        let open = batch.encoder.as_mut().expect("made by `drawing`");
        let encoder = open.encoder.id();
        if open.kind.replace(run.kind) != Some(run.kind) {
            msg![encoder, "setRenderPipelineState:", state];
            open.buffer = 0;
        }
        if open.chunk.replace(run.chunk) != Some(run.chunk) {
            msg![encoder, "setVertexBuffer:offset:atIndex:", chunk, 0usize, 0usize];
            open.buffer = 0;
        }
        if run.texture != 0 && core::mem::replace(&mut open.texture, run.texture) != run.texture {
            msg![encoder, "setFragmentTexture:atIndex:", texture, 0usize];
        }
        // At most 4 KB, which Metal copies.
        let give = |span: Span, at: usize| {
            let words = &self.words[span.0..span.1];
            msg![encoder, "setFragmentBytes:length:atIndex:", words.as_ptr(), size_of_val(words), at];
        };
        if run.kind.pipeline >= PAINT {
            give(run.block, 1);
        }
        if run.kind.clipped && open.clips.replace(run.clips) != Some(run.clips) {
            give(run.clips, 2);
        }
        if run.kind.pipeline == pipeline::TRIANGLE {
            msg![encoder, "setFragmentBuffer:offset:atIndex:", chunk, 0usize, 0usize];
        } else if run.buffer != 0 && core::mem::replace(&mut open.buffer, run.buffer) != run.buffer {
            msg![encoder, "setFragmentBuffer:offset:atIndex:", data, 0usize, 0usize];
        }
        const TRIANGLE_STRIP: usize = 4;
        msg![encoder, "drawPrimitives:vertexStart:vertexCount:instanceCount:baseInstance:", TRIANGLE_STRIP, 0usize, 4usize,
            run.count, run.first];
        Ok(())
    }

    fn copy(&mut self, source: u64, destination: u64, [sx, sy, w, h, dx, dy]: [u32; 6], staged: bool) -> Result<(), i64> {
        let (from, to) = (self.ready(source)?, self.ready(destination)?);
        let format = self.image(destination)?.format;
        let metal = self.metal.as_mut().ok_or(-ESTALE)?;
        let at = |x: u32, y: u32| MtlOrigin { x: x as usize, y: y as usize, z: 0 };
        let size = MtlSize { width: w as usize, height: h as usize, depth: 1 };
        let between = if staged {
            let old = metal.scratch.get(&format).map_or((0, 0), |&(_, w, h)| (w, h));
            if old.0 < w || old.1 < h {
                let (w, h) = (old.0.max(w), old.1.max(h));
                let texture = metal.texture(format, w, h)?;
                metal.scratch.insert(format, (texture, w, h));
            }
            metal.scratch[&format].0.id()
        } else {
            NIL
        };
        metal.copying(|encoder| {
            let copy = |from: Id, a: MtlOrigin, to: Id, b: MtlOrigin| {
                msg![encoder, "copyFromTexture:sourceSlice:sourceLevel:sourceOrigin:sourceSize:toTexture:destinationSlice:destinationLevel:destinationOrigin:",
                    from, 0usize, 0usize, a, size, to, 0usize, 0usize, b];
            };
            if staged {
                copy(from, at(sx, sy), between, at(0, 0));
                copy(between, at(0, 0), to, at(dx, dy));
            } else {
                copy(from, at(sx, sy), to, at(dx, dy));
            }
        })
    }

    fn submit(&mut self, context: u64, words: &[u32]) -> Result<u64, (i64, Refusal)> {
        let none = Refusal { index: 0, error: 0 };
        let failed = |e: i64| (e, none);
        self.metal(context).map_err(failed)?;
        let mut steps = core::mem::take(&mut self.steps);
        steps.clear();
        let mut held = core::mem::take(&mut self.words);
        held.clear();
        let metal = self.metal.as_mut().expect("seen above");
        metal.batch().map_err(failed)?;
        let mut writer = Writer { metal, steps: &mut steps, words: &mut held, block: (0, 0), clips: (0, 0), work: 0, failed: false };
        let before = writer.mark();
        let names = Names(&self.resources);
        let walked = if paints() { abi::stream::walk(words, &names, Blending::InOrder, &mut writer) } else { abi::stream::walk_by::<Fewer>(words, &names, Blending::InOrder, &mut writer) };
        let out_of_memory = writer.failed;
        if walked.is_err() || out_of_memory {
            writer.rewind(before);
        }
        self.words = held;
        match walked {
            Ok(plan) if !out_of_memory => {
                let work = &mut self.work;
                work.submissions += 1;
                work.draws += plan.draws;
                work.instances += plan.instances;
                work.fragment_area += plan.area;
                work.work_estimate += plan.estimate;
            }
            walked => {
                self.steps = steps;
                let refusal = walked.err().unwrap_or(none);
                let error = match refusal.error {
                    _ if out_of_memory => -ENOMEM,
                    abi::stream::error::WORK_LIMIT => -EDQUOT,
                    abi::stream::error::NO_MEMORY => -ENOMEM,
                    _ => -EINVAL,
                };
                return Err((error, refusal));
            }
        }
        self.fences += 1;
        // An encoder that is still open has the clips of the stream before.
        if let Some(open) = self.metal.as_mut().and_then(|m| m.batch.as_mut()).and_then(|b| b.encoder.as_mut()) {
            open.clips = None;
        }
        let mut target = 0;
        let mut result = Ok(());
        for Step { op, work } in steps.drain(..) {
            // A long stream goes to the device in parts. Its own fence is the last part's.
            result = self.part(work, if let Op::Draw(run) = &op { run.count } else { 0 });
            if result.is_err() {
                break;
            }
            result = match op {
                Op::Target(handle) => {
                    target = handle;
                    Ok(())
                }
                Op::Clear(color) => self.drawing(target, Some(color)).map(|_| ()),
                Op::Draw(run) => self.draw(target, run),
                Op::Copy { source, destination, rect, staged } => self.copy(source, destination, rect, staged),
            };
            if result.is_err() {
                break;
            }
        }
        self.steps = steps;
        if let Err(error) = result {
            // A part of it may be encoded, so that no target is as the program believes.
            self.lose();
            return Err((if error == -ENOMEM { error } else { -ESTALE }, none));
        }
        let fence = self.fences;
        self.send_enough(fence);
        Ok(fence)
    }

    /// Count a step of a stream before it is encoded, and send what came before it where that is enough.
    fn part(&mut self, work: u64, instances: usize) -> Result<(), i64> {
        let before = self.fences - 1;
        let metal = self.metal.as_mut().ok_or(-ESTALE)?;
        if metal.enough() {
            metal.send_part(before)?;
            self.land();
        }
        let batch = self.metal.as_mut().ok_or(-ESTALE)?.batch()?;
        batch.work += work;
        batch.instances += instances;
        Ok(())
    }

    /// Send what is open.
    fn send(&mut self, fence: u64) {
        if let Some(metal) = &mut self.metal {
            metal.send(fence);
            self.land();
        }
    }

    /// Send what is open, where it is enough.
    fn send_enough(&mut self, fence: u64) {
        if let Some(metal) = self.metal.as_mut().filter(|metal| metal.enough()) {
            metal.send(fence);
            self.land();
        }
    }

    /// Wait where too much is under way, and see what is done.
    fn land(&mut self) {
        if let Some(metal) = self.metal.as_ref().filter(|metal| metal.flying.len() > FLYING) {
            msg![metal.flying[0].commands.id(), "waitUntilCompleted"];
        }
        self.reap();
    }

    /// The command buffer that reaches `fence`, sent if it was not.
    fn bearer(&mut self, fence: u64) -> Option<Own> {
        let metal = self.metal.as_mut()?;
        if metal.flying.back().is_none_or(|last| last.fence < fence) {
            metal.send(self.fences);
        }
        metal.flying.iter().find(|one| one.fence >= fence).map(|one| one.commands.clone())
    }
}

/// The resources, for the check of a stream.
struct Names<'a>(&'a HashMap<u64, Resource>);
impl Names<'_> {
    fn buffer(&self, handle: u64) -> Option<&Buffer> {
        match self.0.get(&handle) {
            Some(Resource::Buffer(buffer)) => Some(buffer),
            _ => None,
        }
    }
    fn image(&self, handle: u64) -> Option<&Image> {
        match self.0.get(&handle) {
            Some(Resource::Image(image)) => Some(image),
            _ => None,
        }
    }
}
impl Resolver for Names<'_> {
    fn target(&self, handle: u64) -> Option<TargetInfo> {
        self.image(handle).filter(|i| i.kind == kind::TARGET).map(|i| TargetInfo { width: i.width, height: i.height, invalid: false, format: i.format })
    }
    fn source(&self, handle: u64) -> Option<SourceInfo> {
        self.image(handle).map(|i| SourceInfo { width: i.width, height: i.height, format: i.format, invalid: false })
    }
    fn buffer_size(&self, handle: u64) -> Option<u64> {
        self.buffer(handle).map(|b| b.size)
    }
    fn buffer_rect(&self, handle: u64, offset: u64) -> [i32; 4] {
        [0, 4, 8, 12].map(|at| self.buffer_word(handle, offset + at) as i32)
    }
    fn buffer_word(&self, handle: u64, offset: u64) -> u32 {
        match self.buffer(handle) {
            // SAFETY: inside the buffer's memory, which the program writes only under this lock.
            Some(b) if offset + 4 <= b.size => unsafe { b.bytes.add(offset as usize).cast::<u32>().read_unaligned() },
            _ => 0,
        }
    }
}

/// Puts a stream's rectangles where the device reads them, and notes what to encode.
struct Writer<'a> {
    metal: &'a mut Metal,
    steps: &'a mut Vec<Step>,
    words: &'a mut Vec<u32>,
    /// The last `PAINT`'s block and the clips that hold, where there are any.
    block: Span,
    clips: Span,
    /// The work of what comes next.
    work: u64,
    failed: bool,
}
impl Writer<'_> {
    fn batch(&mut self) -> &mut Batch {
        self.metal.batch.as_mut().expect("`submit` made it")
    }
    fn mark(&mut self) -> (usize, usize) {
        let batch = self.batch();
        (batch.chunks.len(), batch.filled)
    }
    fn rewind(&mut self, (chunks, filled): (usize, usize)) {
        let batch = self.batch();
        batch.chunks.truncate(chunks);
        batch.filled = filled;
    }
    /// Whether `rect` meets what the clips cut, or None where nothing of it is left.
    fn cut(&self, rect: [u32; 4]) -> Option<bool> {
        let shapes = self.words[self.clips.0..self.clips.1].get(1..).unwrap_or(&[]);
        let mut cut = false;
        for shape in shapes.chunks_exact(abi::paint::block::SHAPE) {
            match against(shape, rect) {
                None => return None,
                Some(one) => cut |= one,
            }
        }
        Some(cut)
    }
    fn keep(&mut self, words: &[u32]) -> Span {
        let first = self.words.len();
        self.words.extend_from_slice(words);
        (first, self.words.len())
    }

    /// Put an instance where the device reads it, and into the run before it where that can have it.
    fn add(&mut self, kind: Kind, block: Span, [texture, buffer]: [u64; 2], rect: [u32; 4], color: u32, params: [u32; 8], edges: Option<[i64; 9]>) {
        let Some(clipped) = self.cut(rect) else { return };
        let (kind, clips) = (Kind { clipped, ..kind }, if clipped { self.clips } else { (0, 0) });
        // A triangle's edges are nine whole numbers, in the room of the two instances before its own: the
        // device reads both from one chunk.
        const EDGES: usize = 2;
        let before = if edges.is_some() { EDGES } else { 0 };
        let Some((chunk, first, at)) = self.room(before + 1) else { return };
        let mut table = 0;
        if let Some(edges) = edges {
            // SAFETY: 72 bytes in the room of 96, aligned to 16.
            unsafe { at.cast::<[i64; 9]>().write(edges) };
            table = (first * INSTANCE / 8) as u32;
        }
        let first = first + before;
        // SAFETY: in the room just made, aligned as the start of the memory is, which the device does not
        // read before this stream is encoded.
        unsafe { at.add(before).write(Instance { rect: rect.map(|v| v as u16), color, table, params }) };
        let work = self.work;
        let new = Run { kind, block, clips, texture, buffer, chunk, first, count: 1 };
        if let Some(Step { op: Op::Draw(run), work: sum }) = self.steps.last_mut() {
            if (Run { first: run.first + run.count, count: 1, ..*run }) == new && *sum + work <= SEND_WORK {
                run.count += 1;
                *sum += work;
                self.work = 0;
                return;
            }
        }
        self.push(Op::Draw(new));
    }
    fn push(&mut self, op: Op) {
        let work = core::mem::take(&mut self.work);
        self.steps.push(Step { op, work });
    }

    /// Room for `count` instances in a row: their chunk, their index there, and their memory.
    fn room(&mut self, count: usize) -> Option<(usize, usize, *mut Instance)> {
        if self.batch().filled + count > CHUNK {
            let chunk = match self.metal.spare.pop() {
                Some(chunk) => chunk,
                None => match self.metal.shared(CHUNK * INSTANCE) {
                    Ok((buffer, bytes)) => Chunk { buffer, base: bytes.cast() },
                    Err(_) => {
                        self.failed = true;
                        return None;
                    }
                },
            };
            let batch = self.batch();
            batch.chunks.push(chunk);
            batch.filled = 0;
        }
        let batch = self.batch();
        let (chunk, first) = (batch.chunks.len() - 1, batch.filled);
        batch.filled += count;
        // SAFETY: `first` is below the chunk's `CHUNK` instances.
        Some((chunk, first, unsafe { batch.chunks[chunk].base.add(first) }))
    }

}
impl Sink for Writer<'_> {
    fn costs(&mut self, steps: u64) {
        self.work = steps;
    }
    fn target(&mut self, target: u64) {
        self.clips = (0, 0);
        self.push(Op::Target(target));
    }
    fn clips(&mut self, shapes: &[u32]) {
        let count = shapes.len() / abi::paint::block::SHAPE;
        self.words.push(count as u32);
        let (first, last) = self.keep(shapes);
        self.clips = (first - 1, last);
    }
    fn paint(&mut self, source: u32, flags: u32, texture: u64, block: &[u32], rect: [u32; 4]) {
        use abi::paint::flags as f;
        if self.words[self.block.0..self.block.1] != *block {
            self.block = self.keep(block);
        }
        let kind = Kind { pipeline: PAINT + source, moded: flags & f::BLEND != 0, holed: flags & f::HOLE != 0, clipped: false };
        self.add(kind, self.block, [texture, 0], rect, flags, [0; 8], None);
    }
    fn clear(&mut self, color: u32, rect: Option<[u32; 4]>) {
        match rect {
            None => self.push(Op::Clear(color)),
            Some(rect) => self.draw(pipeline::SOLID, color, 0, 0, rect, &[0; 16]),
        }
    }
    fn draw(&mut self, pipeline: u32, color: u32, texture: u64, buffer: u64, rect: [u32; 4], params: &[u32; 16]) {
        let edges = match pipeline {
            pipeline::TRIANGLE => match edges(params) {
                Some(edges) => Some(edges),
                None => return,
            },
            _ => None,
        };
        self.add(plain(pipeline), (0, 0), [texture, buffer], rect, color, core::array::from_fn(|i| params[i]), edges);
    }
    fn copy(&mut self, source: u64, destination: u64, rect: [u32; 6], staged: bool) {
        self.push(Op::Copy { source, destination, rect, staged });
    }
}

/// Whether `rect` meets an edge or a corner of a clip, or None where all of it is outside. A turned clip may meet
/// any.
fn against(shape: &[u32], rect: [u32; 4]) -> Option<bool> {
    let v = |i: usize| f32::from_bits(shape[i]);
    if v(1) != 0.0 || v(3) != 0.0 || v(0) <= 0.0 || v(4) <= 0.0 {
        return Some(true);
    }
    let r = rect.map(|v| v as f32);
    // The rectangle in the clip's space, and a pixel there.
    let (x0, y0, x1, y1) = (v(0) * r[0] + v(2), v(4) * r[1] + v(5), v(0) * r[2] + v(2), v(4) * r[3] + v(5));
    let (px, py) = (1.0 / v(18) + v(0), 1.0 / v(19) + v(4));
    let (left, top, right, bottom) = (v(6), v(7), v(8), v(9));
    if x1 + px < left || x0 - px > right || y1 + py < top || y0 - py > bottom {
        return None;
    }
    if x0 - px < left || x1 + px > right || y0 - py < top || y1 + py > bottom {
        // At an edge that lies between two pixels nothing is cut, and this may still be one.
        let whole = |edge: f32, k: usize, o: usize| { let p = (edge - v(o)) / v(k); p == p.round() && p.abs() < 65_536.0 };
        let aligned = whole(left, 0, 2) && whole(right, 0, 2) && whole(top, 4, 5) && whole(bottom, 4, 5)
            && v(18) * v(0) == 1.0 && v(19) * v(4) == 1.0;
        if !aligned || x0 < left || x1 > right || y0 < top || y1 > bottom {
            return Some(true);
        }
    }
    // A corner without a radius is the box's own.
    let corner = |at: usize, x: bool, y: bool| v(at) > 0.0 && v(at + 1) > 0.0 && x && y;
    Some(corner(10, x0 < left + v(10) + px, y0 < top + v(11) + py) || corner(12, x1 > right - v(12) - px, y0 < top + v(13) + py)
        || corner(14, x1 > right - v(14) - px, y1 > bottom - v(15) - py) || corner(16, x0 < left + v(16) + px, y1 > bottom - v(17) - py))
}

/// A triangle's edges, turned so that its inside is positive: a, b, and c of each, where a pixel (x, y)
/// belongs to it if `a * x + b * y + c >= 0` for all three. None when it has no area.
///
/// Twice the edge function at the pixel's center is a whole number. An edge that is neither a top nor a
/// left one leaves its own points out, which is one less in `c`. The pixels of a target keep the first
/// two terms below 2^49, so that `c` may stop at 2^60 with no sign changed.
fn edges(params: &[u32; 16]) -> Option<[i64; 9]> {
    let mut v: [[i128; 2]; 3] = core::array::from_fn(|i| [0, 1].map(|k| i128::from(params[2 * i + k] as i32)));
    let area = (v[1][0] - v[0][0]) * (v[2][1] - v[0][1]) - (v[1][1] - v[0][1]) * (v[2][0] - v[0][0]);
    if area == 0 {
        return None;
    }
    if area < 0 {
        v.swap(1, 2);
    }
    let mut out = [0; 9];
    for i in 0..3 {
        let (a, b) = (v[i], v[(i + 1) % 3]);
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let inclusive = dy < 0 || (dy == 0 && dx > 0);
        let c = dx * (1 - 2 * a[1]) - dy * (1 - 2 * a[0]) - i128::from(!inclusive);
        out[3 * i] = (-2 * dy) as i64;
        out[3 * i + 1] = (2 * dx) as i64;
        out[3 * i + 2] = c.clamp(-(1 << 60), 1 << 60) as i64;
    }
    Some(out)
}

/// Make `call` again for as long as a signal ends it. None does here.
pub fn uninterrupted(mut call: impl FnMut() -> i64) -> i64 {
    call()
}

/// A context: submissions, in order. The bits of the pipelines that it will use are for a system that
/// prepares them ahead.
pub fn context_create_for(_pipelines: u32) -> Result<u64, i64> {
    let mut gpu = gpu();
    gpu.reap();
    if gpu.metal.is_none() {
        gpu.metal = Some(Metal::new()?);
    }
    gpu.handles += 1;
    let handle = gpu.handles;
    gpu.contexts.insert(handle);
    Ok(handle)
}

pub fn context_destroy(handle: u64) -> i64 {
    let mut gpu = gpu();
    if gpu.contexts.remove(&handle) || gpu.lost.remove(&handle) { 0 } else { -EINVAL }
}

fn image_create(kind: u32, format: u32, width: u32, height: u32) -> Result<u64, i64> {
    let side = 1..=abi::limits::SIDE;
    if !side.contains(&width) || !side.contains(&height) || format::bytes(format) == 0 || (kind == kind::TARGET && format == format::R8) {
        return Err(-EINVAL);
    }
    #[cfg(feature = "watch")]
    watch::refused()?;
    let mut gpu = gpu();
    if gpu.metal.is_none() {
        gpu.metal = Some(Metal::new()?);
    }
    let texture = pool(|| gpu.metal.as_ref().expect("made above").texture(format, width, height))?;
    let handle = gpu.insert(Resource::Image(Image { texture, kind, format, width, height, fresh: true }));
    #[cfg(feature = "watch")]
    watch::note(|| watch::Sent::Image { handle, target: kind == kind::TARGET, format, width, height });
    Ok(handle)
}

/// A target, which draws go into, all zeros.
pub fn target_create(format: u32, width: u32, height: u32) -> Result<u64, i64> {
    image_create(kind::TARGET, format, width, height)
}

/// A texture, which draws read, all zeros.
pub fn texture_create(format: u32, width: u32, height: u32) -> Result<u64, i64> {
    image_create(kind::TEXTURE, format, width, height)
}

/// A buffer of `size` bytes, all zeros.
pub fn buffer_create(size: u64) -> Result<u64, i64> {
    if size == 0 || size > abi::limits::BUFFER_BYTES {
        return Err(-EINVAL);
    }
    #[cfg(feature = "watch")]
    watch::refused()?;
    let mut gpu = gpu();
    if gpu.metal.is_none() {
        gpu.metal = Some(Metal::new()?);
    }
    let (buffer, bytes) = pool(|| gpu.metal.as_ref().expect("made above").shared(size as usize))?;
    let handle = gpu.insert(Resource::Buffer(Buffer { buffer, bytes, size, used: 0 }));
    #[cfg(feature = "watch")]
    watch::note(|| watch::Sent::Buffer { handle, size });
    Ok(handle)
}

/// Let go of a resource. The device keeps what it still needs of it.
pub fn resource_destroy(handle: u64) -> i64 {
    pool(|| {
        let mut gpu = gpu();
        // An encoder may be open on it, and its name must not come to mean another.
        if let Some(metal) = &mut gpu.metal {
            if metal.batch.as_ref().is_some_and(|batch| batch.encoder.as_ref().is_some_and(|open| open.target == handle)) {
                let _ = metal.outside();
            }
        }
        let bytes = match gpu.resources.remove(&handle) {
            Some(Resource::Image(image)) => image_bytes(&image),
            Some(Resource::Buffer(buffer)) => buffer.size,
            None => return -EINVAL,
        };
        #[cfg(feature = "watch")]
        watch::note(|| watch::Sent::Gone(handle));
        // The open command buffer may be what keeps it.
        gpu.keep(bytes);
        0
    })
}

fn image_bytes(image: &Image) -> u64 {
    u64::from(image.width) * u64::from(image.height) * u64::from(format::bytes(image.format))
}

/// Write `rect` (`x, y, width, height`) of a texture from rows of `pixels` that are `stride` bytes
/// apart, or the bytes from `x` to `x + width` of a buffer. Draws submitted before still see the old
/// content.
pub fn upload(context: u64, resource: u64, rect: [u32; 4], pixels: &[u8], stride: u32, source: u32, purpose: u32) -> (i64, Upload) {
    let result = pool(|| {
        #[cfg(feature = "watch")]
        watch::refused()?;
        let mut gpu = gpu();
        gpu.upload(context, resource, rect, pixels, stride as usize, source)?;
        #[cfg(feature = "watch")]
        watch::note(|| {
            let row = (rect[2] * abi::upload_source::bytes(source)) as usize;
            let pixels = pixels.chunks(stride as usize).take(rect[3] as usize).flat_map(|r| &r[..row]).copied().collect();
            watch::Sent::Upload { resource, rect, pixels, source }
        });
        let bytes = u64::from(rect[2]) * u64::from(rect[3]) * u64::from(abi::upload_source::bytes(source));
        if purpose == abi::purpose::FIXTURE { gpu.work.uploads_fixture += bytes } else { gpu.work.uploads_image += bytes }
        Ok(())
    });
    (result.err().unwrap_or(0), Upload)
}

impl Gpu {
    /// Count memory that only the open command buffer keeps, and send that one where it is enough.
    fn keep(&mut self, bytes: u64) {
        if let Some(metal) = &mut self.metal {
            metal.holds(bytes);
        }
        self.send_enough(self.fences);
    }

    fn upload(&mut self, context: u64, handle: u64, [x, y, w, h]: [u32; 4], pixels: &[u8], stride: usize, source: u32) -> Result<(), i64> {
        self.metal(context)?;
        let row = w as usize * abi::upload_source::bytes(source) as usize;
        let inside = |width: u64, height: u64| {
            w > 0 && h > 0 && u64::from(x) + u64::from(w) <= width && u64::from(y) + u64::from(h) <= height
                && row > 0 && stride >= row && pixels.len() >= stride * (h as usize - 1) + row
        };
        let metal = self.metal.as_ref().expect("seen above");
        match self.resources.get_mut(&handle) {
            Some(Resource::Buffer(buffer)) => {
                if !abi::upload_source::fits(source, kind::BUFFER, 0) || !inside(buffer.size, 1) {
                    return Err(-EINVAL);
                }
                let mut old = 0;
                if buffer.used > self.done {
                    old = buffer.size;
                    // The device may still read it: it keeps the old memory, and this is new.
                    let (new, bytes) = metal.shared(buffer.size as usize)?;
                    // SAFETY: two pieces of memory of that size.
                    unsafe { core::ptr::copy_nonoverlapping(buffer.bytes, bytes, buffer.size as usize) };
                    (buffer.buffer, buffer.bytes, buffer.used) = (new, bytes, 0);
                }
                // SAFETY: inside the buffer, and no submission under way reads this memory.
                unsafe { core::ptr::copy_nonoverlapping(pixels.as_ptr(), buffer.bytes.add(x as usize), row) };
                // An open encoder has the old memory bound.
                if let Some(open) = self.metal.as_mut().and_then(|m| m.batch.as_mut()).and_then(|b| b.encoder.as_mut()) {
                    open.buffer = 0;
                }
                self.keep(old);
                Ok(())
            }
            Some(Resource::Image(image)) => {
                if !abi::upload_source::fits(source, image.kind, image.format) || !inside(image.width.into(), image.height.into()) {
                    return Err(-EINVAL);
                }
                let (format, whole) = (image.format, [x, y, w, h] == [0, 0, image.width, image.height]);
                let size = format::bytes(format) as usize;
                let wide = w as usize * size;
                let (staging, bytes) = metal.shared(wide * h as usize)?;
                // SAFETY: the memory just made, of that size, which nobody else has.
                let out = unsafe { core::slice::from_raw_parts_mut(bytes, wide * h as usize) };
                for (to, from) in out.chunks_exact_mut(wide).zip(pixels.chunks(stride)) {
                    match (source, format) {
                        (abi::upload_source::B8G8R8A8, format::B8G8R8A8) | (abi::upload_source::R8G8B8A8, format::R8G8B8A8)
                        | (abi::upload_source::R8, format::R8) => to.copy_from_slice(&from[..wide]),
                        _ => {
                            let step = abi::upload_source::bytes(source) as usize;
                            for (to, from) in to.chunks_exact_mut(size).zip(from.chunks_exact(step)) {
                                let [b, g, r, a] = abi::upload_source::channels(source, from);
                                to.copy_from_slice(&if format == format::R8G8B8A8 { [r, g, b, a] } else { [b, g, r, a] });
                            }
                        }
                    }
                }
                if whole {
                    image.fresh = false;
                }
                let texture = self.ready(handle)?;
                self.fences += 1;
                self.metal.as_mut().expect("seen above").copying(|encoder| {
                    msg![encoder, "copyFromBuffer:sourceOffset:sourceBytesPerRow:sourceBytesPerImage:sourceSize:toTexture:destinationSlice:destinationLevel:destinationOrigin:",
                        staging.id(), 0usize, wide, wide * h as usize, MtlSize { width: w as usize, height: h as usize, depth: 1 },
                        texture, 0usize, 0usize, MtlOrigin { x: x as usize, y: y as usize, z: 0 }];
                })?;
                self.keep((wide * h as usize) as u64);
                Ok(())
            }
            None => Err(-EINVAL),
        }
    }
}

/// All that went to the device, in its order, for a test that computes the same again, and a device that refuses some of it.
#[cfg(feature = "watch")]
pub mod watch {
    use std::sync::Mutex;

    pub enum Sent {
        Image { handle: u64, target: bool, format: u32, width: u32, height: u32 },
        Buffer { handle: u64, size: u64 },
        /// Rows without anything between them.
        Upload { resource: u64, rect: [u32; 4], pixels: Vec<u8>, source: u32 },
        Stream(Vec<u32>),
        Gone(u64),
    }
    static ALL: Mutex<Option<Vec<Sent>>> = Mutex::new(None);
    /// The requests so far, which of them is the first to be refused, how many are, and with what.
    static REFUSED: Mutex<(u64, u64, u64, i64)> = Mutex::new((0, u64::MAX, 0, 0));

    /// Count the requests for images, buffers, uploads, and streams from here on, and refuse `count` of them from
    /// the one with the number `first`.
    pub fn refuse(first: u64, count: u64, error: i64) {
        *REFUSED.lock().unwrap() = (0, first, count, error);
    }
    /// How many requests came since.
    pub fn asked() -> u64 {
        REFUSED.lock().unwrap().0
    }
    pub(super) fn refused() -> Result<(), i64> {
        let mut all = REFUSED.lock().unwrap();
        let (number, first, count, error) = *all;
        all.0 += 1;
        if number >= first && number - first < count { Err(error) } else { Ok(()) }
    }

    pub(super) fn note(what: impl FnOnce() -> Sent) {
        if let Some(all) = &mut *ALL.lock().unwrap() {
            all.push(what());
        }
    }
    /// What came since the last time. It begins with the first call.
    pub fn take() -> Vec<Sent> {
        ALL.lock().unwrap().replace(Vec::new()).unwrap_or_default()
    }
}

/// Check `stream` and draw it. A refusal names the command and the reason, and draws nothing.
pub fn submit(context: u64, stream: &[u32]) -> (i64, Submit) {
    #[cfg(feature = "watch")]
    if let Err(error) = watch::refused() {
        return (error, Submit::default());
    }
    match pool(|| gpu().submit(context, stream)) {
        Ok(fence) => {
            #[cfg(feature = "watch")]
            watch::note(|| watch::Sent::Stream(stream.to_vec()));
            (0, Submit { fence, ..Submit::default() })
        }
        Err((error, refusal)) => (error, Submit { fence: 0, error_index: refusal.index, error: refusal.error }),
    }
}

/// Wait until the device has reached `fence`, for at most `timeout_ns`.
pub fn wait(context: u64, fence: u64, timeout_ns: u64) -> (i64, Wait) {
    let result = pool(|| {
        let bearer = {
            let mut gpu = gpu();
            gpu.known(context)?;
            if fence > gpu.fences {
                return Err(-EINVAL);
            }
            gpu.reap();
            gpu.known(context)?;
            if fence <= gpu.done { None } else { gpu.bearer(fence) }
        };
        // The lock is free while this thread waits.
        if let Some(commands) = bearer {
            if !finished(commands.id(), timeout_ns) {
                return Err(-ETIMEDOUT);
            }
        }
        let mut gpu = gpu();
        gpu.reap();
        gpu.known(context)
    });
    (result.err().unwrap_or(0), Wait::default())
}

fn finished(commands: Id, timeout_ns: u64) -> bool {
    if timeout_ns == u64::MAX {
        msg![commands, "waitUntilCompleted"];
        return true;
    }
    let began = std::time::Instant::now();
    loop {
        if msg![commands, "status"; usize] >= COMPLETED {
            return true;
        }
        if began.elapsed().as_nanos() >= timeout_ns.into() {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_micros(50));
    }
}

/// Copy `rect` (`x, y, width, height`) of a target or texture into rows of `pixels` that are `stride` bytes
/// apart, once all that was submitted before is drawn. Colors are in the order B, G, R, A, whatever the
/// order in the device.
pub fn readback(target: u64, rect: [u32; 4], pixels: &mut [u8], stride: u32, _record: &mut [u8; abi::record::SIZE]) -> i64 {
    pool(|| gpu().readback(target, rect, pixels, stride as usize)).err().unwrap_or(0)
}

impl Gpu {
    fn readback(&mut self, target: u64, [x, y, w, h]: [u32; 4], pixels: &mut [u8], stride: usize) -> Result<(), i64> {
        let image = self.image(target)?;
        let format = image.format;
        let wide = w as usize * format::bytes(format) as usize;
        let inside = w > 0 && h > 0 && u64::from(x) + u64::from(w) <= image.width.into() && u64::from(y) + u64::from(h) <= image.height.into();
        if !inside || stride < wide || pixels.len() < stride * (h as usize - 1) + wide {
            return Err(-EINVAL);
        }
        let texture = self.ready(target)?;
        let metal = self.metal.as_mut().ok_or(-ESTALE)?;
        let (buffer, bytes) = metal.shared(wide * h as usize)?;
        metal.copying(|encoder| {
            msg![encoder, "copyFromTexture:sourceSlice:sourceLevel:sourceOrigin:sourceSize:toBuffer:destinationOffset:destinationBytesPerRow:destinationBytesPerImage:",
                texture, 0usize, 0usize, MtlOrigin { x: x as usize, y: y as usize, z: 0 },
                MtlSize { width: w as usize, height: h as usize, depth: 1 }, buffer.id(), 0usize, wide, wide * h as usize];
        })?;
        self.fences += 1;
        let fence = self.fences;
        let commands = self.bearer(fence).ok_or(-ESTALE)?;
        msg![commands.id(), "waitUntilCompleted"];
        self.reap();
        if self.done < fence {
            return Err(-ESTALE);
        }
        // SAFETY: the memory just made, of that size, which the device has finished with.
        let read = unsafe { core::slice::from_raw_parts(bytes, wide * h as usize) };
        for (to, from) in pixels.chunks_mut(stride).zip(read.chunks_exact(wide)) {
            to[..wide].copy_from_slice(from);
            if format == format::R8G8B8A8 {
                to[..wide].chunks_exact_mut(4).for_each(|pixel| pixel.swap(0, 2));
            }
        }
        Ok(())
    }
}

/// Show a target on the whole screen: a window's compositor does that here, and nobody else.
pub fn present(_context: u64, _target: u64) -> (i64, Present) {
    (-EPERM, Present::default())
}

/// The screen of the window used last, or the main one.
pub fn current_mode() -> Result<Mode, i64> {
    Ok(super::desktop::mode())
}

/// That screen with one and with two device pixels to the logical unit.
pub fn modes() -> (i64, Modes) {
    let now = super::desktop::mode();
    let mut modes = Modes { current: now.scale - 1, count: 2, ..Modes::default() };
    for (i, mode) in modes.modes.iter_mut().take(2).enumerate() {
        *mode = Mode { scale: i as u32 + 1, ..now };
    }
    (0, modes)
}

/// The scale of surfaces that are made for no window. Windows take their screen's.
pub fn set_mode(index: u32) -> i64 {
    if index > 1 {
        return -EINVAL;
    }
    super::desktop::set_scale(index + 1);
    0
}

/// Copy a window's target into the next picture of its `CAMetalLayer`, and show it. With `together` the
/// picture appears with the changes of the same turn of AppKit, as while a window is resized. False when
/// the layer has no picture free: nobody sees the window.
pub(super) fn show(target: u64, layer: Id, together: bool) -> Result<bool, i64> {
    pool(|| {
        {
            let mut gpu = gpu();
            gpu.reap();
            gpu.image(target).map_err(|_| -ESTALE)?;
            let device = gpu.metal.as_ref().ok_or(-ESTALE)?.device.id();
            if msg![layer, "device"; Id] != device {
                msg![layer, "setDevice:", device];
            }
        }
        // This can wait for the screen, so the lock is free meanwhile.
        let drawable = msg![layer, "nextDrawable"; Id];
        if drawable.is_null() {
            return Ok(false);
        }
        let picture = msg![drawable, "texture"; Id];
        let mut gpu = gpu();
        let texture = gpu.ready(target)?;
        let (width, height) = {
            let image = gpu.image(target)?;
            (image.width as usize, image.height as usize)
        };
        let size = MtlSize {
            width: width.min(msg![picture, "width"; usize]),
            height: height.min(msg![picture, "height"; usize]),
            depth: 1,
        };
        let metal = gpu.metal.as_mut().ok_or(-ESTALE)?;
        metal.copying(|encoder| {
            let zero = MtlOrigin::default();
            msg![encoder, "copyFromTexture:sourceSlice:sourceLevel:sourceOrigin:sourceSize:toTexture:destinationSlice:destinationLevel:destinationOrigin:",
                texture, 0usize, 0usize, zero, size, picture, 0usize, 0usize, zero];
        })?;
        let commands = metal.batch()?.commands.clone();
        if !together {
            msg![commands.id(), "presentDrawable:", drawable];
        }
        gpu.fences += 1;
        let fence = gpu.fences;
        gpu.send(fence);
        if together {
            msg![commands.id(), "waitUntilScheduled"];
            msg![drawable, "present"];
        }
        Ok(true)
    })
}

/// Copy what two targets of one window have in common, from the old one to the new.
pub(super) fn carry_over(from: u64, to: u64) -> Result<(), i64> {
    pool(|| {
        let mut gpu = gpu();
        let (a, b) = (gpu.image(from)?, gpu.image(to)?);
        let (w, h) = (a.width.min(b.width), a.height.min(b.height));
        gpu.fences += 1;
        gpu.copy(from, to, [0, 0, w, h, 0, 0], false)
    })
}

/// Send what is drawn so far, for the device to begin.
pub(super) fn flush() {
    let mut gpu = gpu();
    let fence = gpu.fences;
    pool(|| gpu.send(fence));
}

/// What an error of the device does, for tests: everything of it is gone.
#[doc(hidden)]
pub fn lose_device() {
    gpu().lose();
}

/// The names of the GPU, and how much memory its textures and buffers have.
pub fn about() -> (String, u64) {
    let gpu = gpu();
    gpu.metal.as_ref().map_or_else(Default::default, |metal| {
        pool(|| (text(msg![metal.device.id(), "name"; Id]), msg![metal.device.id(), "currentAllocatedSize"; u64]))
    })
}
