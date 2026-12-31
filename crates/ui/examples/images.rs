//! Draws every page and state into `crates/ui/images/`, without opening a window:
//! `cargo run -p ratonera-ui --example images`, or only some with a part of their names after it.
#[path = "../tests/it/common.rs"]
mod common;
#[path = "../tests/it/scenes.rs"]
mod scenes;

use common::Desk;
use ratonera_ui::window::Palette;
use slint::ComponentHandle;
use slint::language::ColorScheme;
use std::path::Path;

type Error = Box<dyn std::error::Error>;

/// The smallest that the window can be, the one it opens with, and a large one.
const SIZES: [[u16; 2]; 3] = [[880, 460], [1080, 620], [1280, 800]];

fn main() -> Result<(), Error> {
    let wanted: Vec<String> = std::env::args().skip(1).collect();
    let is_wanted = |name: &str| wanted.is_empty() || wanted.iter().any(|w| name.contains(w));
    for scene in scenes::ALL.iter().filter(|s| is_wanted(s.name)) {
        for dark in [true, false] {
            for size in SIZES {
                draw(scene, size, 1.0, dark)?;
            }
            // Sharp at other scales too.
            if ["touchpad", "buttons"].contains(&scene.name) {
                draw(scene, SIZES[1], 1.5, dark)?;
            }
        }
    }
    Ok(())
}

fn draw(scene: &scenes::Scene, size: [u16; 2], scale: f32, dark: bool) -> Result<(), Error> {
    let desk: Desk = scene.open(size, scale);
    let scheme = if dark {
        ColorScheme::Dark
    } else {
        ColorScheme::Light
    };
    desk.window.global::<Palette>().set_color_scheme(scheme);
    desk.settle();

    let image = desk.window.window().take_snapshot()?;
    let theme = if dark { "dark" } else { "light" };
    let percent = (scale * 100.) as u32;
    let [width, height] = size;
    let file = format!("{}-{width}x{height}-{percent}-{theme}.png", scene.name);
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("images");
    std::fs::create_dir_all(&path)?;
    let out = std::fs::File::create(path.join(&file))?;
    let mut encoder =
        png::Encoder::new(std::io::BufWriter::new(out), image.width(), image.height());
    // Nothing is transparent.
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_compression(png::Compression::High);
    let (pixels, _) = image.as_bytes().as_chunks::<4>();
    let pixels: Vec<u8> = pixels.iter().flat_map(|p| p[..3].to_vec()).collect();
    encoder.write_header()?.write_image_data(&pixels)?;
    println!("{file}");
    Ok(())
}
