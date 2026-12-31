//! Makes the pictures of the documents in `docs/images/`, without opening a window. The last one,
//! a short film of a hand at work, needs ffmpeg:
//! `cargo run -p ratonera-ui --example readme`, or only some with a part of their names after it.
#[path = "../tests/it/common.rs"]
mod common;
#[path = "../tests/it/scenes.rs"]
mod scenes;

use common::{Desk, Service, with_mouse};
use i_slint_backend_testing::{ElementHandle, mock_elapsed_time};
use kurbo::{BezPath, ParamCurveNearest, Point, Shape};
use ratonera_model::{Action, DpiSettings, SharedProfile};
use ratonera_ui::demo;
use ratonera_ui::window::{Page, Palette};
use slint::language::ColorScheme;
use slint::platform::{PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, PhysicalSize, Rgba8Pixel, SharedPixelBuffer};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

type Error = Box<dyn std::error::Error>;
type Picture = SharedPixelBuffer<Rgba8Pixel>;

/// As small as the window can be without a narrow column: a page on GitHub is about 830 wide, and the
/// letters have to be read there.
const SIZE: [u16; 2] = [1000, 600];
/// The name of each file, and the scene of `tests/it/scenes.rs` in it.
const PICTURES: [(&str, &str); 3] = [
    ("lighting", "lights-each"),
    ("macros", "macros"),
    ("touchpad", "touchpad"),
];
const FILM: &str = "ratonera.gif";
const PER_SECOND: u16 = 20;
const FRAME: Duration = Duration::from_millis(1000 / PER_SECOND as u64);
/// Above it is the outline of the arrow, and its tip is at 0, 0.
const ARROW: &str = "M 0 0 V 17 L 4 13.4 L 6.7 19.4 L 9.6 18.1 L 7 12.3 H 12.2 Z";

fn main() -> Result<(), Error> {
    let wanted: Vec<String> = std::env::args().skip(1).collect();
    let is_wanted = |name: &str| wanted.is_empty() || wanted.iter().any(|w| name.contains(w));
    for (name, scene) in PICTURES {
        for theme in [ColorScheme::Dark, ColorScheme::Light] {
            let is_dark = theme == ColorScheme::Dark;
            let file = format!("{name}-{}.png", if is_dark { "dark" } else { "light" });
            if is_wanted(&file) {
                let scene = scenes::ALL.iter().find(|s| s.name == scene);
                let desk = scene.ok_or(name)?.open(SIZE, 1.0);
                save(&seen(&desk, theme)?, &file)?;
            }
        }
    }
    if is_wanted("social.png") {
        save(&social()?, "social.png")?;
    }
    if is_wanted(FILM) {
        film()?;
    }
    Ok(())
}

fn at(file: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/images")
        .join(file)
}

fn seen(desk: &Desk, theme: ColorScheme) -> Result<Picture, Error> {
    desk.window.global::<Palette>().set_color_scheme(theme);
    // Until it no longer says what was done last.
    for _ in 0..10 {
        mock_elapsed_time(Duration::from_secs(1));
        desk.settle();
    }
    Ok(desk.window.window().take_snapshot()?)
}

fn save(picture: &Picture, file: &str) -> Result<(), Error> {
    let out = std::io::BufWriter::new(std::fs::File::create(at(file))?);
    let mut encoder = png::Encoder::new(out, picture.width(), picture.height());
    // Nothing is transparent.
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_compression(png::Compression::High);
    let pixels = picture.as_slice().iter().flat_map(|p| [p.r, p.g, p.b]);
    let pixels: Vec<u8> = pixels.collect();
    encoder.write_header()?.write_image_data(&pixels)?;
    println!("{file}");
    Ok(())
}

// What a link to the project shows in a chat.

slint::slint! {
    #[edition = "1.19"]
    import "assets/fonts/NotoSans-Regular.ttf";
    import "assets/fonts/NotoSans-Bold.ttf";
    export component Social inherits Window {
        in property <image> page;
        width: 1280px;
        height: 640px;
        background: #1f4537;
        default-font-family: "Noto Sans";
        Image {
            x: 64px; y: 124px; width: 160px; height: 160px;
            source: @image-url("../../packaging/icons/io.github.ratonera.svg");
        }
        Text { x: 72px; y: 300px; text: "Ratonera"; font-size: 68px; font-weight: 700; color: #f4f7f5; }
        Text { x: 72px; y: 400px; text: "A simple, lightweight app\nto manage your mouse on Linux."; font-size: 28px; color: #c3d4ca; }
        Image { x: 540px; y: 96px; width: 1000px; height: 600px; source: root.page; }
    }
}

fn social() -> Result<Picture, Error> {
    let scene = scenes::ALL.iter().find(|s| s.name == "buttons");
    let page = seen(&scene.ok_or("buttons")?.open(SIZE, 1.0), ColorScheme::Light)?;
    let card = Social::new()?;
    card.set_page(slint::Image::from_rgba8(page));
    card.window().set_size(PhysicalSize::new(1280, 640));
    card.show()?;
    Ok(card.window().take_snapshot()?)
}

// The film

/// A window, and the hand that uses it. Every movement is one of the real pointer, as the window
/// gets it from the desktop.
struct Film {
    desk: Desk,
    at: LogicalPosition,
    is_down: bool,
    arrow: BezPath,
    ffmpeg: Child,
}

/// Forward gets another action, the DPI is dragged, and another profile, chosen from the menu, brings
/// its own of both.
fn film() -> Result<(), Error> {
    let mut mouse = demo::known("g502-x-plus").ok_or("no G502")?;
    // It would say so.
    mouse.simulated = false;
    let host = with_mouse(mouse);
    Service::new(host.clone()).outside(|settings| {
        settings.profiles.push(SharedProfile {
            id: "game".into(),
            name: "Factorio".into(),
            apps: vec!["factorio".into()],
        });
        let game = settings.change("g502-x-plus", &"game".into());
        game.dpi = Some(DpiSettings {
            stages: vec![800, 1200, 1600, 2400, 3200],
            active: 0,
            shift: 400,
        });
        let key = |key| Action::Key {
            key,
            modifiers: vec![],
        };
        // Q and R.
        game.buttons.insert("back".into(), key(16));
        game.buttons.insert("forward".into(), key(19));
        game.buttons.insert("middle".into(), Action::MoveToScroll);
    });
    let desk = Desk::at_mouse(host, SIZE, 1.0);
    let palette = desk.window.global::<Palette>();
    palette.set_color_scheme(ColorScheme::Dark);
    desk.settle();

    let mut film = Film {
        desk,
        at: LogicalPosition::new(760., 440.),
        is_down: false,
        arrow: BezPath::from_svg(ARROW)?,
        ffmpeg: ffmpeg()?,
    };
    film.rests(0.4)?;
    film.clicks("Forward", 0.6)?;
    film.rests(0.4)?;
    film.clicks("Copy", 0.6)?;
    film.rests(0.5)?;
    film.clicks("Close", 0.5)?;
    film.rests(0.4)?;
    film.drags_dpi_to(0.54, 1.0)?;
    film.rests(0.5)?;
    film.clicks("Profile", 0.7)?;
    film.rests(0.6)?;
    film.clicks("Factorio", 0.4)?;
    film.rests(2.1)?;
    drop(film.ffmpeg.stdin.take());
    if !film.ffmpeg.wait()?.success() {
        return Err("ffmpeg failed".into());
    }
    println!("{FILM}");
    Ok(())
}

fn ffmpeg() -> Result<Child, Error> {
    let [width, height] = SIZE;
    // One palette for all of it, and in each frame only what has changed.
    let palette = "split[a][b];[a]palettegen=stats_mode=diff[p];\
                   [b][p]paletteuse=dither=none:diff_mode=rectangle";
    let child = Command::new("ffmpeg")
        .args(["-loglevel", "error", "-y", "-f", "rawvideo"])
        .args(["-pixel_format", "rgba", "-video_size"])
        .arg(format!("{width}x{height}"))
        .args(["-framerate", &PER_SECOND.to_string(), "-i", "-"])
        .args(["-filter_complex", palette])
        .arg(at(FILM))
        .stdin(Stdio::piped())
        .spawn();
    Ok(child.map_err(|e| format!("{FILM} needs ffmpeg: {e}"))?)
}

impl Film {
    fn sends(&self, event: WindowEvent) {
        self.desk.window.window().dispatch_event(event);
        self.desk.settle();
    }

    fn frame(&mut self) -> Result<(), Error> {
        mock_elapsed_time(FRAME);
        self.desk.settle();
        let mut picture = self.desk.window.window().take_snapshot()?;
        self.draw_hand(&mut picture);
        let to = self.ffmpeg.stdin.as_mut().ok_or("ffmpeg has ended")?;
        Ok(to.write_all(picture.as_bytes())?)
    }

    fn rests(&mut self, seconds: f32) -> Result<(), Error> {
        for _ in 0..frames(seconds) {
            self.frame()?;
        }
        Ok(())
    }

    /// As a hand does: it starts and ends slowly.
    fn goes_to(&mut self, x: f32, y: f32, seconds: f32) -> Result<(), Error> {
        let (from, count) = (self.at, frames(seconds));
        for i in 1..=count {
            let t = i as f32 / count as f32;
            let t = t * t * (3. - 2. * t);
            let position =
                LogicalPosition::new(from.x + (x - from.x) * t, from.y + (y - from.y) * t);
            self.at = position;
            self.sends(WindowEvent::PointerMoved { position });
            self.frame()?;
        }
        Ok(())
    }

    fn presses(&mut self, is_down: bool) -> Result<(), Error> {
        let (position, button) = (self.at, PointerEventButton::Left);
        self.is_down = is_down;
        self.sends(match is_down {
            true => WindowEvent::PointerPressed { position, button },
            false => WindowEvent::PointerReleased { position, button },
        });
        self.rests(0.1)
    }

    /// On what has this name for a screen reader.
    fn clicks(&mut self, name: &str, seconds: f32) -> Result<(), Error> {
        let found = ElementHandle::find_by_accessible_label(&self.desk.window, name).next();
        let there = found.ok_or(format!("no '{name}'"))?;
        let (at, size) = (there.absolute_position(), there.size());
        self.goes_to(at.x + size.width * 0.6, at.y + size.height * 0.6, seconds)?;
        self.rests(0.15)?;
        self.presses(true)?;
        self.presses(false)
    }

    fn drags_dpi_to(&mut self, place: f32, seconds: f32) -> Result<(), Error> {
        let ruler = ElementHandle::find_by_element_type_name(&self.desk.window, "Ruler").next();
        let ruler = ruler.ok_or("no ruler")?;
        let (at, width) = (ruler.absolute_position(), ruler.size().width);
        let line = at.y + 22.;
        let now = self.desk.window.global::<Page>().get_speed_place();
        self.goes_to(at.x + now * width, line, 0.7)?;
        self.rests(0.15)?;
        self.presses(true)?;
        self.goes_to(at.x + place * width, line, seconds)?;
        self.rests(0.2)?;
        self.presses(false)
    }

    /// The desktop draws it, so it is not in the picture of the window.
    fn draw_hand(&self, picture: &mut Picture) {
        const PARTS: i32 = 4;
        let width = picture.width() as i32;
        let height = picture.height() as i32;
        let pixels = picture.make_mut_slice();
        let tip = self.at;
        for y in (tip.y as i32 - 16).max(0)..(tip.y as i32 + 24).min(height) {
            for x in (tip.x as i32 - 16).max(0)..(tip.x as i32 + 18).min(width) {
                let pixel = &mut pixels[(y * width + x) as usize];
                let mut sum = [0.; 3];
                for part in 0..PARTS * PARTS {
                    let inside = |at: i32, part: i32| {
                        f64::from(at) + (f64::from(part) + 0.5) / f64::from(PARTS)
                    };
                    let point = Point::new(
                        inside(x, part % PARTS) - f64::from(tip.x),
                        inside(y, part / PARTS) - f64::from(tip.y),
                    );
                    let below = [pixel.r, pixel.g, pixel.b].map(f64::from);
                    let color = self.color_at(point, below);
                    (0..3).for_each(|i| sum[i] += color[i]);
                }
                let [r, g, b] = sum.map(|s| (s / f64::from(PARTS * PARTS)).round() as u8);
                (pixel.r, pixel.g, pixel.b) = (r, g, b);
            }
        }
    }

    /// `point` as seen from the tip.
    fn color_at(&self, point: Point, below: [f64; 3]) -> [f64; 3] {
        let mut edges = self.arrow.segments();
        if self.arrow.contains(point) {
            [255.; 3]
        } else if edges.any(|edge| edge.nearest(point, 0.1).distance_sq < 1.44) {
            [20.; 3]
        } else if self.is_down && point.to_vec2().hypot() < 14. {
            // So that a click can be seen.
            below.map(|c| c * 0.6 + 255. * 0.4)
        } else {
            below
        }
    }
}

fn frames(seconds: f32) -> usize {
    (seconds * f32::from(PER_SECOND)).round() as usize
}
