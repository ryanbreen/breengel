//! A window with text, a button, a picture, a moving shape, a field to type in, and a page to scroll.
//!
//! Three ways to start it open no window: `--measure` says how long a frame takes at 2560 by 1600,
//! `--picture FILE` writes the window's first frame, and `--helper` starts the helper of its application, which shuts
//! itself off and says what it can still do. With `--say` the window opens, and what the user chooses from the menus
//! or opens with the program is printed too.
#![forbid(unsafe_code)]

mod measure;
mod picture;
mod words;

use std::io::Write;

use breengel::app::{self, App, Ui, UiEvent};
use breengel::tree::{Flag, Node, Role, Tree};
use breengel::{Handled, Phase, Rect, Surface, Theme};
use libbui::drawing;
use libbui::text::{self, Align};
use libbui::shortcut::Shortcut;
use libbui::widget::menu_bar::{Menu, MenuItem};
use libbui::widget::{button::Button, scroll_view::ScrollView, text_field::TextField, Widget};
use libbui::{Key, WidgetEvent};
use libgfx::blit::{self, Texture};

const PICTURE: &[u8] = include_bytes!("../picture.png");
/// The window's size at first, in logical units.
const SIZE: (i32, i32) = (900, 620);
const MARGIN: i32 = 20;
const PICTURE_SIZE: (i32, i32) = (240, 160);
const COLUMN: i32 = PICTURE_SIZE.0;
const TEXT: f32 = 15.0;
/// The items of the menu.
const COUNT: u16 = 1;
const MOVE: u16 = 2;

struct Example {
    size: (i32, i32),
    /// The stops that Tab visits: the two buttons, and the field.
    stops: [usize; 3],
    count: Button,
    pause: Button,
    field: TextField,
    page: ScrollView,
    paragraphs: Vec<String>,
    /// The page's lines at its present width.
    lines: Vec<String>,
    /// The part of a unit that the page has still to scroll.
    owed: f32,
    picture: Option<Texture>,
    /// How many graphics devices were lost when the picture was made: it went with the last one.
    losses: u64,
    clicks: u32,
    opened: Option<String>,
    /// Whether to print what the system hands over.
    say: bool,
    moving: bool,
    /// Milliseconds that the shape has moved for.
    time: u64,
}

impl Example {
    fn new() -> Self {
        let nowhere = Rect::new(0, 0, 0, 0);
        Self {
            size: (0, 0),
            stops: [0; 3],
            count: Button::new(nowhere, "Count"),
            pause: Button::new(nowhere, "Pause"),
            field: TextField::new(nowhere, 200).name("Name").placeholder("Type here"),
            page: ScrollView::new(nowhere),
            paragraphs: words::page(5000),
            lines: Vec::new(),
            owed: 0.0,
            picture: None,
            losses: 0,
            clicks: 0,
            opened: None,
            say: false,
            moving: true,
            time: 0,
        }
    }

    fn lay_out(&mut self, ui: &mut Ui) {
        let theme = Theme::active();
        self.size = ui.size();
        let high = theme.control_height;
        let button = |n: i32| Rect::new(MARGIN + n * (COLUMN + 10) / 2, 128, (COLUMN - 10) / 2, high);
        self.field.set_theme(theme);
        self.count.set_rect(button(0));
        self.pause.set_rect(button(1));
        self.field.set_rect(Rect::new(MARGIN, 128 + high + 14, COLUMN, high));
        let left = MARGIN + COLUMN + 30;
        self.page.set_rect(Rect::new(left, MARGIN, (self.size.0 - left).max(0), (self.size.1 - 2 * MARGIN).max(0)));
        let width = (self.page.view().w - MARGIN).max(40);
        self.lines = self.paragraphs.iter().flat_map(|p| {
            text::wrap(p, width, TEXT, theme).into_iter().chain([String::new()])
        }).collect();
        self.page.set_content(width, self.lines.len() as i32 * Self::line(theme));
        if ui.focus.focused().is_none() && self.stops == [0; 3] {
            self.stops = [&self.count.rect(), &self.pause.rect(), &self.field.rect()].map(|rect| ui.focus.add(*rect));
        }
        for (stop, rect) in self.stops.into_iter().zip([self.count.rect(), self.pause.rect(), self.field.rect()]) {
            ui.focus.set_rect(stop, rect);
        }
        self.caret(ui);
    }

    fn line(theme: &Theme) -> i32 {
        text::line_height_at(TEXT, theme) + 3
    }

    fn caret(&self, ui: &mut Ui) {
        let Rect { x, y, w, h } = self.field.caret();
        ui.set_caret(x, y, w, h);
    }

    fn pressed(&mut self, count: bool, ui: &mut Ui) {
        if count {
            self.clicks += 1;
        } else {
            self.moving = !self.moving;
            self.pause.set_label(if self.moving { "Pause" } else { "Move" });
            ui.set_animating(self.moving);
            ui.set_menus(self.menus());
        }
    }

    /// Where the system has no menu bar, only their keys work here: this window draws none of its own.
    fn menus(&self) -> Vec<Menu> {
        vec![Menu { label: b"Example", items: vec![
            MenuItem::new(&b"Count"[..], COUNT, Shortcut::cmd(b'k')),
            MenuItem::separator(),
            MenuItem::checkable(&b"Move the Dot"[..], MOVE, Shortcut::cmd(b'j'), self.moving),
        ] }]
    }

    fn opened(&mut self, what: String) -> Handled {
        if self.say {
            println!("opened {what}");
        }
        self.opened = Some(what);
        Handled::Redraw
    }

    fn scene(&self, fb: &mut Surface, theme: &Theme) {
        let scale = fb.ui_scale() as i32;
        let (x, y) = (MARGIN, 128 + 2 * theme.control_height + 28);
        if let Some(picture) = &self.picture {
            let whole = libgfx::surface::Rect::new(0, 0, blit::Source::width(picture) as i32, blit::Source::height(picture) as i32);
            let to = libgfx::surface::Rect::new(x * scale, y * scale, PICTURE_SIZE.0 * scale, PICTURE_SIZE.1 * scale);
            blit::blit_stretched(fb, picture, to, whole);
        }
        // The moving shape, in device pixels, so that it moves smoothly on a fine screen.
        let room = Rect::new(x, y + PICTURE_SIZE.1 + 14, COLUMN, 90);
        drawing::rounded_rect(fb, room.x, room.y, room.w, room.h, 8, theme.widget_bg);
        let swing = |period: u64, span: i32| {
            let phase = (self.time % (2 * period)) as i64;
            let there = if phase < period as i64 { phase } else { 2 * period as i64 - phase };
            (there * i64::from(span * scale) / period as i64) as i32
        };
        let r = 16;
        let (cx, cy) = (swing(1700, room.w - 2 * r - 8), swing(1100, room.h - 2 * r - 8));
        let (cx, cy) = ((room.x + r + 4) * scale + cx, (room.y + r + 4) * scale + cy);
        libgfx::smooth::rounded_rect(fb, cx - r * scale, cy - r * scale, 2 * r * scale, 2 * r * scale, r * scale, theme.accent);
    }
}

impl App for Example {
    fn event(&mut self, event: &UiEvent<'_>, ui: &mut Ui) -> Handled {
        let redraw = |yes: bool| if yes { Handled::Redraw } else { Handled::NoChange };
        match *event {
            UiEvent::Layout => {
                self.lay_out(ui);
                ui.set_animating(self.moving);
                ui.set_menus(self.menus());
                Handled::Redraw
            }
            UiEvent::Pointer(input) => {
                if self.page.update(&input) {
                    return redraw(self.page.last_update_redraw());
                }
                for count in [true, false] {
                    let button = if count { &mut self.count } else { &mut self.pause };
                    if button.update(&input) == WidgetEvent::Clicked {
                        self.pressed(count, ui);
                    }
                }
                self.field.update(&input);
                self.caret(ui);
                let widgets = [self.count.last_update_redraw(), self.pause.last_update_redraw(), self.field.last_update_redraw()];
                redraw(widgets.contains(&true) || self.page.last_update_redraw())
            }
            UiEvent::Focus(stop) => {
                self.count.set_focused(stop == Some(self.stops[0]));
                self.pause.set_focused(stop == Some(self.stops[1]));
                self.field.set_focused(stop == Some(self.stops[2]));
                self.caret(ui);
                Handled::Redraw
            }
            UiEvent::Key(key) => {
                if self.field.is_focused() {
                    self.field.key(&key);
                    self.caret(ui);
                    return Handled::Redraw;
                }
                for count in [true, false] {
                    let button = if count { &mut self.count } else { &mut self.pause };
                    if button.key(&key) == WidgetEvent::Clicked {
                        self.pressed(count, ui);
                        return Handled::Redraw;
                    }
                }
                redraw(!matches!(key.key, Key::Space) && self.page.key(&key))
            }
            UiEvent::Marked { text, selected } => {
                self.field.set_marked(text, selected);
                self.caret(ui);
                Handled::Redraw
            }
            UiEvent::ScrollBy { dy, phase, .. } => {
                if phase == Phase::Began {
                    self.owed = 0.0;
                }
                self.owed -= dy;
                let whole = self.owed.trunc();
                self.owed -= whole;
                let (across, down) = self.page.offset();
                redraw(self.page.set_offset(across, (down + whole as i32).max(0)))
            }
            UiEvent::Frame { elapsed_ms } => {
                self.time += elapsed_ms;
                Handled::Redraw
            }
            UiEvent::Open(path) => {
                self.opened(path.file_name().unwrap_or_default().to_string_lossy().into_owned())
            }
            UiEvent::OpenAddress(address) => self.opened(address.into()),
            UiEvent::Menu(item) => {
                self.pressed(item == COUNT, ui);
                if self.say {
                    println!("chose {item}: counted {}, moving {}", self.clicks, self.moving);
                }
                Handled::Redraw
            }
            UiEvent::WindowFocus(_) | UiEvent::FullScreen(_) => Handled::Redraw,
            _ => Handled::NoChange,
        }
    }

    fn draw(&mut self, fb: &mut Surface, theme: &Theme) {
        let losses = libgfx::surface::losses();
        if self.picture.is_none() || self.losses != losses {
            self.losses = losses;
            self.picture = libimg::Decoded::png(PICTURE).ok().and_then(|picture| Texture::from_decoded(picture).ok());
        }
        fb.clear(theme.panel_bg);
        let column = |y: i32, h: i32| Rect::new(MARGIN, y, COLUMN, h);
        text::draw_in(fb, "BreenGL", &column(MARGIN, 34), Align::Left, 26.0, theme.text_primary, theme);
        let clicks = match self.clicks {
            0 => "Nothing counted yet".into(),
            1 => "Counted once".into(),
            n => format!("Counted {n} times"),
        };
        text::draw_in(fb, &clicks, &column(62, 20), Align::Left, 14.0, theme.text_secondary, theme);
        let last = self.opened.as_ref().map_or_else(|| "Drop a file on the Dock icon".into(), |name| format!("Opened {name}"));
        text::draw_in(fb, &last, &column(86, 20), Align::Left, 14.0, theme.text_secondary, theme);
        self.count.draw(fb, theme);
        self.pause.draw(fb, theme);
        self.field.draw(fb, theme);
        self.scene(fb, theme);
        let (view, line) = (self.page.view(), Self::line(theme));
        self.page.draw_with(fb, theme, |fb| {
            let first = self.page.offset().1 / line;
            let shown = self.lines.iter().enumerate().skip(first as usize).take((view.h / line + 2) as usize);
            for (n, text) in shown {
                let place = self.page.place(Rect::new(0, n as i32 * line, view.w, line));
                text::draw_text_at(fb, text.as_bytes(), place.x, place.y, TEXT, theme.text_primary, theme);
            }
        });
    }

    fn fine_scroll(&self) -> bool {
        true
    }

    fn tree(&self) -> Tree {
        let bounds = [0, 0, self.size.0.into(), self.size.1.into()];
        let clip = Rect::new(0, 0, self.size.0, self.size.1);
        let root = Node {
            key: "example".into(), parent: None, role: Role::Window, name: "BreenGL".into(), value: "".into(),
            bounds, clip: bounds, flags: vec![Flag::Enabled, Flag::Visible],
        };
        let parent = Some("example");
        let mut children = vec![
            self.count.tree_node("example/count", parent, clip),
            self.pause.tree_node("example/pause", parent, clip),
            self.field.tree_node("example/field", parent, clip),
        ];
        children.extend(self.page.tree_nodes("example/page", parent, clip, Theme::active()));
        Tree { root, children }
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    match &arguments.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["--measure"] => measure::run(),
        ["--picture", file] => picture::run(file),
        ["--helper"] => Ok(helper()?),
        ["--say"] => Ok(app::run("BreenGL", SIZE, &mut Example { say: true, ..Example::new() })?),
        _ => Ok(app::run("BreenGL", SIZE, &mut Example::new())?),
    }
}

fn helper() -> std::io::Result<()> {
    let start = std::time::Instant::now();
    let mut helper = breengel::helper::start("breengel-example-helper")?;
    helper.line.write_all(b"hello")?;
    std::io::copy(&mut helper.line, &mut std::io::stdout())?;
    println!("{} ms from the start to the end", start.elapsed().as_millis());
    Ok(())
}
