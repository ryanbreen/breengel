//! The words that BreenGL's other systems take, and the kernel's own: a command stream that both take has to
//! mean the same in both, and so do the numbers of events and of a window's state. BreenGL refuses more: a
//! source rectangle that leaves its texture, where the kernel leaves out the pixels that have no texel, and a
//! stream whose commands cost more than the kernel counts.
use breengel_stream as ours;
use breengel_system::{gpu::abi as kernel, window::abi as window};

#[allow(dead_code)]
#[path = "../../../crates/system/src/window_abi.rs"]
mod window_abi;

const TARGET: u64 = 1 << 32 | 7;
const TEXTURE: u64 = 1 << 33 | 9;
const BUFFER: u64 = 1 << 34 | 11;

macro_rules! resolver {
    ($name:ident, $stream:path) => {
        struct $name;
        const _: () = {
            use $stream as s;
            impl s::Resolver for $name {
                fn target(&self, handle: u64) -> Option<s::TargetInfo> {
                    (handle == TARGET).then_some(s::TargetInfo { width: 640, height: 480, invalid: false, format: 0 })
                }
                fn source(&self, handle: u64) -> Option<s::SourceInfo> {
                    (handle == TEXTURE).then_some(s::SourceInfo { width: 64, height: 32, format: 0, invalid: false })
                }
                fn buffer_size(&self, handle: u64) -> Option<u64> {
                    (handle == BUFFER).then_some(4096)
                }
                fn buffer_rect(&self, _buffer: u64, _offset: u64) -> [i32; 4] {
                    [3, 4, 50, 60]
                }
            }
        };
    };
}
resolver!(Ours, ours::stream);
resolver!(Kernel, kernel::stream);

macro_rules! commands {
    ($abi:path) => {{
        use $abi::{draw, stream::encode};
        let mut out = Vec::new();
        encode::begin(&mut out, TARGET);
        encode::clear(&mut out, 0xff20_4060);
        encode::draw(&mut out, 0, 0xff00_ff00, &[[0, 0, 10, 10], [-5, 20, 700, 30]]);
        encode::draw_buffer(&mut out, 0, 0xff00_00ff, BUFFER, 16, 3);
        encode::copy(&mut out, TEXTURE, [1, 2, 20, 10], TARGET, [30, 40]);
        encode::draw_sampled(&mut out, 1, TEXTURE, &[[5, 5, 40, 30, 0, 0]]);
        let mut with = |pipeline: u32, texture: u64, params: &[u32]| {
            let mut p = [0; 16];
            p[..params.len()].copy_from_slice(params);
            let instances = [draw::Instance { rect: [100, 100, 130, 120], params: p }, draw::Instance { rect: [132, 100, 162, 120], params: p }];
            draw::encode(&mut out, pipeline, 0xff80_8080, texture, 0, 0, &instances);
        };
        with(1, TEXTURE, &[0u32.wrapping_sub(100), 0u32.wrapping_sub(100)]);
        with(10, 0, &[100, 100, 129, 119]);
        with(11, 0, &[115, 110, 9]);
        with(13, 0, &[100, 100, 30, 20, 5]);
        with(15, 0, &[100, 100, 129, 100, 110, 119]);
        out
    }};
}

#[test]
fn both_validators_take_and_refuse_the_same_streams() {
    let words = commands!(breengel_stream);
    assert_eq!(words, commands!(breengel_system::gpu::abi), "the encoders write the same words");
    let plan = ours::stream::validate(&words[..], &Ours).expect("a stream to begin with");
    let other = kernel::stream::validate(&words[..], &Kernel).expect("a stream to begin with");
    assert_eq!((plan.commands, plan.draws, plan.instances, plan.area, plan.drawn), (other.commands, other.draws, other.instances, other.area, other.drawn));

    // One word of it is another: what the kernel refuses is refused here, for the same command or an earlier one.
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    let mut next = |below: usize| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (seed >> 33) as usize % below
    };
    let (mut taken, mut refused, mut stricter) = (0, 0, 0);
    for _ in 0..50_000 {
        let mut changed = words.clone();
        let at = next(changed.len());
        changed[at] = match next(4) {
            0 => next(24) as u32,
            1 => changed[at] ^ 1 << next(32),
            2 => 0u32.wrapping_sub(next(1000) as u32),
            _ => next(1 << 20) as u32,
        };
        let a = ours::stream::validate(&changed[..], &Ours).map(|p| (p.area, p.drawn));
        let b = kernel::stream::validate(&changed[..], &Kernel).map(|p| (p.area, p.drawn)).map_err(|e| e.index);
        let more = a.as_ref().err().filter(|e| matches!(e.error, ours::stream::error::SOURCE_RECT | ours::stream::error::WORK_LIMIT));
        if let Some(refusal) = more {
            assert!(b.err().is_none_or(|index| refusal.index <= index), "word {at} is {:#x}", changed[at]);
            stricter += 1;
            continue;
        }
        let a = a.map_err(|e| e.index);
        assert_eq!(a, b, "word {at} is {:#x}", changed[at]);
        if a.is_ok() { taken += 1 } else { refused += 1 }
    }
    assert!(taken > 5_000 && refused > 5_000 && stricter < 10_000, "{taken} taken, {refused} refused, and {stricter} only here");
}

#[test]
fn the_numbers_are_the_kernel_s() {
    macro_rules! same {
        ($a:path, $b:path: $($name:ident)*) => {{ use $a as a; use $b as b; $(assert_eq!(a::$name, b::$name, stringify!($name));)* }};
    }
    same!(ours::errno, kernel::errno: EPERM EINTR EIO EAGAIN ENOMEM ENODEV EINVAL ETIMEDOUT ESTALE EDQUOT);
    same!(ours::format, kernel::format: B8G8R8A8 R8G8B8A8 R8);
    same!(ours::pipeline, kernel::pipeline: SOLID COPY COPY_SCALED NEAREST_SCALED BOX_FILTER OVER OVER_STRAIGHT COVERAGE COVERAGE_SPANS BITMAP_TEXT LINE CIRCLE_FILL CIRCLE_OUTLINE ROUNDED_RECT GRADIENT_V TRIANGLE);
    same!(ours::limits, kernel::limits: DRAWS INSTANCES BUFFER_BYTES WORK STREAM_BYTES);
    same!(ours::upload_source, kernel::upload_source: B8G8R8A8 R8G8B8A8 R8 B8G8R8 R8G8B8);
    same!(window_abi::op, window::op: EVENT_FD);
    same!(window_abi::limits, window::limits: MAX_DIMENSION MAX_TITLE MAX_DAMAGE EVENT_TEXT);
    same!(window_abi::win_flags, window::win_flags: REGISTERED VISIBLE MINIMIZED FOCUSED COVERED);
    same!(window_abi::event_kind, window::event_kind: KEY_PRESS KEY_RELEASE TEXT POINTER_MOVE POINTER_BUTTON SCROLL FOCUS_GAINED FOCUS_LOST CLOSE_REQUESTED RESIZED RESIZE_FAILED FONT_CHANGED COMPOSITOR_CHANGED OVERFLOW RESIZE_REQUESTED POINTER_ENTER POINTER_LEAVE POINTER_CANCEL DRAG_OVER DRAG_LEAVE DRAG_DROP DRAG_ENDED);
    same!(window_abi::modifier, window::modifier: SHIFT CTRL ALT SUPER);
    same!(window_abi::button, window::button: LEFT RIGHT MIDDLE);
    same!(window_abi::cursor_shape, window::cursor_shape: ARROW RESIZE_NS RESIZE_EW RESIZE_NWSE RESIZE_NESW HIDDEN TEXT HAND);
    assert!(window::event_kind::LAST < breengel_system::window::more::kind::SCROLL_FINE, "the kernel's events end before the added ones");
}
