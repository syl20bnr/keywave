//! The light on the cards, a shader that Iced runs inside the view of Ueye.
use iced::{
    Rectangle,
    advanced::{graphics::Viewport, mouse},
    widget::shader,
};
use iced_wgpu::{primitive, wgpu};

use super::flight::{Flight, Grid, Point};
use super::gpu;
use super::strands::Strands;
use super::switch::{Highlight, Look, Switch};

/// As many as the shader has room for.
pub const MOST_CARDS: usize = 16;
/// Numbers in the scene of the shader.
const SCENE: usize = 32 + 7 * MOST_CARDS + 2 * super::strands::COUNT * super::strands::POINTS;

/// One frame of the light.
#[derive(Clone, Debug)]
pub struct Light {
    look: Look,
    scene: Vec<f32>,
}

impl Light {
    /// `size` is the picture in points. The light was at `before` one frame ago.
    pub fn new(
        size: [f32; 2],
        switch: &Switch,
        grid: &Grid,
        flight: &Flight,
        before: Point,
        strands: &Strands,
        time: f32,
    ) -> Self {
        // The shaders draw at the plain size, with more pixels per point.
        let plain = |v: f32| v / grid.zoom;
        let mut scene = Vec::with_capacity(SCENE);
        scene.extend(size.map(plain));
        // `prepare` knows the pixels per point.
        scene.extend([grid.zoom, flight.energy]);
        scene.extend(flight.head.map(plain));
        scene.extend(before.map(plain));
        scene.extend(flight.way);
        scene.extend(flight.sides);
        scene.extend(flight.ends(grid, switch.highlight).map(plain));
        scene.extend([
            strands.level,
            0.74 * plain(grid.height),
            1.05 * plain(grid.card),
            plain(flight.flown()),
            time,
            f32::from(u8::from(switch.light)),
            switch.highlight as u8 as f32,
            flight.cards.len().min(MOST_CARDS) as f32,
            0.,
            0.,
        ]);
        scene.extend(switch.accent.map(|c| f32::from(c) / 255.));
        scene.push(1.);
        scene.extend([plain(grid.card), plain(grid.height), 0., 0.]);
        for i in 0..MOST_CARDS {
            scene.extend(grid.middle(i).map(plain));
        }
        let busy = flight.busy();
        let cards = || {
            let cards = flight.cards.iter().copied().map(Some);
            cards.chain(std::iter::repeat(None)).take(MOST_CARDS)
        };
        for card in cards() {
            scene.extend(card.map_or([0.; 4], |card| {
                let pulse = match switch.highlight {
                    // The rings need the time itself.
                    Highlight::Beacon => card.age,
                    _ => card.beat(),
                };
                let scale = card.scale(switch.highlight, busy);
                [card.lit, card.burst, scale, pulse]
            }));
        }
        scene.extend(cards().map(|card| card.map_or(0., |card| card.dim)));
        scene.extend(strands.curves.iter().flatten().flatten());
        debug_assert_eq!(scene.len(), SCENE);
        Self {
            look: switch.look,
            scene,
        }
    }
}

impl<M> shader::Program<M> for Light {
    type State = ();
    type Primitive = Self;

    fn draw(&self, (): &(), _: mouse::Cursor, _: Rectangle) -> Self {
        self.clone()
    }
}

pub struct Pipeline {
    looks: [wgpu::RenderPipeline; 2],
    scene: wgpu::Buffer,
    group: wgpu::BindGroup,
}

impl primitive::Pipeline for Pipeline {
    fn new(device: &wgpu::Device, _: &wgpu::Queue, format: wgpu::TextureFormat) -> Self {
        let (scene, layout, group) = gpu::uniform(device, SCENE as u64 * 4);
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[&layout],
            push_constant_ranges: &[],
        });
        let looks = [
            concat!(include_str!("light.wgsl"), include_str!("keywave.wgsl")),
            concat!(include_str!("light.wgsl"), include_str!("glow.wgsl")),
        ]
        .map(|source| {
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("keywave light"),
                source: wgpu::ShaderSource::Wgsl(source.into()),
            });
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("keywave light"),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("cover"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("paint"),
                    compilation_options: Default::default(),
                    targets: &[Some(gpu::target(format))],
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                multiview: None,
                cache: None,
            })
        });
        Self {
            looks,
            scene,
            group,
        }
    }
}

impl primitive::Primitive for Light {
    type Pipeline = Pipeline;

    fn prepare(
        &self,
        pipeline: &mut Pipeline,
        _: &wgpu::Device,
        queue: &wgpu::Queue,
        _: &Rectangle,
        viewport: &Viewport,
    ) {
        let mut scene = self.scene.clone();
        scene[2] *= viewport.scale_factor();
        queue.write_buffer(&pipeline.scene, 0, &gpu::bytes(scene));
    }

    fn draw(&self, pipeline: &Pipeline, pass: &mut wgpu::RenderPass<'_>) -> bool {
        pass.set_pipeline(&pipeline.looks[self.look as usize]);
        pass.set_bind_group(0, &pipeline.group, &[]);
        pass.draw(0..3, 0..1);
        true
    }
}
