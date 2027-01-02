//! A program that shows pages of text: tabs, a history, a search, sizes of text, menus, and a tree for VoiceOver.
//!
//! `--picture FILE [ADDRESS] [SCROLL]` opens no window, and writes how the page looks. `--say` opens the window, and prints
//! where each step leads.
#![forbid(unsafe_code)]

mod pages;

use breengel::app::{self, App, Ui, UiEvent};
use breengel::tree::{Flag, Node, Role, Tree};
use breengel::{Handled, InputState, Phase, Rect, Surface, Theme};
use libbui::drawing;
use libbui::pointer::{self, Shape};
use libbui::shortcut::{standard, Shortcut};
use libbui::text::{self, Align};
use libbui::widget::menu_bar::{Menu, MenuItem};
use libbui::widget::text_field::{TextEvent, TextField};
use libbui::widget::Widget;
use libbui::Key;
use libgfx::blit::{self, Texture};
use libgfx::paint::{self, Area, Corners, Fill, Rgba, Stop, Style};

use pages::{Part, PAGES};

const SIZE: (i32, i32) = (900, 680);
const PICTURE: &[u8] = include_bytes!("../../example/picture.png");
/// The bar at the top: the tabs, and the address below them.
const BAR: i32 = 68;
const TAB: i32 = 150;
const MARGIN: i32 = 48;
/// A page's lines are no longer than this at the usual size.
const WIDE: i32 = 720;

/// The items of the menus. A page of the history is `VISITED` and its place there.
const NEW_TAB: u16 = 1;
const CLOSE_TAB: u16 = 2;
const BACK: u16 = 3;
const FORWARD: u16 = 4;
const RELOAD: u16 = 5;
const FIND: u16 = 6;
const LARGER: u16 = 7;
const SMALLER: u16 = 8;
const USUAL: u16 = 9;
const VISITED: u16 = 100;

/// A page's place and words, as they are laid out now. The place counts from the top of the page.
struct Block {
    part: Part,
    rect: Rect,
    lines: Vec<String>,
    size: f32,
}

struct Tab {
    history: Vec<String>,
    at: usize,
    scroll: f32,
}

struct Reader {
    size: (i32, i32),
    tabs: Vec<Tab>,
    tab: usize,
    zoom: f32,
    blocks: Vec<Block>,
    /// The height of the page.
    height: i32,
    /// The block whose link is under a press.
    held: Option<usize>,
    find: Option<TextField>,
    picture: Option<Texture>,
    losses: u64,
    say: bool,
}

impl Reader {
    fn new() -> Self {
        Self {
            size: (0, 0), tabs: vec![Tab { history: vec![PAGES[0].address.into()], at: 0, scroll: 0.0 }], tab: 0, zoom: 1.0, blocks: Vec::new(),
            height: 0, held: None, find: None, picture: None, losses: 0, say: false,
        }
    }

    fn address(&self) -> &str {
        let tab = &self.tabs[self.tab];
        &tab.history[tab.at]
    }
    fn title(address: &str) -> &str {
        PAGES.iter().find(|p| p.address == address).map_or("Nothing here", |p| p.title)
    }

    fn lay_out(&mut self, ui: &mut Ui) {
        let theme = Theme::active();
        self.size = ui.size();
        let wide = ((WIDE as f32 * self.zoom) as i32).min(self.size.0 - 2 * MARGIN).max(80);
        let left = (self.size.0 - wide) / 2;
        let nothing = [Part::Heading("Nothing here"), Part::Text("This program reaches neither files nor the network. It was asked for the address above."),
            Part::Link("Back to the letters", "example:letters")];
        let parts = PAGES.iter().find(|p| p.address == self.address()).map_or(&nothing[..], |p| p.parts);
        let mut y = BAR + 24;
        self.blocks.clear();
        for &part in parts {
            let (words, size, room) = match part {
                Part::Heading(words) => (words, 26.0 * self.zoom, 14),
                Part::Text(words) | Part::Link(words, _) => (words, 16.0 * self.zoom, 12),
                Part::Picture(_) | Part::Cards(_) => ("", 0.0, 26),
            };
            let (lines, w, h) = match part {
                Part::Picture(_) => (Vec::new(), wide.min(360), wide.min(360) * 2 / 3),
                Part::Cards(_) => (Vec::new(), wide, 130),
                _ => {
                    let lines = text::wrap(words, wide, size, theme);
                    let h = lines.len() as i32 * Self::line(size, theme);
                    // A link is as wide as its words, for the pointer.
                    let w = if matches!(part, Part::Link(..)) { lines.iter().map(|l| text::text_width_at(l.as_bytes(), size, theme)).max().unwrap_or(0) } else { wide };
                    (lines, w, h)
                }
            };
            self.blocks.push(Block { part, rect: Rect::new(left, y, w, h), lines, size });
            y += h + (room as f32 * self.zoom) as i32;
        }
        self.height = y + 24;
        if let Some(find) = &mut self.find {
            find.set_theme(theme);
            find.set_rect(Rect::new(self.size.0 - 240, 34, 224, 28));
        }
        self.scroll_to(self.tabs[self.tab].scroll);
    }
    fn line(size: f32, theme: &Theme) -> i32 {
        text::line_height_at(size, theme) * 5 / 4
    }

    fn scroll_to(&mut self, to: f32) -> bool {
        let most = (self.height - self.size.1).max(0) as f32;
        let tab = &mut self.tabs[self.tab];
        let before = core::mem::replace(&mut tab.scroll, to.clamp(0.0, most));
        before != tab.scroll
    }

    fn go(&mut self, to: &str, ui: &mut Ui) {
        let tab = &mut self.tabs[self.tab];
        tab.history.truncate(tab.at + 1);
        tab.history.push(to.into());
        tab.at += 1;
        tab.scroll = 0.0;
        self.changed(ui);
    }
    /// To a page of this tab's history.
    fn turn(&mut self, at: usize) {
        let tab = &mut self.tabs[self.tab];
        (tab.at, tab.scroll) = (at, 0.0);
    }
    /// Another page, tab, or size is shown.
    fn changed(&mut self, ui: &mut Ui) {
        self.held = None;
        self.lay_out(ui);
        ui.set_title(Self::title(self.address()));
        ui.set_menus(self.menus());
        if self.say {
            println!("shows {}, tab {} of {}, at {:.2} of its size", self.address(), self.tab + 1, self.tabs.len(), self.zoom);
        }
    }

    fn menus(&self) -> Vec<Menu> {
        let item = |label: &'static str, action, keys, on: bool| MenuItem { enabled: on, ..MenuItem::new(label.as_bytes(), action, keys) };
        let tab = &self.tabs[self.tab];
        let mut history = vec![
            item("Back", BACK, Shortcut::cmd(b'['), tab.at > 0),
            item("Forward", FORWARD, Shortcut::cmd(b']'), tab.at + 1 < tab.history.len()),
            MenuItem::separator(),
        ];
        history.extend(tab.history.iter().enumerate().map(|(i, address)| {
            MenuItem::checkable(Self::title(address).as_bytes().to_vec(), VISITED + i.min(900) as u16, Shortcut::NONE, i == tab.at)
        }));
        vec![
            Menu { label: b"File", items: vec![item("New Tab", NEW_TAB, Shortcut::cmd(b't'), true), item("Close Tab", CLOSE_TAB, standard::CLOSE, true)] },
            Menu { label: b"Edit", items: vec![item("Find\u{2026}", FIND, Shortcut::cmd(b'f'), true)] },
            Menu { label: b"View", items: vec![
                item("Reload", RELOAD, Shortcut::cmd(b'r'), true),
                MenuItem::separator(),
                item("Zoom In", LARGER, standard::ZOOM_IN, self.zoom < 3.0),
                item("Zoom Out", SMALLER, standard::ZOOM_OUT, self.zoom > 0.5),
                item("Actual Size", USUAL, standard::ZOOM_RESET, self.zoom != 1.0),
            ] },
            Menu { label: b"History", items: history },
        ]
    }

    fn chosen(&mut self, item: u16, ui: &mut Ui) {
        let (at, last) = (self.tabs[self.tab].at, self.tabs[self.tab].history.len() - 1);
        match item {
            NEW_TAB => {
                self.tabs.push(Tab { history: vec![PAGES[0].address.into()], at: 0, scroll: 0.0 });
                self.tab = self.tabs.len() - 1;
            }
            CLOSE_TAB if self.tabs.len() == 1 => return ui.quit(),
            CLOSE_TAB => {
                self.tabs.remove(self.tab);
                self.tab = self.tab.min(self.tabs.len() - 1);
            }
            BACK => self.turn(at.saturating_sub(1)),
            FORWARD => self.turn((at + 1).min(last)),
            FIND => self.search(true, ui),
            LARGER => self.zoom = (self.zoom * 1.25).min(3.0),
            SMALLER => self.zoom = (self.zoom / 1.25).max(0.5),
            USUAL => self.zoom = 1.0,
            VISITED.. => self.turn(usize::from(item - VISITED).min(last)),
            _ => {}
        }
        self.changed(ui);
    }

    fn search(&mut self, on: bool, ui: &mut Ui) {
        self.find = on.then(|| {
            let mut field = TextField::new(Rect::new(0, 0, 0, 0), 100).name("Find").placeholder("Find in the page");
            field.set_focused(true);
            field
        });
        self.lay_out(ui);
        self.caret(ui);
    }
    fn caret(&self, ui: &mut Ui) {
        if let Some(Rect { x, y, w, h }) = self.find.as_ref().map(TextField::caret) {
            ui.set_caret(x, y, w, h);
        }
    }
    /// Whether the search is for something in this block.
    fn found(&self, block: &Block) -> bool {
        let wanted = self.find.as_ref().map(|f| f.text().to_lowercase()).unwrap_or_default();
        !wanted.is_empty() && block.lines.join(" ").to_lowercase().contains(&wanted)
    }
    fn show_found(&mut self) {
        if let Some(y) = self.blocks.iter().find(|b| self.found(b)).map(|b| b.rect.y) {
            self.scroll_to((y - BAR - 40) as f32);
        }
    }

    /// Where a block is in the window now.
    fn place(&self, rect: Rect) -> Rect {
        Rect::new(rect.x, rect.y - self.tabs[self.tab].scroll as i32, rect.w, rect.h)
    }
    fn link_at(&self, x: i32, y: i32) -> Option<usize> {
        self.blocks.iter().position(|b| y >= BAR && matches!(b.part, Part::Link(..)) && self.place(b.rect).contains(x, y))
    }
    fn tab_rect(&self, i: usize) -> Rect {
        Rect::new(12 + i as i32 * (TAB + 6), 6, TAB, 24)
    }

    fn pointer(&mut self, input: &InputState, ui: &mut Ui) -> bool {
        let (x, y) = (input.mouse_x, input.mouse_y);
        if let Some(find) = &mut self.find {
            find.update(input);
            if find.last_update_redraw() {
                self.caret(ui);
                return true;
            }
        }
        let over = self.link_at(x, y);
        if over.is_some() {
            pointer::want(Shape::Hand);
        }
        if input.mouse_pressed {
            self.held = over;
            if let Some(tab) = (0..self.tabs.len()).find(|&i| self.tab_rect(i).contains(x, y)) {
                self.tab = tab;
                self.changed(ui);
                return true;
            }
        }
        if input.mouse_released {
            if let Some(Part::Link(_, to)) = self.held.take().filter(|&held| over == Some(held)).map(|i| self.blocks[i].part) {
                self.go(to, ui);
                return true;
            }
        }
        false
    }

    fn block(&self, fb: &mut Surface, block: &Block, theme: &Theme) {
        let at = self.place(block.rect);
        if at.y + at.h + 40 < 0 || at.y - 40 > self.size.1 {
            return;
        }
        let s = fb.ui_scale() as f32;
        let area = |r: Rect| Area::new(r.x as f32 * s, r.y as f32 * s, r.w as f32 * s, r.h as f32 * s);
        if self.found(block) {
            drawing::rounded_rect(fb, at.x - 8, at.y - 3, at.w + 16, at.h + 4, 6, theme.widget_bg);
        }
        match block.part {
            Part::Picture(_) => {
                let round = Corners::round(16.0 * s);
                let under = Area { y: area(at).y + 8.0 * s, ..area(at) };
                paint::shadow(fb, under, round, 12.0 * s, Rgba::new(0, 0, 0, 110), Some((area(at), round)));
                if let Some(picture) = &self.picture {
                    let from = Area::new(0.0, 0.0, blit::Source::width(picture) as f32, blit::Source::height(picture) as f32);
                    paint::fill_with(fb, area(at), round, Fill::Picture { source: picture, from, to: area(at), smooth: true, repeat: false }, Style::PLAIN);
                }
            }
            Part::Cards(cards) => {
                let wide = (at.w - 40) / 3;
                for (i, (words, [from, to])) in cards.into_iter().enumerate() {
                    let card = Rect::new(at.x + i as i32 * (wide + 20), at.y, wide, at.h);
                    let (a, round) = (area(card), Corners::round(14.0 * s));
                    let color = |c: u32| Rgba::new((c >> 16) as u8, (c >> 8) as u8, c as u8, 255);
                    let stops = [Stop { at: 0.0, color: color(from) }, Stop { at: 1.0, color: color(to) }];
                    paint::shadow(fb, Area { y: a.y + 5.0 * s, ..a }, round, 8.0 * s, Rgba { a: 120, ..color(to) }, Some((a, round)));
                    paint::fill_with(fb, a, round, Fill::Linear { from: [a.x, a.y], to: [a.x + a.w, a.y + a.h], stops: &stops, repeat: false }, Style::PLAIN);
                    // Light from above.
                    let light = [Stop { at: 0.0, color: Rgba::new(255, 255, 255, 90) }, Stop { at: 1.0, color: Rgba::new(255, 255, 255, 0) }];
                    let fill = Fill::Radial { center: [a.x + a.w * 0.3, a.y], radii: [a.w * 0.7, a.h * 0.8], stops: &light, repeat: false };
                    paint::fill_with(fb, a, round, fill, Style::PLAIN);
                    let foot = Rect::new(card.x + 14, card.y + card.h - 36, card.w - 28, 26);
                    text::draw_in(fb, words, &foot, Align::Left, 17.0, breengel::Color::rgb(255, 255, 255), theme);
                }
            }
            _ => {
                let link = matches!(block.part, Part::Link(..));
                let color = if link { theme.accent } else { theme.text_primary };
                let high = Self::line(block.size, theme);
                for (i, line) in block.lines.iter().enumerate() {
                    let row = Rect::new(at.x, at.y + i as i32 * high, at.w, high);
                    // A line that begins from the right stands at the right.
                    let align = if text::runs_backward(line) { Align::Right } else { Align::Left };
                    text::draw_in(fb, line, &row, align, block.size, color, theme);
                    if link {
                        drawing::fill_rect(fb, row.x, row.y + high - 3, text::text_width_at(line.as_bytes(), block.size, theme), 1, color);
                    }
                }
            }
        }
    }

    fn bar(&self, fb: &mut Surface, theme: &Theme) {
        let s = fb.ui_scale() as f32;
        let bar = Area::new(0.0, 0.0, self.size.0 as f32 * s, BAR as f32 * s);
        fb.blur_behind(bar, Corners::SQUARE, 14.0 * s);
        paint::fill(fb, bar, Corners::SQUARE, Rgba { a: 170, ..theme.widget_bg.into() }, Style::PLAIN);
        drawing::fill_rect(fb, 0, BAR - 1, self.size.0, 1, theme.panel_bg);
        for (i, tab) in self.tabs.iter().enumerate() {
            let r = self.tab_rect(i);
            if i == self.tab {
                drawing::rounded_rect(fb, r.x, r.y, r.w, r.h, 7, theme.panel_bg);
            }
            let words = Rect::new(r.x + 10, r.y, r.w - 20, r.h);
            text::draw_in(fb, Self::title(&tab.history[tab.at]), &words, Align::Center, 13.0, if i == self.tab { theme.text_primary } else { theme.text_secondary }, theme);
        }
        text::draw_in(fb, self.address(), &Rect::new(16, 36, self.size.0 - 280, 24), Align::Left, 13.0, theme.text_secondary, theme);
        if let Some(find) = &self.find {
            find.draw(fb, theme);
        }
    }
}

impl App for Reader {
    fn event(&mut self, event: &UiEvent<'_>, ui: &mut Ui) -> Handled {
        let redraw = |yes: bool| if yes { Handled::Redraw } else { Handled::NoChange };
        match *event {
            UiEvent::Layout => self.changed(ui),
            UiEvent::Menu(item) => self.chosen(item, ui),
            UiEvent::Pointer(input) => return redraw(self.pointer(&input, ui)),
            UiEvent::ScrollBy { dy, phase, .. } => {
                let now = self.tabs[self.tab].scroll;
                return redraw(phase != Phase::Began && self.scroll_to(now - dy));
            }
            UiEvent::OpenAddress(address) => self.go(address, ui),
            UiEvent::Open(path) => self.go(&format!("file://{}", path.display()), ui),
            UiEvent::Marked { text, selected } => {
                let Some(find) = &mut self.find else { return Handled::NoChange };
                find.set_marked(text, selected);
                self.caret(ui);
            }
            UiEvent::Key(key) => {
                if let Some(find) = &mut self.find {
                    if key.key == Key::Escape {
                        self.search(false, ui);
                    } else if find.key(&key) != TextEvent::None {
                        self.show_found();
                    }
                    self.caret(ui);
                    return Handled::Redraw;
                }
                let (now, page) = (self.tabs[self.tab].scroll, (self.size.1 - BAR - 40) as f32);
                return redraw(match key.key {
                    Key::Down => self.scroll_to(now + 40.0),
                    Key::Up => self.scroll_to(now - 40.0),
                    Key::PageDown | Key::Space => self.scroll_to(now + page),
                    Key::PageUp => self.scroll_to(now - page),
                    Key::Home => self.scroll_to(0.0),
                    Key::End => self.scroll_to(f32::MAX),
                    _ => false,
                });
            }
            UiEvent::WindowFocus(_) => {}
            _ => return Handled::NoChange,
        }
        Handled::Redraw
    }

    fn draw(&mut self, fb: &mut Surface, theme: &Theme) {
        let losses = libgfx::surface::losses();
        if self.picture.is_none() || self.losses != losses {
            self.losses = losses;
            self.picture = libimg::Decoded::png(PICTURE).ok().and_then(|picture| Texture::from_decoded(picture).ok());
        }
        fb.clear(theme.panel_bg);
        for block in &self.blocks {
            self.block(fb, block, theme);
        }
        self.bar(fb, theme);
    }

    fn fine_scroll(&self) -> bool {
        true
    }

    fn tree(&self) -> Tree {
        let whole = Rect::new(0, 0, self.size.0, self.size.1);
        let below = Rect::new(0, BAR, self.size.0, (self.size.1 - BAR).max(0));
        let node = |key: String, parent: &str, role, name: &str, rect: Rect, clip: Rect| {
            let sides = |r: Rect| [r.x, r.y, r.w, r.h].map(i64::from);
            Node {
                key, parent: (!parent.is_empty()).then(|| parent.into()), role, name: name.into(), value: "".into(), bounds: sides(rect), clip: sides(clip),
                flags: vec![Flag::Enabled, Flag::Visible],
            }
        };
        let mut children = vec![node("page/tabs".into(), "page", Role::Tablist, "Tabs", Rect::new(0, 0, self.size.0, 32), whole)];
        for (i, tab) in self.tabs.iter().enumerate() {
            let mut tab = node(format!("page/tabs/{i}"), "page/tabs", Role::Tab, Self::title(&tab.history[tab.at]), self.tab_rect(i), whole);
            if i == self.tab {
                tab.flags.push(Flag::Selected);
            }
            children.push(tab);
        }
        let mut address = node("page/address".into(), "page", Role::Label, "Address", Rect::new(16, 36, self.size.0 - 280, 24), whole);
        address.value = self.address().into();
        children.push(address);
        if let Some(find) = &self.find {
            children.extend(find.tree_nodes("page/find", Some("page"), whole, Theme::active()));
        }
        let all = Rect::new(0, BAR, self.size.0, self.height - BAR);
        children.push(node("page/text".into(), "page", Role::Page, Self::title(self.address()), self.place(all), below));
        for (i, block) in self.blocks.iter().enumerate() {
            let (role, name, value) = match block.part {
                Part::Heading(words) => (Role::Heading, words, 1.into()),
                Part::Text(words) => (Role::Text, words, "".into()),
                Part::Link(words, to) => (Role::Link, words, to.into()),
                Part::Picture(what) => (Role::Image, what, "".into()),
                Part::Cards(cards) => {
                    children.extend(cards.iter().enumerate().map(|(n, (words, _))| {
                        let at = self.place(block.rect);
                        let wide = (at.w - 40) / 3;
                        node(format!("page/text/{i}/{n}"), "page/text", Role::Text, words, Rect::new(at.x + n as i32 * (wide + 20), at.y, wide, at.h), below)
                    }));
                    continue;
                }
            };
            let mut node = node(format!("page/text/{i}"), "page/text", role, name, self.place(block.rect), below);
            node.value = value;
            children.push(node);
        }
        Tree { root: node("page".into(), "", Role::Window, Self::title(self.address()), whole, whole), children }
    }
}

/// How the page looks, as a PNG file with two pixels to the unit.
fn picture(path: &str, address: Option<&str>, scroll: f32) -> Result<(), Box<dyn std::error::Error>> {
    use libgfx::surface::Format;
    breengel::system::gpu::set_mode(1);
    let scale = breengel::system::gpu::current_mode().map_or(1, |mode| mode.scale);
    let (width, height) = (SIZE.0 as usize * scale as usize, SIZE.1 as usize * scale as usize);
    let mut surface = Surface::new(width, height, Format::BGRX).map_err(|e| format!("{e:?}"))?;
    let mut ui = Ui::new((width as u32, height as u32), scale, 0);
    let mut reader = Reader::new();
    if let Some(address) = address {
        reader.tabs[0].history = vec![address.into()];
    }
    reader.event(&UiEvent::Layout, &mut ui);
    reader.scroll_to(scroll);
    surface.batch(|fb| reader.draw(fb, Theme::active()));
    let mut pixels = vec![0; width * height * 4];
    surface.read(&mut pixels, width * 4).map_err(|e| format!("reading the picture back: errno {}", -e))?;
    pixels.chunks_exact_mut(4).for_each(|pixel| pixel[3] = 255);
    let image = libimg::png::Image { width: width as u32, height: height as u32, pixels };
    std::fs::write(path, libimg_encode::encode(&image).map_err(|e| format!("{e:?}"))?)?;
    println!("{path}: {width} by {height}");
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    match &arguments.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["--picture", file, more @ ..] => picture(file, more.first().copied(), more.get(1).and_then(|y| y.parse().ok()).unwrap_or(0.0)),
        more => Ok(app::run("Letters", SIZE, &mut Reader { say: more == ["--say"], ..Reader::new() })?),
    }
}
