//! `devices/<id>.svg`: the shape of a mouse as data. Only outlines matter; its colours are ignored,
//! so that every mouse looks the same in both themes. See `agents/window.md`.
use include_dir::{Dir, include_dir};
use kurbo::{Affine, BezPath, Line, ParamCurve, ParamCurveNearest, Point, Rect, Shape};
use ratonera_model::{BTN_LEFT, BTN_MIDDLE, BTN_RIGHT, BTN_SIDE, ButtonId, Mouse};
use std::collections::BTreeMap;
use usvg::tiny_skia_path::PathSegment;

static DEVICES: Dir<'_> = include_dir!("$CARGO_MANIFEST_DIR/../../devices");
/// For a mouse that nobody has drawn, by what its thumb has.
const NO_THUMB: &str = include_str!("../../assets/generic.svg");
const THUMB: &str = include_str!("../../assets/generic-thumb.svg");
const MANY: &str = include_str!("../../assets/generic-many.svg");
/// Many mice claim up to five buttons beside the usual three without having them.
const FROM_MANY: usize = 6;
/// Where the pad in `MANY` starts.
const PAD_TOP: f64 = 302.;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Drawing {
    pub width: f32,
    pub height: f32,
    pub body: BezPath,
    pub details: Vec<BezPath>,
    /// By button id.
    pub buttons: BTreeMap<String, BezPath>,
    /// By the number of the light.
    pub lights: BTreeMap<u8, BezPath>,
}

impl Drawing {
    pub fn of_mouse(mouse: &Mouse) -> Self {
        let known = mouse.spec.as_ref().and_then(|s| Self::of_device(&s.id));
        known.unwrap_or_else(|| Self::generic(mouse))
    }

    /// One of the three with the buttons that this mouse has. Those that are not on it are marked
    /// with a dot by the page.
    fn generic(mouse: &Mouse) -> Self {
        // The id of each, its code, and where the device file has it.
        let all: Vec<(String, u16, Option<[f32; 2]>)> = match &mouse.spec {
            Some(spec) => { spec.buttons.iter() }
                .filter_map(|b| Some((b.id.to_string(), b.code()?, Some(b.at))))
                .collect(),
            None => { mouse.capabilities.buttons.iter() }
                .flat_map(|b| &b.remappable)
                .chain([&ButtonId::Linux(BTN_LEFT)])
                .filter_map(|id| match id {
                    ButtonId::Linux(code) => Some((id.to_string(), *code, None)),
                    ButtonId::Named(_) => None,
                })
                .collect(),
        };
        // Where their places are known, only those that are really there.
        let is_at_thumb = |at: [f32; 2]| at[0] < 0.3 && at[1] > 0.3;
        let thumb = { all.iter() }
            .filter(|(_, code, at)| *code >= BTN_SIDE && at.is_none_or(is_at_thumb))
            .count();
        let svg = match thumb {
            0 => NO_THUMB,
            1..FROM_MANY => THUMB,
            _ => MANY,
        };
        let mut drawing = Self::parse(svg).expect("checked by a test");
        let shapes = std::mem::take(&mut drawing.buttons);
        for (id, shape) in shapes {
            let Some(code) = id.strip_prefix("linux:").and_then(|n| n.parse().ok()) else {
                continue;
            };
            let button = all.iter().find(|(_, c, _)| *c == code);
            let is_usual = [BTN_LEFT, BTN_RIGHT, BTN_MIDDLE].contains(&code);
            let is_here = |at: [f32; 2]| {
                let [x, y] = [at[0] * drawing.width, at[1] * drawing.height];
                shape.contains(Point::new(x.into(), y.into()))
            };
            match button {
                Some((id, _, at)) if at.is_none_or(is_here) => {
                    drawing.buttons.insert(id.clone(), shape);
                }
                // One that has not told its buttons yet.
                None if is_usual && mouse.capabilities.buttons.is_none() => {
                    drawing.buttons.insert(id, shape);
                }
                // The body looks wrong without them, wherever somebody has put their marks.
                _ if is_usual => {
                    drawing.details.push(shape);
                }
                _ => {}
            }
        }
        if svg == MANY {
            drawing.add_pad();
        }
        drawing
    }

    /// Under the keys for the thumb that there are, open to the edge of the mouse.
    fn add_pad(&mut self) {
        let keys = self.buttons.values().map(Shape::bounding_box);
        let keys = keys.filter(|key| key.y0 > PAD_TOP);
        let end = keys.map(|key| key.y1).fold(PAD_TOP, f64::max) + 14.;
        let across = Line::new((0., end), (f64::from(self.width) / 2., end));
        let edge = { self.body.segments() }
            .flat_map(|s| s.intersect_line(across))
            .map(|hit| across.eval(hit.line_t).x)
            .fold(f64::MAX, f64::min);
        let mut pad = BezPath::new();
        pad.move_to((68., PAD_TOP));
        pad.curve_to((100., 292.), (140., 294.), (166., 298.));
        pad.curve_to((178., 300.), (182., 308.), (182., 320.));
        pad.line_to((184., end - 16.));
        pad.curve_to((184., end - 5.), (178., end), (168., end));
        pad.line_to((edge, end));
        self.details.push(pad);
    }

    /// Where a button is that no device file has: the middle of its shape.
    pub fn place(&self, button: &str) -> Option<[f32; 2]> {
        let middle = self.buttons.get(button)?.bounding_box().center();
        Some([middle.x as f32 / self.width, middle.y as f32 / self.height])
    }

    /// Every button has a mark instead, for whoever wants to move it.
    pub fn with_marks(mut self) -> Self {
        let shapes = std::mem::take(&mut self.buttons).into_values();
        // Below the ridges of the wheel.
        self.details.splice(0..0, shapes);
        self
    }

    /// `None` when this mouse has no drawing yet.
    pub fn of_device(id: &str) -> Option<Self> {
        let svg = DEVICES.get_file(format!("{id}.svg"))?;
        Self::parse(svg.contents_utf8()?).ok()
    }

    /// Messages are for someone drawing their first mouse.
    pub fn parse(svg: &str) -> Result<Self, String> {
        let tree = usvg::Tree::from_str(svg, &usvg::Options::default())
            .map_err(|e| format!("this is not a readable SVG: {e}"))?;
        let mut found = Self {
            width: tree.size().width(),
            height: tree.size().height(),
            body: BezPath::new(),
            details: vec![],
            buttons: BTreeMap::new(),
            lights: BTreeMap::new(),
        };
        found.collect(tree.root())?;
        if found.body.is_empty() {
            return Err("a path with the id \"body\" is missing: the outline of the mouse".into());
        }
        Ok(found)
    }

    fn collect(&mut self, group: &usvg::Group) -> Result<(), String> {
        for node in group.children() {
            match node {
                usvg::Node::Group(group) => self.collect(group)?,
                usvg::Node::Path(path) => {
                    let shape = outline(path);
                    let id = path.id();
                    if id == "body" {
                        self.body = shape;
                    } else if let Some(button) = id.strip_prefix("button-") {
                        self.buttons.insert(button.into(), shape);
                    } else if let Some(light) = id.strip_prefix("light-") {
                        let light = light.parse();
                        let light = light.map_err(|_| format!("\"{id}\" needs a number"))?;
                        self.lights.insert(light, shape);
                    } else {
                        self.details.push(shape);
                    }
                }
                _ => return Err("only paths are possible: no pictures and no text".into()),
            }
        }
        Ok(())
    }

    /// Where shapes overlap, the smallest one is meant.
    pub fn button_at(&self, x: f32, y: f32) -> Option<&str> {
        let point = Point::new(x.into(), y.into());
        self.buttons
            .iter()
            .filter(|(_, shape)| shape.contains(point))
            .min_by(|(_, a), (_, b)| a.area().abs().total_cmp(&b.area().abs()))
            .map(|(id, _)| id.as_str())
    }

    /// The light at this place, or one so near that nothing else can be meant: they are small.
    pub fn light_at(&self, x: f32, y: f32) -> Option<u8> {
        let point = Point::new(x.into(), y.into());
        let reach = f64::from(self.width) / 25.;
        let far = |shape: &BezPath| {
            if shape.contains(point) {
                return 0.;
            }
            let edges = shape.segments().map(|s| s.nearest(point, 0.1).distance_sq);
            edges.fold(f64::MAX, f64::min).sqrt()
        };
        let lights = self.lights.iter().map(|(id, shape)| (*id, far(shape)));
        let near = lights.filter(|(_, far)| *far <= reach);
        near.min_by(|a, b| a.1.total_cmp(&b.1)).map(|(id, _)| id)
    }

    /// Of the body.
    pub fn bounds(&self) -> Rect {
        self.body.bounding_box()
    }

    /// The place that lines to other buttons go around. `None` for the large buttons in front:
    /// what lies behind them can only be reached across.
    pub fn obstacle(&self, button: &str, at: [f32; 2]) -> Option<Rect> {
        let Some(shape) = self.buttons.get(button) else {
            // Its round mark.
            let middle = Point::new((at[0] * self.width).into(), (at[1] * self.height).into());
            let half = f64::from(self.width) / 21.;
            return Some(Rect::from_center_size(middle, (2. * half, 2. * half)));
        };
        let place = shape.bounding_box();
        (place.area() < self.bounds().area() / 20.).then_some(place)
    }
}

fn outline(path: &usvg::Path) -> BezPath {
    let at = |p: usvg::tiny_skia_path::Point| Point::new(p.x.into(), p.y.into());
    let mut shape = BezPath::new();
    for segment in path.data().segments() {
        match segment {
            PathSegment::MoveTo(p) => shape.move_to(at(p)),
            PathSegment::LineTo(p) => shape.line_to(at(p)),
            PathSegment::QuadTo(a, p) => shape.quad_to(at(a), at(p)),
            PathSegment::CubicTo(a, b, p) => shape.curve_to(at(a), at(b), at(p)),
            PathSegment::Close => shape.close_path(),
        }
    }
    let t = path.abs_transform();
    let t = [t.sx, t.ky, t.kx, t.sy, t.tx, t.ty].map(f64::from);
    Affine::new(t) * shape
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Half of the dot at the end of a line, in the smallest drawing.
    const DOT: f64 = 8.;

    /// Runs in CI for every contributed drawing.
    #[test]
    fn every_drawing_fits_its_device_file() {
        for svg in [NO_THUMB, THUMB, MANY] {
            let drawing = Drawing::parse(svg).unwrap();
            for id in drawing.buttons.keys() {
                let [x, y] = drawing.place(id).unwrap();
                let [x, y] = [x * drawing.width, y * drawing.height];
                assert_eq!(drawing.button_at(x, y), Some(&**id));
                assert!(matches!(ButtonId::from(&**id), ButtonId::Linux(_)), "{id}");
                let edge = drawing.buttons[id].segments();
                let dot = Point::new(x.into(), y.into());
                let edge = edge.map(|s| s.nearest(dot, 0.1).distance_sq.sqrt());
                assert!(edge.fold(f64::MAX, f64::min) >= DOT, "{id}");
            }
        }
        let files = DEVICES.files().map(|f| f.path());
        let svgs = files.filter(|p| p.extension().is_some_and(|e| e == "svg"));
        for path in svgs {
            let id = path.file_stem().unwrap().to_str().unwrap();
            let shown = path.display();
            let bytes = DEVICES.get_file(path).unwrap();
            assert!(bytes.contents().len() < 200_000, "{shown}: over 200 KB");
            let text = bytes.contents_utf8().unwrap();
            for private in ["inkscape:", "sodipodi:", "/home/", "<text"] {
                assert!(
                    !text.contains(private),
                    "devices/{shown}: it has \"{private}\" in it, which can tell your name or your \
                     folders. In Inkscape save it as \"Plain SVG\", without text"
                );
            }
            let drawing = Drawing::parse(text).unwrap_or_else(|e| panic!("devices/{shown}: {e}"));
            let spec = ratonera_model::device::named(id)
                .unwrap_or_else(|| panic!("devices/{shown}: there is no {id}.toml"));
            for b in &spec.buttons {
                let name = b.id.to_string();
                let [x, y] = b.at;
                let hit = drawing.button_at(x * drawing.width, y * drawing.height);
                assert_eq!(
                    hit,
                    Some(name.as_str()),
                    "devices/{shown}: 'at' of the button '{name}' is not on its shape"
                );
                let dot = Point::new((x * drawing.width).into(), (y * drawing.height).into());
                let edge = drawing.buttons[&name].segments();
                let edge = edge.map(|s| s.nearest(dot, 0.1).distance_sq.sqrt());
                assert!(
                    edge.fold(f64::MAX, f64::min) >= DOT,
                    "devices/{shown}: 'at' of the button '{name}' is too close to its outline"
                );
            }
            for led in &spec.leds {
                let [x, y] = led.at;
                let hit = drawing.light_at(x * drawing.width, y * drawing.height);
                let is_drawn = !drawing.lights.is_empty();
                assert_eq!(
                    hit,
                    is_drawn.then_some(led.id),
                    "devices/{shown}: 'at' of the light {} is not on its shape",
                    led.id
                );
            }
            for id in drawing.lights.keys() {
                assert!(
                    spec.leds.iter().any(|led| led.id == *id),
                    "devices/{shown}: the .toml has no light {id}"
                );
            }
            for name in drawing.buttons.keys() {
                assert!(
                    spec.buttons.iter().any(|b| b.id.to_string() == *name),
                    "devices/{shown}: {id}.toml has no button '{name}'"
                );
            }
        }
    }

    #[test]
    fn a_mouse_without_a_drawing_gets_one_with_its_buttons() {
        let drawn = |buttons| {
            let mouse = crate::demo::unknown("Mouse", buttons).mouse;
            let drawing = Drawing::of_mouse(&mouse);
            drawing.buttons.into_keys().collect::<Vec<_>>()
        };
        let first = |n: u16| (0..n).map(|i| format!("linux:{}", BTN_LEFT + i));
        assert_eq!(drawn(3), first(3).collect::<Vec<_>>());
        assert_eq!(drawn(4), first(4).collect::<Vec<_>>());
        // The others are nowhere in particular.
        assert_eq!(drawn(8), first(5).collect::<Vec<_>>());
        assert_eq!(drawn(9), first(9).collect::<Vec<_>>());
        assert_eq!(drawn(16), first(16).collect::<Vec<_>>());
    }

    /// The pad is no larger than what is on it.
    #[test]
    fn the_pad_ends_under_its_last_key() {
        for n in 9..=16 {
            let mouse = crate::demo::unknown("Mouse", n).mouse;
            let drawing = Drawing::of_mouse(&mouse);
            let keys = drawing.buttons.values().map(Shape::bounding_box);
            let last = keys.map(|key| key.y1).fold(0., f64::max);
            let pad = drawing.details.last().unwrap().bounding_box();
            assert!((pad.y1 - last - 14.).abs() < 1., "{n}: {pad:?} {last}");
            assert!(pad.x0 > drawing.bounds().x0 - 1., "{n}: {pad:?}");
        }
    }

    #[test]
    fn groups_moves_and_overlaps() {
        let d = Drawing::parse(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100" fill="red">
                 <path id="body" d="M0 0H100V100H0Z"/>
                 <g transform="translate(10 0)">
                   <path id="button-big" d="M0 0H50V50H0Z"/>
                   <path id="button-small" d="M20 20H30V30H20Z"/>
                 </g>
               </svg>"#,
        )
        .unwrap();
        assert_eq!(d.button_at(5., 5.), None);
        assert_eq!(d.button_at(12., 5.), Some("big"));
        assert_eq!(d.button_at(35., 25.), Some("small"));
    }

    /// They are a few pixels wide on a small screen.
    #[test]
    fn a_light_is_found_from_nearby() {
        let d = Drawing::parse(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
                 <path id="body" d="M0 0H100V100H0Z"/>
                 <path id="light-1" d="M10 50H20V55H10Z"/>
                 <path id="light-7" d="M21 50H30V55H21Z"/>
               </svg>"#,
        )
        .unwrap();
        for (x, y, light) in [
            (15., 52., Some(1)),
            (19.5, 48., Some(1)),
            (22., 58., Some(7)),
            (15., 70., None),
        ] {
            assert_eq!(d.light_at(x, y), light, "{x} {y}");
        }
    }

    #[test]
    fn mistakes_are_explained() {
        let svg = |inside: &str| {
            Drawing::parse(&format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 9 9">{inside}</svg>"#
            ))
            .unwrap_err()
        };
        assert!(svg("").contains("\"body\" is missing"));
        assert!(svg(r#"<path id="light-left" d="M0 0H9V9Z"/>"#).contains("needs a number"));
        assert!(svg("<path").contains("not a readable SVG"));
    }
}
