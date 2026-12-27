//! The light on the cards, a shader that Iced runs inside the view of Ueye.
use std::sync::Arc;

use iced::{
    Rectangle,
    advanced::{graphics::Viewport, mouse},
    widget::shader,
};
use iced_wgpu::{primitive, wgpu};
use keywave_popup::light::{Light, SCENE, SHADERS};

use super::gpu;

#[derive(Clone, Debug)]
pub struct Lamp(pub Arc<Light>);

impl<M> shader::Program<M> for Lamp {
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
        let looks = SHADERS.map(|source| {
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

impl primitive::Primitive for Lamp {
    type Pipeline = Pipeline;

    fn prepare(
        &self,
        pipeline: &mut Pipeline,
        _: &wgpu::Device,
        queue: &wgpu::Queue,
        _: &Rectangle,
        viewport: &Viewport,
    ) {
        let scene = self.0.scene(viewport.scale_factor());
        queue.write_buffer(&pipeline.scene, 0, &gpu::bytes(scene));
    }

    fn draw(&self, pipeline: &Pipeline, pass: &mut wgpu::RenderPass<'_>) -> bool {
        pass.set_pipeline(&pipeline.looks[self.0.look as usize]);
        pass.set_bind_group(0, &pipeline.group, &[]);
        pass.draw(0..3, 0..1);
        true
    }
}
