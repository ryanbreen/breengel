//! The window's first frame as a PNG file, drawn without a window, to compare one system's with another's.

use breengel::app::{App, Ui, UiEvent};
use breengel::Theme;
use libgfx::surface::{Format, Surface};
use libimg::png::Image;

use crate::{Example, SIZE};

pub fn run(path: &str) -> Result<(), Box<dyn std::error::Error>> {
    let (width, height) = (SIZE.0 as usize, SIZE.1 as usize);
    let mut surface = Surface::new(width, height, Format::BGRX).map_err(|e| format!("{e:?}"))?;
    let mut example = Example::new();
    example.event(&UiEvent::Layout, &mut Ui::new((width as u32, height as u32), 1, 0));
    surface.batch(|fb| example.draw(fb, Theme::active()));
    let mut pixels = vec![0; width * height * 4];
    surface.read(&mut pixels, width * 4).map_err(|e| format!("reading the picture back: errno {}", -e))?;
    pixels.chunks_exact_mut(4).for_each(|pixel| pixel[3] = 255);
    let image = Image { width: width as u32, height: height as u32, pixels };
    std::fs::write(path, libimg_encode::encode(&image).map_err(|e| format!("{e:?}"))?)?;
    println!("{path}: {width} by {height}");
    Ok(())
}
