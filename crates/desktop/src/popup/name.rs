//! Draws the names on the cards: the letters with Cosmic Text, and their frames
//! with a shader that Iced runs inside the view of Ueye.
use std::sync::{Arc, Mutex, PoisonError};

use cosmic_text::{
    Align, Attrs, Buffer, Color, Family, FontSystem, Metrics, Shaping, SwashCache, Weight, Wrap,
};
use iced::{
    Rectangle,
    advanced::{graphics::Viewport, mouse},
    widget::shader,
};
use iced_wgpu::{primitive, wgpu};
use keywave_popup::fit;
use keywave_popup::letters::separate;
use keywave_popup::name::{LETTER, Names, SHADER, SPACING, Stamp, Text};

use super::gpu;

const FONT: &[u8] = include_bytes!("../../fonts/IBMPlexSans-Bold.ttf");
const FAMILY: &str = "IBM Plex Sans";

/// Draws text into letters.
pub struct Pen {
    fonts: FontSystem,
    cache: SwashCache,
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

impl keywave_popup::show::Pen for Pen {
    fn write(&mut self, name: &str, em: f32, width: Option<f32>, glow: bool) -> Text {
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
        Text::new(stamps, em, runs.len(), split, glow)
    }
}

#[derive(Clone, Debug, Default)]
pub struct Letters(pub Arc<Names>);

impl<M> shader::Program<M> for Letters {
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
    names: Arc<Names>,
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
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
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
        let names = &self.names.0;
        let letters = gpu::bytes(names.iter().flat_map(|(_, letters)| letters).copied());
        if letters.len() as u64 > pipeline.letters.size() {
            pipeline.letters = room(device, (letters.len() as u64).next_power_of_two());
        }
        queue.write_buffer(&pipeline.letters, 0, &letters);
        let old = std::mem::take(&mut pipeline.atlases);
        for (text, _) in names {
            let known = old.iter().find(|(id, _)| *id == text.id);
            let group = known.map_or_else(
                || pipeline.load(device, queue, text),
                |(_, group)| group.clone(),
            );
            pipeline.atlases.push((text.id, group));
        }
        let counts = names
            .iter()
            .map(|(_, letters)| (letters.len() / LETTER) as u32);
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
