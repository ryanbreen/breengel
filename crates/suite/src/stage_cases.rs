//! The panels of a run (contract section 23) that hold text and shapes: the library's painter on the GPU
//! gives the same pixels as the CPU reference, and the reference is what the contract's rectangles, colors,
//! and formulas say.

use crate::*;
use libgfx::stage as gpu;
use libgfx_ref::stage as reference;

pub(crate) const PANEL: &[Case] = &[
    pictured!("stage-layout", "The header, the wall, and the spotlight are in the contract's rectangles, and the footer is empty", layout),
    pictured!("tile-stamps", "The order of the tiles, the groups, the states, and the key numbers are the fixture's", stamps),
    pictured!("spotlight-timing", "The bars, the budget line, the input trail, and the measurements are the fixture's numbers", timing),
    pictured!("milestone-ribbon", "The counts of a kind stay in the wall, and the footer stays empty", ribbon),
    pictured!("finale", "The summary shows the counts and the slowest case, and stays for five seconds", finale),
    pictured!("deterministic", "The same results at the same time draw the same bytes", deterministic),
    pictured!("stage-hidpi", "At scale 2 the geometry is twice as large and the text is rasterized at that size", hidpi),
];

fn check(name: &str) -> CaseResult {
    stage_fixtures::check_capture(name, |fb| {
        remember_frame(fb.memory(), fb.width, fb.height, None);
        Ok(())
    }).map_err(CaseError)
}
fn layout() -> CaseResult {
    check("stage-layout")
}
fn stamps() -> CaseResult {
    check("tile-stamps")
}
fn timing() -> CaseResult {
    for name in ["spotlight-input", "spotlight-measurement", "spotlight-timing"] {
        check(name)?;
    }
    Ok(())
}
fn ribbon() -> CaseResult {
    check("milestone-ribbon")
}
fn finale() -> CaseResult {
    check("finale")
}
fn deterministic() -> CaseResult {
    check("deterministic")
}
fn hidpi() -> CaseResult {
    check("stage-hidpi")
}

fn points(points: &[reference::InputPoint]) -> Vec<gpu::InputPoint> {
    points.iter().map(|p| gpu::InputPoint { x: p.x, y: p.y, pressed: p.pressed }).collect()
}

/// Draw `run` on the GPU, and require what the reference drew into `want`.
pub(crate) fn same_on_the_gpu(want: &FrameBuf, run: &reference::Run<'_>) -> Result<(), String> {
    let tiles: Vec<_> = run.tiles.iter().map(|tile| gpu::Tile {
        id: tile.id,
        stamp: match tile.stamp {
            reference::Stamp::Pending => gpu::Stamp::Pending,
            reference::Stamp::Running => gpu::Stamp::Running,
            reference::Stamp::Pass => gpu::Stamp::Pass,
            reference::Stamp::Fail => gpu::Stamp::Fail,
            reference::Stamp::NotReached => gpu::Stamp::NotReached,
        },
        key: tile.key,
        thumbnail: None,
    }).collect();
    let milestones: Vec<_> = run.milestones.iter().map(|m| gpu::Milestone { id: m.id, first: m.first, end: m.end }).collect();
    let trail;
    let spotlight = match &run.spotlight {
        reference::Spotlight::None => gpu::Spotlight::None,
        reference::Spotlight::Timing { frame_us, budget_us } => gpu::Spotlight::Timing { frame_us, budget_us: *budget_us },
        reference::Spotlight::Measurement { name, number, unit, bound } => {
            gpu::Spotlight::Measurement { name, number: *number, unit, bound: *bound }
        }
        reference::Spotlight::Input { points: p, hit } => {
            trail = points(p);
            gpu::Spotlight::Input { points: &trail, hit }
        }
        _ => return Err("a case with pictures is not among these".into()),
    };
    let input = run.input.map(|(p, hit)| (points(p), hit));
    let model = gpu::Run {
        suite: run.suite,
        target: run.target,
        case_number: run.case_number,
        ui_time_ms: run.ui_time_ms,
        fps: run.fps,
        tiles: &tiles,
        milestones: &milestones,
        selected: run.selected,
        input: input.as_ref().map(|(p, hit)| (&p[..], *hit)),
        spotlight,
        finale: run.finale.map(|f| gpu::Finale { slowest: f.slowest, slowest_ms: f.slowest_ms }),
    };
    let mut surface = libgfx::surface::Surface::new(want.width, want.height, libgfx::surface::Format::BGRX).map_err(|e| e.to_string())?;
    gpu::Stage::new().draw(&mut surface, &model).map_err(|e| format!("the painter: {e:?}"))?;
    let mut pixels = vec![0; want.width * want.height * 4];
    surface.read(&mut pixels, want.width * 4).map_err(outcome)?;
    let differs = pixels.chunks_exact(4).zip(want.memory().chunks_exact(4)).position(|(a, b)| a[..3] != b[..3]);
    match differs {
        None => Ok(()),
        Some(i) => {
            remember_frame(&pixels, want.width, want.height, Some(want.memory().to_vec()));
            Err(format!("pixel ({}, {}) is {:?} on the GPU and {:?} in the reference", i % want.width, i / want.width,
                &pixels[i * 4..i * 4 + 3], &want.memory()[i * 4..i * 4 + 3]))
        }
    }
}
