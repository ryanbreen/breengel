//! How long frames take at 2560 by 1600, without a window.

use std::time::Instant;

use breengel::app::{App, Ui, UiEvent};
use breengel::system::gpu;
use breengel::{CachedFont, Theme};
use libgfx::surface::{Format, Rect, Surface};
use libgfx::ttf_font::{self, Font, TextRun};

use crate::{words, Example};

const SIZE: (usize, usize) = (2560, 1600);
const FRAMES: usize = 200;

/// Draw `FRAMES` frames, waiting for the device after each, and say how long they took: what this
/// thread did, and until the device was done.
fn time(what: &str, surface: &mut Surface, mut draw: impl FnMut(&mut Surface, usize)) -> Result<(), String> {
    // The first frames make the glyphs and the pipelines.
    for n in 0..20 {
        surface.batch(|fb| draw(fb, n));
    }
    surface.wait().map_err(|e| format!("{what}: {e}"))?;
    let before = gpu::counters();
    let (mut sent, mut done) = (Vec::new(), Vec::new());
    for n in 0..FRAMES {
        let began = Instant::now();
        surface.batch(|fb| draw(fb, 20 + n));
        sent.push(began.elapsed());
        surface.wait().map_err(|e| format!("{what}: {e}"))?;
        done.push(began.elapsed());
    }
    let work = gpu::counters();
    let middle = |times: &mut Vec<std::time::Duration>, part: usize| {
        times.sort();
        times[times.len() * part / 100].as_secs_f64() * 1e3
    };
    println!("{what}: {:.2} ms to send, {:.2} ms to the end (95 of 100 within {:.2} ms); {} draws and {} instances in a frame",
        middle(&mut sent, 50), middle(&mut done, 50), middle(&mut done, 95),
        (work.draws - before.draws) / FRAMES as u64, (work.instances - before.instances) / FRAMES as u64);
    Ok(())
}

pub fn run() -> Result<(), Box<dyn std::error::Error>> {
    gpu::set_mode(1);
    let mut surface = Surface::new(SIZE.0, SIZE.1, Format::BGRX).map_err(|e| format!("{e:?}"))?;
    let theme = Theme::active();

    // The window's own picture, at that size.
    let mut example = Example::new();
    let mut ui = Ui::new((SIZE.0 as u32, SIZE.1 as u32), 2, 0);
    example.event(&UiEvent::Layout, &mut ui);
    time("the example", &mut surface, |fb, n| {
        example.time = n as u64 * 8;
        example.draw(fb, theme);
    })?;

    // 5,000 words, all of them in the picture, which moves by a pixel for each frame.
    let bytes = std::fs::read(breengel::system::fonts::display())?;
    let mut font = CachedFont::with_default_cache(Font::parse(&bytes).map_err(|e| format!("{e:?}"))?);
    let (size, line) = (12.0, 13);
    let mut lines = Vec::new();
    for paragraph in words::page(5000) {
        let mut text = String::new();
        for word in paragraph.split(' ') {
            if ttf_font::text_width(&mut font, &format!("{text} {word}"), size) > SIZE.0 as i32 - 40 {
                lines.push(std::mem::take(&mut text));
            }
            text.push_str(if text.is_empty() { "" } else { " " });
            text.push_str(word);
        }
        lines.push(text);
    }
    let clip = Rect::new(0, 0, SIZE.0 as i32, SIZE.1 as i32);
    println!("the page has {} lines of {line} pixels", lines.len());
    time("a page of 5,000 words", &mut surface, |fb, n| {
        fb.clear(theme.panel_bg);
        let runs: Vec<_> = lines.iter().enumerate().map(|(i, text)| TextRun {
            bytes: text.as_bytes(), x: 20, y: 2 + i as i32 * line + (n % 8) as i32, size, fg: theme.text_primary, clip,
        }).collect();
        ttf_font::draw_runs(fb, &mut font, &runs);
    })?;
    let (name, bytes) = gpu::about();
    println!("{name}: {:.1} MB in textures and buffers", bytes as f64 / 1e6);
    Ok(())
}
