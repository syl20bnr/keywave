//! Draws the frames of a Ueye program with Iced's graphics card renderer, out
//! of sight, and reads them back for the overlays of each system.
use std::{num::NonZeroU64, sync::mpsc};

use iced::{
    Color, Font, Pixels, Size,
    advanced::graphics::{Shell, Viewport},
    futures::executor::block_on,
};
use iced_wgpu::{Engine, Renderer, wgpu};
use tiny_skia::Pixmap;
use ueye::{Program, ThemeConfig};
use ueye_iced::headless::HeadlessWindow;

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

pub struct Gpu {
    adapter: wgpu::Adapter,
    device: wgpu::Device,
    queue: wgpu::Queue,
    screen: Option<Screen>,
}

/// What the frames of one size are drawn on.
struct Screen {
    size: [u32; 2],
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    copy: wgpu::Buffer,
    /// Bytes of a row of `copy`, which the graphics card aligns.
    row: u32,
}

impl Gpu {
    /// Fails without a graphics card that Iced can use.
    pub fn new() -> Result<Self, String> {
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends: ueye_iced::wgpu_backends(),
            flags: wgpu::InstanceFlags::empty(),
            ..Default::default()
        });
        // A popup is little work, and must not wake up a second card.
        let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            ..Default::default()
        }))
        .map_err(|e| e.to_string())?;
        if adapter.get_info().device_type == wgpu::DeviceType::Cpu {
            return Err("There is no graphics card".into());
        }
        let limits = wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits());
        let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("keywave popup"),
            required_limits: limits,
            memory_hints: wgpu::MemoryHints::MemoryUsage,
            ..Default::default()
        }))
        .map_err(|e| e.to_string())?;
        Ok(Self {
            adapter,
            device,
            queue,
            screen: None,
        })
    }

    pub fn window<P: Program>(
        &self,
        program: P,
        size: [f32; 2],
        theme: ThemeConfig,
    ) -> HeadlessWindow<P, Renderer> {
        let engine = Engine::new(
            &self.adapter,
            self.device.clone(),
            self.queue.clone(),
            FORMAT,
            None,
            Shell::headless(),
        );
        let renderer = Renderer::new(engine, Font::DEFAULT, Pixels(16.));
        let mut window = HeadlessWindow::with_renderer(program, size.into(), theme, renderer);
        window.set_transparent(true);
        window.record_resolved(false);
        window
    }

    /// The last frame of `window` with `scale` pixels per point.
    pub fn picture<P: Program>(
        &mut self,
        window: &mut HeadlessWindow<P, Renderer>,
        scale: f32,
        spare: Option<Pixmap>,
    ) -> Result<Pixmap, String> {
        let points: [f32; 2] = window.size().into();
        let size = points.map(|side| ((side * scale).round() as u32).max(1));
        if self.screen.as_ref().is_none_or(|old| old.size != size) {
            self.screen = Some(self.screen(size));
        }
        let screen = self.screen.as_ref().unwrap();
        let viewport = Viewport::with_physical_size(Size::new(size[0], size[1]), scale);
        window
            .renderer_mut()
            .present(Some(Color::TRANSPARENT), FORMAT, &screen.view, &viewport);
        self.read(screen, spare)
    }

    fn screen(&self, [width, height]: [u32; 2]) -> Screen {
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("keywave popup"),
            size: extent([width, height]),
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let row = (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        Screen {
            size: [width, height],
            view: texture.create_view(&wgpu::TextureViewDescriptor::default()),
            texture,
            copy: self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("keywave popup"),
                size: u64::from(row) * u64::from(height),
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            row,
        }
    }

    fn read(&self, screen: &Screen, spare: Option<Pixmap>) -> Result<Pixmap, String> {
        let [width, height] = screen.size;
        let mut picture = spare
            .filter(|image| [image.width(), image.height()] == screen.size)
            .or_else(|| Pixmap::new(width, height))
            .ok_or("Invalid popup size")?;
        let mut encoder = self.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            screen.texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &screen.copy,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(screen.row),
                    rows_per_image: None,
                },
            },
            extent(screen.size),
        );
        self.queue.submit([encoder.finish()]);
        let (done, ready) = mpsc::channel();
        let slice = screen.copy.slice(..);
        slice.map_async(wgpu::MapMode::Read, move |result| {
            let _ = done.send(result);
        });
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| e.to_string())?;
        ready
            .recv()
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;
        // The renderer blends onto a clear picture, so its colors are already
        // multiplied by their opacity, as a Pixmap has them.
        let rows = picture.data_mut().chunks_exact_mut(width as usize * 4);
        for (to, from) in rows.zip(slice.get_mapped_range().chunks(screen.row as usize)) {
            to.copy_from_slice(&from[..to.len()]);
        }
        screen.copy.unmap();
        Ok(picture)
    }
}

fn extent([width, height]: [u32; 2]) -> wgpu::Extent3d {
    wgpu::Extent3d {
        width,
        height,
        depth_or_array_layers: 1,
    }
}

/// Bytes of numbers for the graphics card.
pub fn bytes(values: impl IntoIterator<Item = f32>) -> Vec<u8> {
    values.into_iter().flat_map(f32::to_ne_bytes).collect()
}

/// Colors that are multiplied by their opacity cover what is below them.
pub fn target(format: wgpu::TextureFormat) -> wgpu::ColorTargetState {
    wgpu::ColorTargetState {
        format,
        blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
        write_mask: wgpu::ColorWrites::ALL,
    }
}

/// A buffer of `size` bytes that every pixel can read, and its place in a
/// pipeline.
pub fn uniform(
    device: &wgpu::Device,
    size: u64,
) -> (wgpu::Buffer, wgpu::BindGroupLayout, wgpu::BindGroup) {
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("keywave popup"),
        size,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: None,
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: NonZeroU64::new(size),
            },
            count: None,
        }],
    });
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: buffer.as_entire_binding(),
        }],
    });
    (buffer, layout, group)
}
