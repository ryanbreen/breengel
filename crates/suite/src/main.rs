//! The cases of BreenGL's contract, `docs/breengel.md`, whose expectations are pixels, text, pictures, or
//! widgets: shapes, blits, clipping, and alpha; TrueType and bitmap text; fonts, inflate, BMP, and PNG;
//! widgets, text entry, and icons; and the panels of a run. They draw into targets without a window, on
//! this system's GPU, and read them back.
//!
//! Every case names the section of the contract that it checks. Its expectation comes from the contract's
//! tables and formulas, from files made from those, or from the CPU reference `libgfx-ref`, never from the
//! code that it checks.
//!
//! `breengel-suite` runs every case, each in a process of its own, and ends with a table of how many of
//! each kind pass. `breengel-suite KIND` or `KIND/NAME` runs those, `--pictures FOLDER` keeps what each
//! case drew, and `--left-out` names the cases that only Breenix can answer, with the reason.
#![forbid(unsafe_code)]

mod digest;
mod gpu_checks;
mod guarded;
mod images;
mod paints;
mod raster;
mod runner;
mod stage_cases;
mod stage_fixtures;
mod widgets;

/// The clock that `font` is paced by, which a case sets.
mod clock {
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
    static NOW: AtomicU64 = AtomicU64::new(0);
    pub fn now_ns() -> u64 {
        NOW.load(Relaxed)
    }
    pub fn set(ns: u64) {
        NOW.store(ns, Relaxed);
    }
}
/// The window library's font watcher, over that clock.
#[allow(dead_code)]
#[path = "../../breengel/src/font.rs"]
mod font;

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Mutex;

use digest::sha256;
use guarded::{canonical_pixels, drawn_pixels, Guarded};
use libbui::input::{InputState, WidgetEvent};
use libbui::rect::Rect;
use libbui::shortcut::Shortcut;
use libbui::theme::Theme;
use libbui::widget::button::Button;
use libbui::widget::checkbox::Checkbox;
use libbui::widget::file_picker::FilePicker;
use libbui::widget::menu_bar::{Menu, MenuBar, MenuEvent, MenuItem};
use libbui::widget::scroll_bar::ScrollBar;
use libbui::widget::slider::Slider;
use libbui::widget::tab_bar::{TabBar, TabEvent};
use libgfx_ref::color::Color;
use libgfx_ref::font as font5x7;
use libgfx_ref::framebuf::FrameBuf;
use libicon::icon::{Icon, IconBase, IconMouse, IconState};
use libicon::icons::{arrow::ArrowIcon, home::HomeIcon, save::SaveIcon, search::SearchIcon};
use libicon::particles::{Particle, ParticlePool};
use libicon::physics::Spring;

#[global_allocator]
static ALLOCATOR: breengel_system::counting::Counting = breengel_system::counting::Counting;

/// Why a case fails.
#[derive(Debug)]
pub(crate) struct CaseError(pub String);
impl From<String> for CaseError {
    fn from(message: String) -> Self {
        CaseError(message)
    }
}
impl From<&str> for CaseError {
    fn from(message: &str) -> Self {
        CaseError(message.into())
    }
}
pub(crate) type CaseResult = Result<(), CaseError>;

pub(crate) struct Case {
    pub id: &'static str,
    pub title: &'static str,
    pub run: fn() -> CaseResult,
}
const fn case(id: &'static str, title: &'static str, run: fn() -> CaseResult) -> Case {
    Case { id, title, run }
}
/// A case that leaves a picture of what it judged.
macro_rules! pictured {
    ($id:literal, $title:literal, $run:ident $(,)?) => {
        crate::case($id, $title, $run)
    };
}
use pictured;

/// The kinds, in the contract's order, with the modules that hold their cases.
const KINDS: &[(&str, &str, &[&[Case]])] = &[
    ("raster", "shapes, blits, clipping, and alpha", &[raster::RASTER]),
    ("paint", "gradients, pictures, clips, groups, blurs, and shadows", &[paints::PAINT]),
    ("text", "TrueType and bitmap text", &[raster::TEXT, widgets::FONTWATCH]),
    ("font-parser", "font parsing safety", &[raster::FONT_PARSER]),
    ("inflate", "inflate", &[images::INFLATE]),
    ("bmp", "BMP images", &[images::BMP]),
    ("png-decode", "PNG decoding", &[images::PNG_DECODE]),
    ("png-encode", "PNG encoding", &[images::PNG_ENCODE]),
    ("widgets", "widgets", &[widgets::WIDGETS]),
    ("text-entry", "text fields, focus, and the file picker", &[widgets::TEXT_ENTRY]),
    ("icons", "animated icons", &[widgets::ICONS]),
    ("panel", "the panels of a run", &[stage_cases::PANEL]),
];

fn main() -> std::process::ExitCode {
    runner::main()
}

// What the cases share: each module has it through `use crate::*`.

const CONTRACT: &str = "docs/breengel.md";

/// A file of the repository.
macro_rules! repository {
    ($path:literal) => {
        concat!(env!("CARGO_MANIFEST_DIR"), "/../../", $path)
    };
}
pub(crate) use repository;

fn fail(message: impl Into<String>) -> CaseResult {
    Err(CaseError(message.into()))
}

/// Fail with a check's own message, citing its section.
fn at(section: &str, message: impl AsRef<str>) -> CaseResult {
    fail(format!("{} ({CONTRACT} section {section})", message.as_ref()))
}

fn ensure(condition: bool, section: &str, message: impl AsRef<str>) -> CaseResult {
    if condition { Ok(()) } else { at(section, message) }
}

/// What a call of the device answered, for a message.
fn outcome(answer: i64) -> String {
    let name = match -answer {
        1 => "EPERM", 5 => "EIO", 12 => "ENOMEM", 14 => "EFAULT", 16 => "EBUSY", 19 => "ENODEV", 22 => "EINVAL",
        60 => "ETIMEDOUT", 69 => "EDQUOT", 70 => "ESTALE",
        1..=4095 => return format!("failed with error {}", -answer),
        _ => return format!("returned {answer}"),
    };
    format!("failed with {name}")
}

/// A measurement, with the least and the most that it may be.
fn value(name: &str, number: i64, unit: &str, bound: Option<(i64, i64)>) {
    println!("{name}: {number} {unit}");
    if bound.is_some_and(|(least, most)| !(least..=most).contains(&number)) {
        OUT_OF_BOUND.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert(format!("{name} is {number} {unit}, outside {bound:?}"));
    }
}
static OUT_OF_BOUND: Mutex<Option<String>> = Mutex::new(None);

/// What a case judged last: width, height, BGRX pixels, and what it expected.
type Judged = (usize, usize, Vec<u8>, Option<Vec<u8>>);
static LAST_JUDGED: Mutex<Option<Judged>> = Mutex::new(None);
/// Whether a case has judged a picture itself, which no surface dropped later replaces.
static EXPLICIT_FRAME: AtomicBool = AtomicBool::new(false);

fn remember_frame(pixels: &[u8], width: usize, height: usize, reference: Option<Vec<u8>>) {
    EXPLICIT_FRAME.store(true, Relaxed);
    let mut actual = pixels[..width * height * 4].to_vec();
    for pixel in actual.chunks_exact_mut(4) {
        pixel[3] = 255;
    }
    *LAST_JUDGED.lock().unwrap_or_else(|e| e.into_inner()) = Some((width, height, actual, reference));
}

/// Run a part of a case that could end in a panic, which becomes the case's message. A crash or an endless
/// loop is the runner's to report: every case has a process of its own.
fn isolated(what: &str, _limit_ms: u64, part: impl FnOnce() -> Result<(), String>) -> Result<(), String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(part)).unwrap_or_else(|_| Err(format!("{what} panicked")))
}

fn now_ms() -> u64 {
    use std::{sync::OnceLock, time::Instant};
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

fn hex(c: Color) -> String {
    format!("#{:02x}{:02x}{:02x}", c.r, c.g, c.b)
}

const INK: Color = Color::rgb(200, 30, 90);
const PAPER: Color = Color::rgb(10, 20, 30);
const WHITE: Color = Color::rgb(255, 255, 255);

fn in_rect(x: i64, y: i64, rx: i64, ry: i64, rw: i64, rh: i64) -> bool {
    rw > 0 && rh > 0 && x >= rx && x < rx + rw && y >= ry && y < ry + rh
}

/// A step's result as a case's, citing `section`.
fn step(section: &str, result: Result<(), String>) -> CaseResult {
    result.or_else(|message| at(section, message))
}

/// Cite a section of the contract on a step's error.
trait Cite<T> {
    fn cite(self, section: &str) -> Result<T, CaseError>;
}
impl<T, E: std::fmt::Display> Cite<T> for Result<T, E> {
    fn cite(self, section: &str) -> Result<T, CaseError> {
        self.map_err(|e| CaseError(format!("{e} ({CONTRACT} section {section})")))
    }
}
impl std::fmt::Display for CaseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// A seeded xorshift generator, so that a random scene is the same in every run.
struct Seeded(u64);
impl Seeded {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn range(&mut self, lo: i32, hi: i32) -> i32 {
        lo + (self.next() % (hi - lo + 1) as u64) as i32
    }
}

/// The reviewed pictures (section 8.6).
const FRAMES: &str = repository!("crates/suite/frames");

/// Draw at two device pixels to the logical unit from here on.
fn scale2_mode() -> CaseResult {
    bgl::set_mode(1).map_err(|e| format!("set_mode {}", outcome(e)))?;
    ensure(scale() == 2, "14", "there is no mode of scale 2")
}
/// Device pixels to the logical unit.
fn scale() -> u32 {
    breengel_system::gpu::current_mode().expect("a screen's mode").scale
}

/// `g` is the reviewed picture `name`, pixel for pixel. The picture must show something, so a blank drawing
/// cannot match a blank one.
fn matches_reference(g: &Guarded, name: &str, section: &str) -> CaseResult {
    let path = format!("{FRAMES}/{name}");
    let bytes = std::fs::read(&path).map_err(|e| format!("cannot read the reviewed picture {path}: {e}")).cite(section)?;
    let image = libimg::png::decode(&bytes).map_err(|e| format!("the reviewed picture {path} does not decode: {e:?}")).cite(section)?;
    ensure((image.width as usize, image.height as usize) == (g.width, g.height), section,
        format!("the reviewed picture {name} is {}x{}; the scene is {}x{}", image.width, image.height, g.width, g.height))?;
    let pixel = |x: usize, y: usize| {
        let p = &image.pixels[(y * g.width + x) * 4..][..4];
        Color::rgb(p[2], p[1], p[0])
    };
    let all = || (0..g.height).flat_map(|y| (0..g.width).map(move |x| (x, y)));
    ensure(all().any(|(x, y)| pixel(x, y) != Color::rgb(0, 0, 0)), section, format!("the reviewed picture {name} is blank"))?;
    remember_frame(&canonical_pixels(g), g.width, g.height, Some(image.pixels.clone()));
    for (x, y) in all() {
        if g.color(x, y) != pixel(x, y) {
            return at(section, format!("{name}: pixel ({x},{y}) is {} where the reviewed picture has {}", hex(g.color(x, y)), hex(pixel(x, y))));
        }
    }
    step(section, g.sentinels())
}
