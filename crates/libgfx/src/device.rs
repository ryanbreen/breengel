//! The process's BGL context and the static tables uploaded into it once per context
//! (docs/breengel.md section 7).
//!
//! GPU handles are not inherited across `fork`, so a child that draws gets a context of its
//! own; the parent's handles are abandoned in the child without being destroyed there.

use alloc::vec::Vec;
use bgl::{Context, Fence};
use core::sync::atomic::{AtomicU64, Ordering};
use breengel_system::{process, slot::{Held, Slot}};

pub(crate) struct Device {
    pub(crate) context: Context,
    requirements: u32,
    /// Textures holding a declared table, by `Table`.
    tables: [Option<Table>; TABLES],
    /// The bytes this context uploaded from declared tables and crossing geometry, its only
    /// uploads, as the core counts them.
    pub(crate) declared: u64,
}

/// A static table's texture and its glyph cell size.
#[derive(Clone, Copy)]
pub(crate) struct Table {
    pub(crate) texture: u64,
    pub(crate) cell_w: u32,
    pub(crate) cell_h: u32,
    /// The bytes its upload read.
    pub(crate) uploaded: u64,
}

pub(crate) const TABLES: usize = 6;

struct State { device: Option<Device>, kept: Kept }

static SLOT: Slot<State> = Slot::new(State::new());

impl State {
    const fn new() -> State { State { device: None, kept: Kept::new() } }
}

/// The draws a `Surface::batch` has made and not sent yet, all into one target. Everything
/// else the process does with its device sends them first (`with`), and so does destroying a
/// surface or texture (`settle`): a kept draw samples what its source held when it was drawn.
struct Kept {
    target: u64,
    width: u32,
    height: u32,
    /// Each draw's scissor and commands.
    segments: Vec<Vec<u32>>,
    /// Whether the last of them left round clips.
    rounded: bool,
    /// What became of the draws sent, until their surface's batch asks.
    sent: Vec<Sent>,
}

struct Sent { target: u64, fence: Option<Fence>, error: Option<i64> }

/// The most draws one submission carries, far below SUBMIT's draw cap.
const KEPT_DRAWS: usize = 1024;

impl Kept {
    const fn new() -> Kept {
        Kept { target: 0, width: 0, height: 0, segments: Vec::new(), rounded: false, sent: Vec::new() }
    }

    /// Send the kept draws on `context`. Returns whether the core no longer runs it (`lost`).
    fn send(&mut self, context: &mut Context) -> bool {
        let segments = core::mem::take(&mut self.segments);
        if segments.is_empty() { return false; }
        let mut last = None;
        let result = crate::surface::send_batch(&segments, &mut |words| {
            context.begin(self.target, self.width, self.height);
            context.append(words);
            let sent = context.submit().inspect_err(|_| context.discard());
            crate::surface::count_submission();
            sent.map(|fence| last = Some(fence))
        });
        let at = self.sent.iter().position(|s| s.target == self.target).unwrap_or_else(|| {
            self.sent.push(Sent { target: self.target, fence: None, error: None });
            self.sent.len() - 1
        });
        let sent = &mut self.sent[at];
        sent.fence = last.or(sent.fence);
        sent.error = sent.error.or(result.err());
        result.is_err_and(lost)
    }
}

/// Whether `error` says that the context is of no more use: it is gone (ESTALE), or what it did
/// failed on the device (EIO).
pub(crate) fn lost(error: i64) -> bool {
    use breengel_system::gpu::abi::errno::{EIO, ESTALE};
    error == -ESTALE || error == -EIO
}

/// The contexts this process has lost and replaced.
static LOSSES: AtomicU64 = AtomicU64::new(0);
pub(crate) fn losses() -> u64 { LOSSES.load(Ordering::Relaxed) }

/// Let go of the slot's lost context; the next use of the device makes a new one.
fn give_up(slot: &mut Option<Device>) {
    if slot.take().is_some() { LOSSES.fetch_add(1, Ordering::Relaxed); }
}

/// Wait for `fence` of this process's context. When the context is lost with it, or was
/// replaced since, that is ESTALE, and the next draw is made in a new one.
pub(crate) fn wait(fence: Fence) -> Result<(), i64> {
    use breengel_system::gpu::abi::errno::{EINVAL, ESTALE};
    let error = match fence.wait(u64::MAX) {
        Ok(()) => return Ok(()),
        Err(error) => error,
    };
    let mut held = hold()?;
    let slot = &mut held.device;
    let here = slot.as_ref().is_some_and(|device| device.context.handle() == fence.context());
    if here && lost(error) { give_up(slot); }
    Err(if !here && error == -EINVAL { -ESTALE } else { error })
}

/// When a use of the device sends the kept draws first.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Order {
    /// Before it: it may change or destroy what they sample.
    AfterKept,
    /// Only if they draw into another target: it adds to this one's.
    With(u64),
    /// Not at all: it neither draws nor changes a resource they name.
    Aside,
}

/// The calling process's id, or 0 when it cannot be read.
pub(crate) fn pid() -> u64 {
    process::getpid().map(|p| p.raw()).unwrap_or(0)
}

/// Run `f` with this process's device, creating its context on first use (or first use
/// after `fork`). A context that the core no longer runs (`lost`) is replaced on the next call.
pub(crate) fn with<R>(f: impl FnOnce(&mut Device) -> Result<R, i64>) -> Result<R, i64> {
    with_requirements(None, f)
}

pub(crate) fn with_requirements<R>(requirements: Option<u32>,
    f: impl FnOnce(&mut Device) -> Result<R, i64>,
) -> Result<R, i64> {
    run(requirements, Order::AfterKept, |device, _| f(device))
}

/// As `with`, leaving a batch's kept draws kept: for an `f` that only reads the device, or
/// makes a resource no kept draw names.
pub(crate) fn aside<R>(f: impl FnOnce(&mut Device) -> Result<R, i64>) -> Result<R, i64> {
    run(None, Order::Aside, |device, _| f(device))
}

/// Lock this process's slot, as empty as a new one when a fork copied it: the parent's handles are
/// not the child's.
fn hold() -> Result<Held<'static, State>, i64> {
    match pid() {
        0 => Err(-breengel_system::gpu::abi::errno::EIO),
        me => Ok(SLOT.hold(me, |_| State::new())),
    }
}

fn run<R>(requirements: Option<u32>, order: Order,
    f: impl FnOnce(&mut Device, &mut Kept) -> Result<R, i64>,
) -> Result<R, i64> {
    let mut held = hold()?;
    let State { device: slot, kept } = &mut *held;
    let make = |slot: &mut Option<Device>| -> Result<(), i64> {
        if slot.is_none() {
            let requirements = requirements.unwrap_or(0);
            *slot = Some(Device { context: Context::for_pipelines(requirements)?, requirements,
                tables: [None; TABLES], declared: 0 });
        }
        Ok(())
    };
    make(slot)?;
    let first = match order {
        Order::AfterKept => true,
        Order::With(target) => kept.target != target,
        Order::Aside => false,
    };
    if first && slot.as_mut().is_some_and(|device| kept.send(&mut device.context)) {
        give_up(slot);
        make(slot)?;
    }
    let device = slot.as_mut().expect("device made above");
    if requirements.is_some_and(|r| r != device.requirements) {
        return Err(-breengel_system::gpu::abi::errno::EINVAL);
    }
    let result = f(device, kept);
    if result.as_ref().err().is_some_and(|&error| lost(error)) { give_up(slot); }
    result
}

/// Keep one draw into `target`, under the scissor `clip`, for the batch open on it.
#[allow(clippy::too_many_arguments)]
pub(crate) fn keep(target: u64, width: u32, height: u32, origin: [i32; 2], clip: [i32; 4], rounds: &[[u32; bgl::paint::block::SHAPE]],
    draw: impl FnOnce(&mut Context),
) -> Result<(), i64> {
    run(None, Order::With(target), |device, kept| {
        let context = &mut device.context;
        context.begin(target, width, height);
        context.set_origin(origin);
        let start = context.commands().len();
        // The whole target's scissor too, so that each kept draw sets its own clip.
        context.set_clip(clip);
        if !rounds.is_empty() || (kept.rounded && !kept.segments.is_empty()) {
            context.round_clips(rounds);
        }
        kept.rounded = !rounds.is_empty();
        draw(context);
        (kept.target, kept.width, kept.height) = (target, width, height);
        kept.segments.push(context.commands()[start..].to_vec());
        context.discard();
        if kept.segments.len() >= KEPT_DRAWS && kept.send(context) {
            return Err(-breengel_system::gpu::abi::errno::ESTALE);
        }
        Ok(())
    })
}

/// Send what the batch open on `target` kept: the fence of its last submission, and the first
/// error of any of them.
pub(crate) fn finish(target: u64) -> (Option<Fence>, Option<i64>) {
    let sent = run(None, Order::AfterKept, |_, kept| {
        Ok(kept.sent.iter().position(|s| s.target == target).map(|at| kept.sent.swap_remove(at)))
    });
    match sent {
        Ok(sent) => sent.map_or((None, None), |s| (s.fence, s.error)),
        Err(e) => (None, Some(e)),
    }
}

/// Send any kept draws: the caller is about to destroy a resource they may sample.
pub(crate) fn settle() {
    let Ok(mut held) = hold() else { return };
    let State { device: slot, kept } = &mut *held;
    if slot.as_mut().is_some_and(|device| kept.send(&mut device.context)) { give_up(slot); }
}

impl Drop for Device {
    fn drop(&mut self) {
        for table in self.tables.iter_mut().filter_map(Option::take) {
            let _ = breengel_system::gpu::resource_destroy(table.texture);
        }
    }
}

impl Device {
    /// The texture of table `index`, made by `make` (which uploads it) the first time.
    pub(crate) fn table(
        &mut self,
        index: usize,
        make: impl FnOnce(&Context) -> Result<Table, i64>,
    ) -> Result<Table, i64> {
        if let Some(t) = self.tables[index] {
            return Ok(t);
        }
        let t = make(&self.context)?;
        self.tables[index] = Some(t);
        self.declared += t.uploaded;
        Ok(t)
    }
}

/// End this process's renderer lifetime after its surfaces and caches are dropped.
pub(crate) fn retire() {
    let mut held = SLOT.hold(pid(), |_| State::new());
    *held = State::new();
}
