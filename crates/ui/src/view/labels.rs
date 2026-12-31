//! Places the labels beside the mouse and draws the lines to its buttons. Nobody positions a label
//! by hand: a device file only says where the button is.
//!
//! A line is one curve, level at its label and at its button. The labels of a side have the order of
//! their buttons from top to bottom, whatever the size of the window, so its lines need not cross. Where
//! each of them bends is chosen so that it leads neither across another one nor over another button.
use kurbo::Rect;

/// Where everything goes in an area of this size.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stage {
    height: f32,
    drawing: [f32; 2],
    scale: f32,
    most: usize,
    /// The drawing, with its empty margins.
    pub x: f32,
    pub y: f32,
    /// The labels on each side of the body: how wide the widest is, where those on the left end and
    /// where those on the right start.
    pub column: f32,
    pub left: f32,
    pub right: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Spot {
    /// As in the device file, 0 to 1.
    pub at: [f32; 2],
    /// What the lines of the others go around, in the coordinates of the drawing.
    pub obstacle: Option<Rect>,
    /// Not for what stays as it is on every mouse.
    pub has_label: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Label {
    pub on_left: bool,
    /// In the second column: this much farther from the mouse.
    pub far: f32,
    /// Its middle.
    pub y: f32,
    pub anchor: [f32; 2],
    /// SVG path commands, in the same coordinates.
    pub leader: String,
}

const HEIGHT: f32 = 34.;
/// From one label to the next where there is room, and the least.
const PITCH: f32 = 48.;
const LEAST: f32 = HEIGHT + 4.;
/// The same in two columns, where every second label stands farther away and its line goes through
/// between the two before it.
const PITCH_OF_TWO: f32 = 27.;
const LEAST_OF_TWO: f32 = 22.;
/// So many labels stand on one side in one column, and in two. A label changes its place neither with
/// the size of the window nor when a panel opens, so this does not depend on the room.
pub const COLUMN_OF: usize = 7;
pub const SIDE: usize = 15;
/// The narrowest column that holds the words we use.
pub const COLUMN: f32 = 158.;
const WIDEST: f32 = 220.;
/// Between two columns.
const BETWEEN: f32 = 12.;
/// Between the labels and the body: the least, and where there is room.
const GUTTER: f32 = 28.;
const WIDE_GUTTER: f32 = 64.;
/// Above and below the body.
const EDGE: f32 = 20.;
/// Above the first label and below the last.
const MARGIN: f32 = 6.;
/// Around the end of another line, and between two lines.
const CLEAR: f32 = 9.;
const APART: f32 = 5.;

/// Of the names of buttons, which stand beside a panel. Longer ones are cut, because the mouse must
/// stay large enough to put marks on it.
const NAMES: f32 = 130.;
/// Beside the words.
const AROUND: f32 = 16.;

/// Of words in Noto Sans, near enough: this part of the program has no fonts.
fn width(text: &str) -> f32 {
    let letter = |letter| match letter {
        'i' | 'j' | 'l' | 'I' | ' ' | '.' | ',' | ':' | '\'' => 3.9,
        'f' | 'r' | 't' | '-' | '(' | ')' => 5.6,
        'm' | 'w' | 'M' | 'W' => 12.5,
        _ => 8.4,
    };
    text.chars().map(letter).sum()
}

/// The least width of the labels with these names.
pub fn column_of<'a>(names: impl Iterator<Item = &'a str>) -> f32 {
    let widest = names.map(width).fold(0., f32::max);
    (widest + AROUND + 8.).clamp(72., NAMES)
}

/// In the middle: names that begin alike differ at their end, such as those of the two sides of the
/// wheel.
pub fn cut(text: &str, column: f32) -> String {
    let letters: Vec<char> = text.chars().collect();
    let part = |n: usize| {
        let start: String = letters[..n.div_ceil(2)].iter().collect();
        let end: String = letters[letters.len() - n / 2..].iter().collect();
        format!("{}…{}", start.trim_end(), end.trim_start())
    };
    let fits = |text: &String| width(text) + AROUND <= column;
    if fits(&text.into()) {
        return text.into();
    }
    let shorter = (2..letters.len()).rev().map(part);
    shorter.into_iter().find(fits).unwrap_or(text.into())
}

/// The drawing stays large enough to click on, and the labels of a mouse with many buttons stay
/// apart: in a lower area the page scrolls.
pub fn least_height(spots: &[Spot], most: usize) -> f32 {
    let side = |(_, side): (bool, Vec<usize>)| match side.len() {
        n if !has_two(n, most) => n as f32 * LEAST,
        n => (n - 1) as f32 * LEAST_OF_TWO + HEIGHT,
    };
    let highest = sides(spots, most).map(side).into_iter().fold(0., f32::max);
    (highest + 2. * MARGIN).max(240.)
}

impl Stage {
    /// The body as large as fits between columns of this width at least. `body` is where it lies in
    /// the drawing.
    pub fn fit(
        [width, height]: [f32; 2],
        drawing: [f32; 2],
        body: Rect,
        column: f32,
        most: usize,
        spots: &[Spot],
    ) -> Self {
        let columns = sides(spots, most).map(|(_, side)| 1. + f32::from(has_two(side.len(), most)));
        let between = columns.map(|n| (n - 1.) * BETWEEN);
        let needs = [0, 1].map(|i| columns[i] * column + between[i] + GUTTER);
        let by_height = (height - 2. * EDGE).max(0.) / body.height() as f32;
        let beside = (width - needs[0] - needs[1]).max(0.) / body.width() as f32;
        let scale = by_height.min(beside);
        let [wide, high] = [body.width(), body.height()].map(|v| v as f32 * scale);
        // What is left over goes to both sides.
        let start = needs[0] + (width - needs[0] - needs[1] - wide) / 2.;
        let x = (start - body.x0 as f32 * scale).round();
        let start = x + body.x0 as f32 * scale;
        let rooms = [start, width - start - wide];
        let gutters = [0, 1]
            .map(|i| (rooms[i] - columns[i] * WIDEST - between[i]).clamp(GUTTER, WIDE_GUTTER));
        let widest = [0, 1].map(|i| (rooms[i] - gutters[i].round() - between[i]) / columns[i]);
        Self {
            height,
            drawing,
            scale,
            most,
            x,
            y: ((height - high) / 2. - body.y0 as f32 * scale).round(),
            column: widest[0].min(widest[1]).clamp(0., WIDEST).floor(),
            left: (start - gutters[0]).round(),
            right: (start + wide + gutters[1]).round(),
        }
    }

    /// Of the drawing.
    pub fn size(&self) -> [f32; 2] {
        self.drawing.map(|v| v * self.scale)
    }

    /// Labels come back in the order of the spots, `None` for those without one. `foot` is the room
    /// that something else needs under them.
    pub fn place(&self, spots: &[Spot], foot: f32) -> Vec<Option<Label>> {
        let height = (self.height - 2. * MARGIN - foot).max(0.);
        let mut labels = vec![None; spots.len()];
        let anchors: Vec<[f32; 2]> = spots.iter().map(|s| self.on_page(s.at)).collect();
        for (on_left, side) in sides(spots, self.most) {
            let wanted: Vec<f32> = side.iter().map(|i| anchors[*i][1] - MARGIN).collect();
            let has_two = has_two(side.len(), self.most);
            let ys = match has_two {
                true => {
                    let space = PITCH_OF_TWO.min((height - HEIGHT) / (side.len() - 1) as f32);
                    // The first and the last one are higher than their share.
                    let more = ((HEIGHT - space) / 2.).max(0.);
                    let wanted: Vec<f32> = wanted.iter().map(|y| y - more).collect();
                    let ys = spread(&wanted, height - 2. * more, space);
                    ys.into_iter().map(|y| y + more).collect()
                }
                false => spread(&wanted, height, PITCH),
            };
            let start = if on_left { self.left } else { self.right };
            let ys: Vec<f32> = ys.into_iter().map(|y| (y + MARGIN).round()).collect();
            let ends = side
                .iter()
                .zip(&ys)
                .map(|(i, y)| [[start, *y], anchors[*i]]);
            let lines = self.bend(spots, &side, ends.collect());
            for (k, (i, line)) in side.iter().zip(lines).enumerate() {
                let far = if has_two && k % 2 == 1 {
                    self.column + BETWEEN
                } else {
                    0.
                };
                labels[*i] = Some(Label {
                    on_left,
                    far,
                    y: ys[k],
                    anchor: anchors[*i],
                    leader: line.path(if on_left { start - far } else { start + far }),
                });
            }
        }
        labels
    }

    fn on_page(&self, at: [f32; 2]) -> [f32; 2] {
        [
            self.x + at[0] * self.drawing[0] * self.scale,
            self.y + at[1] * self.drawing[1] * self.scale,
        ]
    }

    /// The lines of one side. Each takes the bend that disturbs the others least, those of the inner
    /// buttons first, and then once more when all are there.
    fn bend(&self, spots: &[Spot], side: &[usize], ends: Vec<[[f32; 2]; 2]>) -> Vec<Line> {
        let mut lines: Vec<Line> = ends
            .iter()
            .map(|ends| Line::new(*ends, [0.5, 0.5]))
            .collect();
        let mut order: Vec<usize> = (0..side.len()).collect();
        let depth = |k: &usize| (ends[*k][1][0] - ends[*k][0][0]).abs();
        order.sort_by(|a, b| depth(b).total_cmp(&depth(a)));
        let taken: Vec<Option<[[f32; 2]; 2]>> = { spots.iter() }
            .map(|spot| {
                let place = spot.obstacle?;
                let corner = |x: f64, y: f64| {
                    [
                        self.x + x as f32 * self.scale,
                        self.y + y as f32 * self.scale,
                    ]
                };
                Some([corner(place.x0, place.y0), corner(place.x1, place.y1)])
            })
            .collect();
        // What a line does to the buttons, which do not move.
        let to_buttons = |k: usize, line: &Line| -> u32 {
            let others = spots.iter().enumerate().filter(|(i, _)| *i != side[k]);
            let cost = |(i, spot): (usize, &Spot)| {
                let is_over = taken[i].is_some_and(|place| line.goes_over(place));
                let far = spot.has_label.then(|| line.distance(self.on_page(spot.at)));
                u32::from(is_over) * 5
                    + match far {
                        Some(far) if far < CLEAR / 2. => 12,
                        Some(far) if far < CLEAR => 2,
                        _ => 0,
                    }
            };
            others.map(cost).sum()
        };
        let bends = bends();
        let mut tried: Vec<Vec<(Line, u32)>> = ends.iter().map(|_| vec![]).collect();
        for round in 0..3 {
            let mut has_changed = false;
            for (n, k) in order.iter().enumerate() {
                let others: Vec<&Line> = match round {
                    0 => order[..n].iter().map(|o| &lines[*o]).collect(),
                    _ => (0..lines.len())
                        .filter(|o| o != k)
                        .map(|o| &lines[o])
                        .collect(),
                };
                // Given up as soon as it is no better than `least`.
                let cost = |line: &Line, to_buttons: u32, least: u32| {
                    let mut cost = to_buttons;
                    for other in &others {
                        if cost >= least {
                            break;
                        }
                        cost += line.disturbs(other);
                    }
                    cost
                };
                // The first of the best ones, which is the softest curve.
                let (mut least, mut best) = (u32::MAX, None);
                if round > 0 {
                    least = cost(&lines[*k], to_buttons(*k, &lines[*k]), least);
                }
                let tried = &mut tried[*k];
                for (i, bend) in bends.iter().enumerate() {
                    if least == 0 {
                        break;
                    }
                    if i == tried.len() {
                        let line = Line::new(ends[*k], *bend);
                        let cost = to_buttons(*k, &line);
                        tried.push((line, cost));
                    }
                    let (line, to_buttons) = &tried[i];
                    let cost = cost(line, *to_buttons, least);
                    if cost < least {
                        (least, best) = (cost, Some(line.clone()));
                    }
                }
                if let Some(best) = best {
                    lines[*k] = best;
                    has_changed = true;
                }
            }
            if !has_changed {
                break;
            }
        }
        lines
    }
}

/// How a line may bend: how far its two ends stay level, as parts of its way from the label. The
/// softest curve comes first, which goes halfway at both.
fn bends() -> Vec<[f32; 2]> {
    const STEPS: u8 = 10;
    let all = (0..=STEPS).flat_map(|a| (0..=STEPS).map(move |b| [a, b]));
    let mut all: Vec<[u8; 2]> = all.collect();
    let away = |n: u8| n.abs_diff(STEPS / 2);
    all.sort_by_key(|[a, b]| (away(*a).max(away(*b)), a.abs_diff(*b)));
    let part = |n: u8| f32::from(n) / f32::from(STEPS);
    all.into_iter().map(|bend| bend.map(part)).collect()
}

const POINTS: usize = 24;

/// From the edge of its label to its button.
#[derive(Clone)]
struct Line {
    ends: [[f32; 2]; 2],
    bend: [f32; 2],
    /// On the way, and always nearer to the button.
    points: [[f32; 2]; POINTS + 1],
}

impl Line {
    fn new(ends: [[f32; 2]; 2], bend: [f32; 2]) -> Self {
        let [[x0, y0], [x1, y1]] = ends;
        let point = |i| {
            let t = i as f32 / POINTS as f32;
            // Of the curve that `path` writes down.
            let level = bend[0] * (1. - t) + bend[1] * t;
            let across = 3. * level * t * (1. - t) + t.powi(3);
            let down = t * t * (3. - 2. * t);
            [x0 + (x1 - x0) * across, y0 + (y1 - y0) * down]
        };
        Self {
            ends,
            bend,
            points: std::array::from_fn(point),
        }
    }

    /// `from`: where its label ends, if that is farther away.
    fn path(&self, from: f32) -> String {
        // Half a pixel, so that a level line one pixel wide is sharp.
        let sharp = |y: f32| y.round() + 0.5;
        let [[x0, y0], [x1, y1]] = self.ends;
        let (y0, y1) = (sharp(y0), sharp(y1));
        let [bend0, bend1] = self.bend.map(|part| x0 + (x1 - x0) * part);
        let before = if from == x0 {
            String::new()
        } else {
            format!("{from} {y0} L ")
        };
        format!("M {before}{x0} {y0} C {bend0:.1} {y0} {bend1:.1} {y1} {x1:.1} {y1}")
    }

    /// Whether nothing of it is so near to this box, seen from above or from the side. Quick, and true
    /// of most.
    fn is_far(&self, [from, to]: [[f32; 2]; 2], near: f32) -> bool {
        (0..2).any(|i| {
            let (a, b) = (self.ends[0][i], self.ends[1][i]);
            a.max(b) < from[i] - near || a.min(b) > to[i] + near
        })
    }

    /// Its height there; `None` beside it.
    fn at(&self, x: f32) -> Option<f32> {
        let is_left = self.points[0][0] < x;
        let next = self
            .points
            .partition_point(|p| p[0] != x && (p[0] < x) == is_left);
        let [x1, y1] = *self.points.get(next)?;
        if x1 == x {
            return Some(y1);
        }
        let [x0, y0] = self.points[next.checked_sub(1)?];
        Some(y0 + (y1 - y0) * (x - x0) / (x1 - x0))
    }

    /// Crossing is much worse than being close.
    fn disturbs(&self, other: &Line) -> u32 {
        let [a, b] = other.ends;
        let corner = |of: fn(f32, f32) -> f32| [of(a[0], b[0]), of(a[1], b[1])];
        if self.is_far([corner(f32::min), corner(f32::max)], APART) {
            return 0;
        }
        let (mut before, mut is_close) = (0., false);
        for [x, y] in self.points {
            let Some(other) = other.at(x) else { continue };
            let apart = y - other;
            if apart * before < 0. || apart == 0. {
                return 20;
            }
            is_close |= apart.abs() < APART;
            before = apart;
        }
        u32::from(is_close)
    }

    fn goes_over(&self, [from, to]: [[f32; 2]; 2]) -> bool {
        !self.is_far([from, to], 2.)
            && self.points.windows(2).any(|p| {
                // Two points are never far apart, so what is between them counts as a whole.
                let is_in = |i: usize| {
                    p[0][i].min(p[1][i]) < to[i] + 2. && p[0][i].max(p[1][i]) > from[i] - 2.
                };
                is_in(0) && is_in(1)
            })
    }

    /// `f32::MAX` where it does not matter.
    fn distance(&self, end: [f32; 2]) -> f32 {
        if self.is_far([end, end], CLEAR) {
            return f32::MAX;
        }
        let far = |p: &[f32; 2]| (p[0] - end[0]).hypot(p[1] - end[1]);
        let above = self.at(end[0]).map(|y| (y - end[1]).abs());
        self.points
            .iter()
            .map(far)
            .chain(above)
            .fold(f32::MAX, f32::min)
    }
}

/// `most` is what a side takes before it gives something away.
fn has_two(labels: usize, most: usize) -> bool {
    most > COLUMN_OF && labels > COLUMN_OF
}

/// The buttons of the left and of the right half, from top to bottom. A side with too many gives away
/// what is nearest to the middle of the mouse.
fn sides(spots: &[Spot], most: usize) -> [(bool, Vec<usize>); 2] {
    let is_left = |i: &usize| spots[*i].at[0] < 0.5;
    let labelled = (0..spots.len()).filter(|i| spots[*i].has_label);
    let (mut left, mut right): (Vec<_>, Vec<_>) = labelled.partition(is_left);
    let room = (left.len() + right.len()).div_ceil(2).max(most);
    let nearest = |side: &[usize]| {
        let middle = |i: &usize| (spots[*i].at[0] - 0.5).abs();
        (0..side.len()).min_by(|a, b| middle(&side[*a]).total_cmp(&middle(&side[*b])))
    };
    for _ in 0..spots.len() {
        let (from, to) = if left.len() > room && right.len() < room {
            (&mut left, &mut right)
        } else if right.len() > room && left.len() < room {
            (&mut right, &mut left)
        } else {
            break;
        };
        if let Some(i) = nearest(from) {
            to.push(from.remove(i));
        }
    }
    for side in [&mut left, &mut right] {
        // Of two at about the same height, the line of the inner one goes above the outer one.
        let height = |i: &usize| spots[*i].at[1] + 0.06 * (spots[*i].at[0] - 0.5).abs();
        side.sort_by(|a, b| height(a).total_cmp(&height(b)));
    }
    [(true, left), (false, right)]
}

/// Moves middles apart by `space`, or as far as there is room, inside 0 to `height` and in the given
/// order: neighbours that would overlap form a group around their common middle.
pub fn spread(wanted: &[f32], height: f32, space: f32) -> Vec<f32> {
    let space = space.min(height / wanted.len().max(1) as f32);
    let mut groups: Vec<(f32, usize)> = vec![];
    let place = |sum: f32, n: usize| {
        let half = n as f32 * space / 2.;
        // Not `clamp`: when the labels fill the whole height, rounding can put the ends in the
        // wrong order, and `clamp` panics then.
        (sum / n as f32).min(height - half).max(half)
    };
    for y in wanted {
        let (mut sum, mut n) = (*y, 1);
        while let Some(&(other, m)) = groups.last() {
            let overlap = place(other, m) + (m + n) as f32 * space / 2. > place(sum, n);
            if !overlap {
                break;
            }
            (sum, n) = (sum + other, n + m);
            groups.pop();
        }
        groups.push((sum, n));
    }
    let tops = groups.into_iter().flat_map(|(sum, n)| {
        let first = place(sum, n) - (n as f32 - 1.) * space / 2.;
        (0..n).map(move |i| first + i as f32 * space)
    });
    tops.collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo;
    use crate::view::View;
    use kurbo::{Affine, BezPath, Line as Straight, ParamCurve, ParamCurveNearest, PathSeg, Point};
    use proptest::prelude::*;

    const BODY: Rect = Rect::new(20., 36., 542., 868.);

    /// Those that there are.
    fn placed(stage: &Stage, spots: &[Spot]) -> Vec<Label> {
        stage.place(spots, 0.).into_iter().flatten().collect()
    }

    fn spots(at: &[[f32; 2]]) -> Vec<Spot> {
        let around = |at: [f32; 2]| Point::new(f64::from(at[0]) * 600., f64::from(at[1]) * 900.);
        let mark = |at| Some(Rect::from_center_size(around(at), (56., 56.)));
        let spot = |at: &[f32; 2]| Spot {
            at: *at,
            obstacle: mark(*at),
            has_label: true,
        };
        at.iter().map(spot).collect()
    }

    proptest! {
        #[test]
        fn labels_never_overlap_or_leave_the_page(
            at in prop::collection::vec([0f32..=1., 0f32..=1.], 1..20),
            width in 520f32..1600., height in 380f32..900.,
        ) {
            let spots = spots(&at);
            let stage = Stage::fit([width, height], [600., 900.], BODY, 60., SIDE, &spots);
            let labels = placed(&stage, &spots);
            prop_assert_eq!(labels.len(), at.len());
            prop_assert!(stage.column >= 58.);
            for (i, a) in labels.iter().enumerate() {
                prop_assert!(a.y >= MARGIN + HEIGHT / 2. - 1.);
                prop_assert!(a.y <= height - MARGIN - HEIGHT / 2. + 1.);
                for b in &labels[..i] {
                    prop_assert!(
                        (a.on_left, a.far) != (b.on_left, b.far) || (a.y - b.y).abs() >= HEIGHT - 1.,
                        "{:?} {:?}", a, b
                    );
                }
            }
        }
    }

    /// Width, height and the least width of a label: of the page alone, and beside the panel in which
    /// buttons are named. Those without a height are as low as a page may be.
    const AREAS: [([f32; 3], usize); 7] = [
        ([820., 430., COLUMN], SIDE),
        ([788., 316., COLUMN], SIDE),
        ([1024., 596., COLUMN], SIDE),
        ([788., 0., COLUMN], SIDE),
        ([628., 389., 96.], COLUMN_OF),
        ([440., 389., 96.], COLUMN_OF),
        ([440., 0., 96.], COLUMN_OF),
    ];

    /// The mice we have drawn, and any other with up to 16 buttons.
    fn mice() -> Vec<View> {
        let known = ratonera_model::device::builtin();
        let known = known.iter().map(|d| demo::known(&d.id).unwrap());
        let mice = known.chain((3..=16).map(|n| demo::unknown("Mouse", n)));
        mice.map(demo::view).collect()
    }

    /// Lines that cross, or that lead through another button or past its end, do not tell which
    /// label is whose.
    #[test]
    fn every_line_leads_to_one_button() {
        for view in mice() {
            let drawing = view.drawing();
            // The left click has no label, but the lines of the others go around it.
            let mut spots = view.spots();
            let mut left = spots.remove(0);
            assert!(!left.has_label && spots.iter().all(|s| s.has_label));
            let buttons = view.buttons().into_iter().skip(1);
            let names: Vec<String> = buttons.map(|b| b.name).collect();
            let mut orders = Vec::new();
            for ([width, height, column], most) in AREAS {
                spots.push(left);
                let area = [width, height.max(least_height(&spots, most))];
                let size = [drawing.width, drawing.height];
                let stage = Stage::fit(area, size, drawing.bounds(), column, most, &spots);
                let labels = placed(&stage, &spots);
                left = spots.pop().unwrap();
                let mut order: Vec<usize> = (0..labels.len()).collect();
                order.sort_by(|a, b| labels[*a].y.total_cmp(&labels[*b].y));
                order.sort_by_key(|i| labels[*i].on_left);
                orders.push((order, most));
                let to_area = Affine::translate((stage.x.into(), stage.y.into()))
                    * Affine::scale(stage.scale.into());
                // In straight pieces, which can be compared.
                let line = |l: &Label| -> Vec<PathSeg> {
                    let path = BezPath::from_svg(&l.leader).unwrap();
                    let mut pieces = BezPath::new();
                    kurbo::flatten(path, 0.05, |piece| pieces.push(piece));
                    pieces.segments().collect()
                };
                let lines: Vec<_> = labels.iter().map(line).collect();
                for (i, line) in lines.iter().enumerate() {
                    let near = |p: Point| {
                        let all = line.iter().map(|s| s.nearest(p, 0.1).distance_sq);
                        all.fold(f64::MAX, f64::min).sqrt()
                    };
                    for (j, b) in labels.iter().enumerate().filter(|(j, _)| *j != i) {
                        let end = Point::new(b.anchor[0].into(), b.anchor[1].into());
                        let both = format!("{area:?}: {} and {}", names[i], names[j]);
                        let near = near(end);
                        assert!(near > 4., "{both}: {near}");
                        let cross = lines[j].iter().any(|b| {
                            let b = Straight::new(b.start(), b.end());
                            line.iter().any(|a| !a.intersect_line(b).is_empty())
                        });
                        assert!(!cross, "{both} cross");
                        let Some(taken) = spots[j].obstacle else {
                            continue;
                        };
                        // A curve may touch the corner of a small one, never the middle.
                        let middle = taken.inset((-taken.width() / 4., -taken.height() / 4.));
                        let taken = to_area.transform_rect_bbox(middle);
                        let through = line
                            .iter()
                            .any(|s| (0..=20).any(|t| taken.contains(s.eval(f64::from(t) / 20.))));
                        assert!(!through, "{both}: the first leads through the second");
                    }
                }
            }
            for (of, most) in &orders {
                let first = orders.iter().find(|(_, m)| m == most).unwrap();
                assert_eq!(*of, first.0, "{names:?}");
            }
        }
    }

    /// Touching labels read as one.
    #[test]
    fn labels_stand_apart_where_there_is_room() {
        for view in mice() {
            let drawing = view.drawing();
            for ([width, height, column], most) in AREAS {
                let spots = view.spots();
                let area = [width, height.max(least_height(&spots, most))];
                let size = [drawing.width, drawing.height];
                let stage = Stage::fit(area, size, drawing.bounds(), column, most, &spots);
                let labels = placed(&stage, &spots);
                for (i, a) in labels.iter().enumerate() {
                    for b in labels[..i]
                        .iter()
                        .filter(|b| (b.on_left, b.far) == (a.on_left, a.far))
                    {
                        assert!((a.y - b.y).abs() >= HEIGHT + 4., "{area:?}: {a:?} {b:?}");
                    }
                }
            }
        }
    }

    /// Rounding must not matter where the labels fill the whole height; the random test above found
    /// it once.
    #[test]
    fn labels_can_fill_the_whole_height() {
        for n in 1..=20 {
            for tenth in 0..5000 {
                let height = n as f32 * HEIGHT + tenth as f32 / 10.;
                let middles = spread(&vec![height; n], height, PITCH);
                assert!(middles[0] > 0. && middles[n - 1] < height);
            }
        }
    }

    #[test]
    fn a_long_name_is_cut_in_the_middle() {
        assert_eq!(cut("Wheel tilt left", NAMES), "Wheel tilt left");
        assert_eq!(cut("Button behind the wheel", NAMES), "Button…e wheel");
        assert_eq!(cut("Кнопка за колесом мыши", 60.), "Кн…ши");
    }

    /// The window has no size at all before it is shown.
    #[test]
    fn no_size_is_too_small() {
        for area in [[0., 0.], [900., 0.], [0., 600.], [1., 1.], [300., 17.]] {
            let spots = spots(&[[0.1, 0.5], [0.2, 0.5], [0.9, 0.25]]);
            let stage = Stage::fit(area, [600., 900.], BODY, COLUMN, SIDE, &spots);
            let labels = placed(&stage, &spots);
            let finite = |l: &Label| l.y.is_finite() && l.anchor.iter().all(|v| v.is_finite());
            assert!(labels.len() == 3 && labels.iter().all(finite), "{area:?}");
        }
    }

    #[test]
    fn a_label_with_room_is_level_with_its_button() {
        let area = [900., 600.];
        let spots = spots(&[[0.1, 0.5], [0.9, 0.25]]);
        let body = Rect::new(0., 0., 600., 900.);
        let stage = Stage::fit(area, [600., 900.], body, COLUMN, SIDE, &spots);
        let labels = placed(&stage, &spots);
        let level = |at: f32| (stage.y + at * stage.size()[1]).round();
        assert_eq!((labels[0].on_left, labels[0].y), (true, level(0.5)));
        assert_eq!((labels[1].on_left, labels[1].y), (false, level(0.25)));
    }
}
