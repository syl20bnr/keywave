//! The names on the cards of the Keywave look, letter by letter, so that the
//! one of the computer in use can move with the sound.
use std::sync::{
    Arc, Mutex, PoisonError,
    atomic::{AtomicU64, Ordering},
};

use cosmic_text::{
    Align, Attrs, Buffer, Color, Family, FontSystem, Metrics, Shaping, SwashCache, Weight, Wrap,
};
use iced::{
    Rectangle,
    advanced::{graphics::Viewport, mouse},
    widget::shader,
};
use iced_wgpu::{primitive, wgpu};

use super::fit;
use super::gpu;
use super::letters::{Letters, separate};
use super::switch::Effect;

const FONT: &[u8] = include_bytes!("../../fonts/IBMPlexSans-Bold.ttf");
const FAMILY: &str = "IBM Plex Sans";
/// Space between two letters as a share of the size of the text.
const SPACING: f32 = -0.01;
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

/// Draws text into letters.
pub struct Pen {
    fonts: FontSystem,
    cache: SwashCache,
}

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
    id: u64,
    /// Coverage, near glow, wide glow and outline, for each pixel.
    atlas: Vec<u8>,
    size: [usize; 2],
    cells: Vec<Cell>,
    /// The name is one cell. It has less room to grow than a letter.
    whole: bool,
    /// Size of the text in pixels.
    em: f32,
    /// The rows that the text covers, from its middle.
    top: f32,
    bottom: f32,
}

impl Pen {
    pub fn new() -> Self {
        let mut fonts = crate::fonts::load(crate::i18n::language());
        fonts.db_mut().load_font_data(FONT.to_vec());
        Self {
            fonts,
            cache: SwashCache::new(),
        }
    }

    /// Draw a name of the size `em` in pixels, on lines of `width` if it takes
    /// more than one. Only a name that moves needs its `glow`.
    pub fn write(&mut self, name: &str, em: f32, width: Option<f32>, glow: bool) -> Text {
        static COUNT: AtomicU64 = AtomicU64::new(0);
        let mut shown = name.trim().to_owned();
        let mut buffer = self.lay(&shown, em, width);
        // A name that is still too long ends with dots.
        while buffer.layout_runs().count() > fit::LINES as usize && shown.pop().is_some() {
            buffer = self.lay(&format!("{}…", shown.trim_end()), em, width);
        }
        let split = separate(name);
        let runs: Vec<_> = buffer.layout_runs().collect();
        let height = runs.len() as f32 * fit::LINE * em;
        let mut stamps: Vec<Stamp> = vec![];
        for run in &runs {
            let line = run.line_top + 0.5 * run.line_height - 0.5 * height;
            // Lines are centered on the middle of the name.
            let shift = -0.5 * run.line_w - run.glyphs.first().map_or(0., |g| g.x);
            let mut last = None;
            for glyph in run.glyphs {
                if !split && stamps.is_empty() {
                    stamps.push(Stamp::new([0., 0.]));
                } else if split && last != Some(glyph.start) {
                    let middle = shift + glyph.x + 0.5 * glyph.w;
                    stamps.push(Stamp::new([middle.round(), line.round()]));
                }
                last = Some(glyph.start);
                let stamp = stamps.last_mut().unwrap();
                let [x, y] = stamp.middle;
                let place = glyph.physical((shift - x, run.line_y - 0.5 * height - y), 1.);
                let white = Color::rgb(255, 255, 255);
                let draw = |x, y, color: Color| {
                    if color.a() > 0 {
                        stamp.dots.push((place.x + x, place.y + y, color.a()));
                    }
                };
                self.cache
                    .with_pixels(&mut self.fonts, place.cache_key, white, draw);
            }
        }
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

    fn lay(&mut self, text: &str, em: f32, width: Option<f32>) -> Buffer {
        let mut buffer = Buffer::new(&mut self.fonts, Metrics::new(em, fit::LINE * em));
        let mut lines = buffer.borrow_with(&mut self.fonts);
        // Lines keep their natural width: `write` centers them.
        lines.set_wrap(if width.is_some() {
            Wrap::WordOrGlyph
        } else {
            Wrap::None
        });
        lines.set_size(width, None);
        let attrs = Attrs::new()
            .family(Family::Name(FAMILY))
            .weight(Weight::BOLD)
            .letter_spacing(SPACING);
        lines.set_text(text, &attrs, Shaping::Advanced, Some(Align::Left));
        lines.shape_until_scroll(false);
        buffer
    }
}

/// The pixels of a letter around its middle.
struct Stamp {
    middle: [f32; 2],
    dots: Vec<(i32, i32, u8)>,
}

/// A letter with its edges, and its size and pixels.
type Painted = ([f32; 2], [i32; 4], Vec<[u8; 4]>);

impl Stamp {
    fn new(middle: [f32; 2]) -> Self {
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

/// The letters of a frame: one name after the other.
#[derive(Clone, Debug, Default)]
pub struct Names(Vec<(Arc<Text>, Vec<f32>)>);

/// Numbers for each letter, as in `name.wgsl`.
const LETTER: usize = 33;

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

impl<M> shader::Program<M> for Names {
    type State = ();
    type Primitive = Frame;

    fn draw(&self, (): &(), _: mouse::Cursor, _: Rectangle) -> Frame {
        Frame {
            names: self.0.clone(),
            groups: Mutex::default(),
        }
    }
}

#[derive(Debug)]
pub struct Frame {
    names: Vec<(Arc<Text>, Vec<f32>)>,
    /// The atlas and the count of letters of each name.
    groups: Mutex<Vec<(wgpu::BindGroup, u32)>>,
}

pub struct Pipeline {
    pipeline: wgpu::RenderPipeline,
    size: wgpu::Buffer,
    group: wgpu::BindGroup,
    letters: wgpu::Buffer,
    atlas: wgpu::BindGroupLayout,
    smooth: wgpu::Sampler,
    /// Those of the last frame.
    atlases: Vec<(u64, wgpu::BindGroup)>,
}

impl Pipeline {
    fn load(&self, device: &wgpu::Device, queue: &wgpu::Queue, text: &Text) -> wgpu::BindGroup {
        let [width, height] = text.size.map(|side| side as u32);
        let size = wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        };
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("keywave name"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        queue.write_texture(
            texture.as_image_copy(),
            &text.atlas,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width * 4),
                rows_per_image: None,
            },
            size,
        );
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.atlas,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.smooth),
                },
            ],
        })
    }
}

fn room(device: &wgpu::Device, size: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("keywave letters"),
        size,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

impl primitive::Pipeline for Pipeline {
    fn new(device: &wgpu::Device, _: &wgpu::Queue, format: wgpu::TextureFormat) -> Self {
        let (size, uniform, group) = gpu::uniform(device, 16);
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty,
            count: None,
        };
        let atlas = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[
                entry(
                    0,
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                ),
                entry(
                    1,
                    wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                ),
            ],
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("keywave name"),
            source: wgpu::ShaderSource::Wgsl(include_str!("name.wgsl").into()),
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[&uniform, &atlas],
            push_constant_ranges: &[],
        });
        let attributes = wgpu::vertex_attr_array![
            0 => Float32x2, 1 => Float32x4, 2 => Float32x2, 3 => Float32x4, 4 => Float32x4,
            5 => Float32, 6 => Float32x3, 7 => Float32x3, 8 => Float32x3, 9 => Float32x3,
            10 => Float32x3, 11 => Float32
        ];
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("keywave name"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("place"),
                compilation_options: Default::default(),
                buffers: &[wgpu::VertexBufferLayout {
                    array_stride: LETTER as u64 * 4,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &attributes,
                }],
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("ink"),
                compilation_options: Default::default(),
                targets: &[Some(gpu::target(format))],
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });
        Self {
            pipeline,
            size,
            group,
            letters: room(device, 1 << 14),
            atlas,
            smooth: device.create_sampler(&wgpu::SamplerDescriptor {
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            atlases: vec![],
        }
    }
}

impl primitive::Primitive for Frame {
    type Pipeline = Pipeline;

    fn prepare(
        &self,
        pipeline: &mut Pipeline,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        _: &Rectangle,
        viewport: &Viewport,
    ) {
        let size = viewport.physical_size();
        let size = [size.width as f32, size.height as f32, 0., 0.];
        queue.write_buffer(&pipeline.size, 0, &gpu::bytes(size));
        let letters = gpu::bytes(self.names.iter().flat_map(|(_, letters)| letters).copied());
        if letters.len() as u64 > pipeline.letters.size() {
            pipeline.letters = room(device, (letters.len() as u64).next_power_of_two());
        }
        queue.write_buffer(&pipeline.letters, 0, &letters);
        let old = std::mem::take(&mut pipeline.atlases);
        for (text, _) in &self.names {
            let known = old.iter().find(|(id, _)| *id == text.id);
            let group = known.map_or_else(
                || pipeline.load(device, queue, text),
                |(_, group)| group.clone(),
            );
            pipeline.atlases.push((text.id, group));
        }
        let counts = (self.names.iter()).map(|(_, letters)| (letters.len() / LETTER) as u32);
        let groups = pipeline.atlases.iter().map(|(_, group)| group.clone());
        *self.groups.lock().unwrap_or_else(PoisonError::into_inner) = groups.zip(counts).collect();
    }

    fn draw(&self, pipeline: &Pipeline, pass: &mut wgpu::RenderPass<'_>) -> bool {
        pass.set_pipeline(&pipeline.pipeline);
        pass.set_bind_group(0, &pipeline.group, &[]);
        pass.set_vertex_buffer(0, pipeline.letters.slice(..));
        let mut first = 0;
        let groups = self.groups.lock().unwrap_or_else(PoisonError::into_inner);
        for (atlas, count) in groups.iter() {
            pass.set_bind_group(1, atlas, &[]);
            pass.draw(0..4, first..first + count);
            first += count;
        }
        true
    }
}
