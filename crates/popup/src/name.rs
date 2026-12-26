//! The names on the cards of the Keywave look, letter by letter, so that the
//! one of the computer in use can move with the sound.
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

use super::fit;
use super::letters::Letters;
use super::switch::Effect;

/// The WGSL shader of the letters. Each instance `place`s a strip of four
/// corners, and its `ink` is read from the atlas.
pub const SHADER: &str = include_str!("name.wgsl");
/// Space between two letters as a share of the size of the text.
pub const SPACING: f32 = -0.01;
/// Height of a slice of a glitch, as a share of the size of the text.
const SLICE: f32 = 0.25;
/// Height that a letter fills up in, as a share of the size of the text.
const TALL: f32 = 1.3;
/// Room around a letter for its glow, as a share of the size of the text.
const GLOW: f32 = 1.2;
/// Room for the copies of its split colors.
const SPLIT: f32 = 0.24;
/// Share of the size by which the loudest sound splits the colors.
const SPLIT_BY: f32 = 0.12;
/// Width of the outline, as a share of the size of the text.
const OUTLINE: f32 = 0.06;
/// Widths of the blurs of the near and of the wide glow, as shares of the size
/// of the text, and the strength of both.
const NEAR: [f32; 2] = [0.05, 0.15];
const WIDE: [f32; 2] = [0.275, 0.45];
const STRENGTH: f32 = 0.75;
/// Widest atlas in pixels. Every graphics card can hold it.
const ATLAS: usize = 2048;

/// A letter in its atlas.
#[derive(Debug)]
struct Cell {
    /// Its middle from the middle of the name, in pixels.
    middle: [f32; 2],
    /// Its edges around its middle: left, top, right and bottom.
    edges: [f32; 4],
    /// Its middle in the atlas.
    place: [f32; 2],
}

/// A name in pixels.
#[derive(Debug)]
pub struct Text {
    /// No other text has it.
    pub id: u64,
    /// Coverage, near glow, wide glow and outline, for each pixel.
    pub atlas: Vec<u8>,
    /// Width and height of the atlas.
    pub size: [usize; 2],
    cells: Vec<Cell>,
    /// The name is one cell. It has less room to grow than a letter.
    whole: bool,
    /// Size of the text in pixels.
    em: f32,
    /// The rows that the text covers, from its middle.
    top: f32,
    bottom: f32,
}

impl Text {
    /// Letters that a renderer of text drew, `em` pixels in size on `lines`.
    /// Without `split` they are one stamp. Only a name that moves needs its
    /// `glow`.
    pub fn new(mut stamps: Vec<Stamp>, em: f32, lines: usize, split: bool, glow: bool) -> Self {
        static COUNT: AtomicU64 = AtomicU64::new(0);
        let height = lines as f32 * fit::LINE * em;
        stamps.retain(|stamp| !stamp.dots.is_empty());
        let pad = [SPLIT * em + 2., OUTLINE * em + 2.];
        let pad = if glow { [GLOW * em; 2] } else { pad };
        let cells: Vec<_> = stamps.iter().map(|s| s.paint(pad, em, glow)).collect();
        let (atlas, size, cells) = pack(cells);
        // The glow has no letters, so the text covers less than its cells.
        let middles = || cells.iter().map(|cell: &Cell| cell.middle[1]);
        let reach = 0.5 * TALL * em;
        let (top, bottom) = if split {
            (
                middles().fold(f32::MAX, f32::min) - reach,
                middles().fold(f32::MIN, f32::max) + reach,
            )
        } else {
            (-0.5 * height, 0.5 * height)
        };
        Text {
            id: COUNT.fetch_add(1, Ordering::Relaxed),
            atlas,
            size,
            cells,
            whole: !split,
            em,
            top,
            bottom,
        }
    }
}

/// The pixels of a letter around its middle.
pub struct Stamp {
    /// From the middle of the name, on a whole pixel.
    pub middle: [f32; 2],
    /// Where each pixel is, and how much of it the letter covers.
    pub dots: Vec<(i32, i32, u8)>,
}

/// A letter with its edges, and its size and pixels.
type Painted = ([f32; 2], [i32; 4], Vec<[u8; 4]>);

impl Stamp {
    pub fn new(middle: [f32; 2]) -> Self {
        Self {
            middle,
            dots: vec![],
        }
    }

    fn paint(&self, pad: [f32; 2], em: f32, glow: bool) -> Painted {
        let pad = pad.map(|side| side.ceil() as i32);
        let mut edges = [i32::MAX, i32::MAX, i32::MIN, i32::MIN];
        for &(x, y, _) in &self.dots {
            edges[0] = edges[0].min(x - pad[0]);
            edges[1] = edges[1].min(y - pad[1]);
            edges[2] = edges[2].max(x + 1 + pad[0]);
            edges[3] = edges[3].max(y + 1 + pad[1]);
        }
        let width = (edges[2] - edges[0]) as usize;
        let height = (edges[3] - edges[1]) as usize;
        let mut cover = vec![0.; width * height];
        for &(x, y, a) in &self.dots {
            let i = (y - edges[1]) as usize * width + (x - edges[0]) as usize;
            // Joined strokes overlap.
            cover[i] = f32::max(cover[i], f32::from(a) / 255.);
        }
        // The outline is round, and has a soft edge of one pixel.
        let reach = OUTLINE * em;
        let far = reach.ceil() as i32;
        let around: Vec<_> = (-far..=far)
            .flat_map(|y| (-far..=far).map(move |x| (x, y)))
            .map(|(x, y)| (x, y, (reach + 0.5 - (x as f32).hypot(y as f32)).min(1.)))
            .filter(|(_, _, share)| *share > 0.)
            .collect();
        let mut outline = vec![0.; cover.len()];
        for &(x, y, a) in &self.dots {
            for (right, down, share) in &around {
                let (x, y) = (x + right - edges[0], y + down - edges[1]);
                let i = y as usize * width + x as usize;
                outline[i] = f32::max(outline[i], share * f32::from(a) / 255.);
            }
        }
        let glow = |blurs: [f32; 2]| {
            let mut clear = vec![1.; if glow { cover.len() } else { 0 }];
            for share in blurs.into_iter().filter(|_| glow) {
                let blurred = blur(&cover, width, share * em);
                for (clear, light) in clear.iter_mut().zip(blurred) {
                    *clear *= 1. - STRENGTH * light;
                }
            }
            clear
        };
        let (near, wide) = (glow(NEAR), glow(WIDE));
        let byte = |v: f32| (v * 255.).round() as u8;
        let light = |clear: &[f32], i: usize| clear.get(i).map_or(0, |c| byte(1. - c));
        let pixels = (0..cover.len())
            .map(|i| {
                [
                    byte(cover[i]),
                    light(&near, i),
                    light(&wide, i),
                    byte(outline[i]),
                ]
            })
            .collect();
        (self.middle, edges, pixels)
    }
}

/// Put the letters into one picture, in rows.
fn pack(cells: Vec<Painted>) -> (Vec<u8>, [usize; 2], Vec<Cell>) {
    let side = |edges: &[i32; 4]| {
        let [left, top, right, bottom] = *edges;
        [(right - left) as usize, (bottom - top) as usize]
    };
    let widest = cells.iter().map(|(_, edges, _)| side(edges)[0]).max();
    let width = widest.unwrap_or(1).max(ATLAS);
    let mut at = [0, 0];
    let mut next = 0;
    let places: Vec<[usize; 2]> = (cells.iter())
        .map(|(_, edges, _)| {
            let [w, h] = side(edges);
            if at[0] + w > width {
                at = [0, next];
            }
            let place = at;
            at[0] += w;
            next = next.max(at[1] + h);
            place
        })
        .collect();
    let height = next.max(1);
    let mut atlas = vec![0; width * height * 4];
    let cells = cells
        .into_iter()
        .zip(places)
        .map(|((middle, edges, pixels), [x, y])| {
            for (n, row) in pixels.chunks_exact(side(&edges)[0]).enumerate() {
                let start = ((y + n) * width + x) * 4;
                atlas[start..start + row.len() * 4].copy_from_slice(row.as_flattened());
            }
            let edges = edges.map(|edge| edge as f32);
            Cell {
                middle,
                edges,
                place: [x as f32 - edges[0], y as f32 - edges[1]],
            }
        })
        .collect();
    (atlas, [width, height], cells)
}

/// Three averages in a row look like the blur of a browser.
fn blur(image: &[f32], width: usize, sigma: f32) -> Vec<f32> {
    let radius = ((4. * sigma * sigma + 1.).sqrt() / 2. - 0.5).max(0.5);
    let mut image = image.to_vec();
    let height = image.len() / width;
    let mut line = vec![0.; width.max(height)];
    for _ in 0..3 {
        for y in 0..height {
            average(&mut image, y * width, 1, &mut line[..width], radius);
        }
        for x in 0..width {
            average(&mut image, x, width, &mut line[..height], radius);
        }
    }
    image
}

/// Average the values along a line with those within a `radius`, which can lie
/// between two pixels.
fn average(image: &mut [f32], start: usize, step: usize, line: &mut [f32], radius: f32) {
    for (i, v) in line.iter_mut().enumerate() {
        *v = image[start + i * step];
    }
    let whole = radius as usize;
    let rest = radius - whole as f32;
    let get = |i: Option<usize>| i.and_then(|i| line.get(i)).copied().unwrap_or(0.);
    let mut sum: f32 = line.iter().take(whole).sum();
    for i in 0..line.len() {
        sum += get(Some(i + whole));
        let ends = get(i.checked_sub(whole + 1)) + get(Some(i + whole + 1));
        image[start + i * step] = ((sum + rest * ends) / (2. * radius + 1.)).max(0.);
        sum -= get(i.checked_sub(whole));
    }
}

/// The colors of a name.
#[derive(Clone, Copy, Debug)]
pub struct Colors {
    pub ink: [u8; 3],
    /// Letters glow in the bright color of the traces, then in the accent.
    pub near: [u8; 3],
    pub wide: [u8; 3],
    /// The opposite of the accent, for one side of split colors.
    pub split: [u8; 3],
    /// The outline, which keeps the letters apart from what is behind them.
    pub edge: [u8; 3],
}

/// The letters of a frame: one name after the other, with [`LETTER`] numbers for
/// each instance of the shader.
#[derive(Clone, Debug, Default)]
pub struct Names(pub Vec<(Arc<Text>, Vec<f32>)>);

/// Numbers for each letter, as in `name.wgsl`.
pub const LETTER: usize = 33;

/// What to draw of a letter, from the bottom to the top.
#[derive(Clone, Copy)]
enum Layer {
    Glow,
    Outline,
    Ink,
}

/// Where a name is and how it looks.
pub struct Place {
    /// Its middle in points.
    pub middle: [f32; 2],
    /// Pixels per point.
    pub scale: f32,
    pub colors: Colors,
}

impl Place {
    /// A letter, or the part of it between two rows from the middle of the name.
    fn put(
        &self,
        letters: &mut Vec<f32>,
        (layer, cell): (Layer, &Cell),
        rows: [f32; 2],
        pose: [f32; 4],
        light: [f32; 4],
        fill: f32,
    ) {
        let [left, top, right, bottom] = cell.edges;
        let (top, bottom) = (
            top.max(rows[0] - cell.middle[1]),
            bottom.min(rows[1] - cell.middle[1]),
        );
        if top >= bottom {
            return;
        }
        // Letters at rest stay on whole pixels, so they are sharp.
        let [x, y] = [0, 1].map(|i| (self.middle[i] * self.scale).round() + cell.middle[i]);
        letters.extend([x, y, left, top, right, bottom]);
        letters.extend(cell.place);
        letters.extend(pose);
        letters.extend(light);
        letters.push(fill);
        let Colors {
            ink,
            near,
            wide,
            split,
            edge,
        } = self.colors;
        for [r, g, b] in [ink, near, wide, split, edge] {
            letters.extend([r, g, b].map(|c| f32::from(c) / 255.));
        }
        letters.push(layer as u8 as f32);
    }
}

impl Names {
    /// Add a name at rest.
    pub fn still(&mut self, text: &Arc<Text>, place: &Place, bright: f32) {
        let mut letters = vec![];
        let layers = [Layer::Outline, Layer::Ink];
        let cells = |layer| text.cells.iter().map(move |cell| (layer, cell));
        for (layer, cell) in layers.into_iter().flat_map(cells) {
            place.put(
                &mut letters,
                (layer, cell),
                [f32::MIN, f32::MAX],
                [0., 0., 0., 1.],
                [bright, 0., 0., 0.],
                0.,
            );
        }
        self.0.push((text.clone(), letters));
    }
}

/// A name that moves with the sound.
pub struct Moving {
    pub card: usize,
    text: Arc<Text>,
    letters: Letters,
    /// Edges of the name from its middle in pixels.
    ends: [f32; 2],
}

impl Moving {
    pub fn new(text: Arc<Text>, card: usize, effect: Effect) -> Self {
        let left = |cell: &Cell| cell.middle[0] + cell.edges[0] + GLOW * text.em;
        let right = |cell: &Cell| cell.middle[0] + cell.edges[2] - GLOW * text.em;
        let ends = [
            text.cells.iter().map(left).fold(f32::MAX, f32::min),
            text.cells.iter().map(right).fold(f32::MIN, f32::max),
        ];
        Self {
            card,
            letters: Letters::new(effect, text.cells.len()),
            text,
            ends,
        }
    }

    /// Move with the sound. `loudness` takes a place from the middle of the name
    /// in pixels, and one from 0 to 1 across the name.
    pub fn follow(&mut self, level: f32, loudness: impl Fn(f32, f32) -> f32, elapsed: f32) {
        let [left, right] = self.ends;
        let cells = &self.text.cells;
        let heard = |i: usize| {
            let x = cells[i].middle[0];
            loudness(x, (x - left) / (right - left).max(1.))
        };
        self.letters.follow(level, heard, elapsed);
    }

    /// Add the letters to a frame. `trace` takes a place from 0 to 1 along the
    /// waveform.
    pub fn draw(&self, names: &mut Names, place: &Place, lit: f32, trace: impl Fn(f32) -> f32) {
        let (text, em) = (&self.text, self.text.em);
        let split = SPLIT_BY * em * self.letters.split();
        let fills = self.letters.effect == Effect::Fill;
        let count = match self.letters.effect {
            Effect::Glitch => ((text.bottom - text.top) / (SLICE * em)).ceil().max(1.) as usize,
            _ => 1,
        };
        let tall = (text.bottom - text.top) / count as f32;
        let mut letters = vec![];
        let layers = [Layer::Glow, Layer::Outline, Layer::Ink];
        let slices = layers
            .into_iter()
            .flat_map(|layer| (0..count).map(move |n| (layer, n)));
        for (layer, n) in slices {
            let at = |n: usize| (text.top + n as f32 * tall).round();
            // The outer slices keep the glow above and below the name.
            let rows = [
                if n == 0 { f32::MIN } else { at(n) },
                if n + 1 == count { f32::MAX } else { at(n + 1) },
            ];
            let slip = match self.letters.effect {
                Effect::Glitch => Letters::slip(trace((n as f32 + 0.5) / count as f32)) * em,
                _ => 0.,
            };
            for (i, cell) in text.cells.iter().enumerate() {
                let pose = self
                    .letters
                    .pose(i, (cell.middle[0] - self.ends[0]) / em, lit);
                let grow = if text.whole { 0.3 } else { 1. };
                let scale = 1. + (pose.scale - 1.) * grow;
                let (empty, full) = if fills { (0.5, pose.bright) } else { (1., 0.) };
                // Little of a letter is below the line it stands on.
                let clear = 0.8 * (1. - pose.fill);
                let height = if text.whole {
                    text.bottom - text.top
                } else {
                    TALL * em
                };
                place.put(
                    &mut letters,
                    (layer, cell),
                    rows,
                    [slip, -pose.lift * em, pose.slope, scale],
                    [empty * pose.bright, full, pose.halo, split],
                    (clear - 0.5) * height,
                );
            }
        }
        names.0.push((text.clone(), letters));
    }

    /// How far the logo hops with the name, in pixels.
    pub fn hop(&self) -> f32 {
        match self.letters.effect {
            Effect::Hop => 0.2 * self.text.em * self.letters.level * self.letters.level,
            _ => 0.,
        }
    }
}
