//! Each overlay owns a layer-shell connection. Switch feedback covers every
//! output, while notifications appear on one.
//! The separate StatusNotifierItem service owns the persistent Waybar icon.
use crate::artwork::NoticeHit;
use std::{collections::HashMap, fs::File, os::fd::AsFd, os::unix::fs::FileExt, thread};

use rustix::fs::{MemfdFlags, memfd_create};
use tiny_skia::{FilterQuality, Pixmap, PixmapPaint, Transform};
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum,
    backend::WaylandError,
    delegate_noop,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{
        wl_buffer::{self, WlBuffer},
        wl_compositor::WlCompositor,
        wl_output::WlOutput,
        wl_pointer,
        wl_region::WlRegion,
        wl_registry, wl_seat, wl_shm,
        wl_shm_pool::WlShmPool,
        wl_surface::WlSurface,
    },
};
use wayland_protocols::{
    wp::alpha_modifier::v1::client::{
        wp_alpha_modifier_surface_v1::WpAlphaModifierSurfaceV1,
        wp_alpha_modifier_v1::WpAlphaModifierV1,
    },
    xdg::xdg_output::zv1::client::{
        zxdg_output_manager_v1::ZxdgOutputManagerV1,
        zxdg_output_v1::{self, ZxdgOutputV1},
    },
};
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::{Layer, ZwlrLayerShellV1},
    zwlr_layer_surface_v1::{Anchor, Event, KeyboardInteractivity, ZwlrLayerSurfaceV1},
};

use crate::{TICK, artwork::MARGIN};

pub fn run(mut step: impl FnMut() -> Result<bool, String>) -> Result<(), String> {
    while step()? {
        thread::sleep(TICK);
    }
    Ok(())
}

/// The least width and the least height of all outputs in points, and the pixels
/// per point of the buffers.
pub fn screens() -> ([f32; 2], f32) {
    let size = smallest().unwrap_or([1920, 1080]);
    (size.map(|side| side as f32), 2.)
}

pub fn room() -> Option<f32> {
    smallest().map(|[_, height]| height as f32)
}

/// The least width and the least height of all outputs in points.
fn smallest() -> Option<[i32; 2]> {
    measure().unwrap_or_else(|error| {
        eprintln!("Cannot measure the displays: {error}");
        None
    })
}

fn measure() -> Result<Option<[i32; 2]>, String> {
    let conn = Connection::connect_to_env().map_err(|e| e.to_string())?;
    let (globals, mut queue) = registry_queue_init::<Smallest>(&conn).map_err(|e| e.to_string())?;
    let qh = queue.handle();
    let sizes: ZxdgOutputManagerV1 = globals.bind(&qh, 1..=3, ()).map_err(|e| e.to_string())?;
    let list = globals.contents().clone_list();
    for output in list.iter().filter(|g| g.interface == "wl_output") {
        let output: WlOutput = globals.registry().bind(output.name, 1, &qh, ());
        sizes.get_xdg_output(&output, &qh, ());
    }
    let mut size = Smallest(None);
    queue.roundtrip(&mut size).map_err(|e| e.to_string())?;
    Ok(size.0)
}

struct Smallest(Option<[i32; 2]>);

impl Dispatch<ZxdgOutputV1, ()> for Smallest {
    fn event(
        smallest: &mut Self,
        _: &ZxdgOutputV1,
        event: zxdg_output_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zxdg_output_v1::Event::LogicalSize { width, height } = event
            && width > 0
            && height > 0
        {
            let [w, h] = smallest.0.unwrap_or([width, height]);
            smallest.0 = Some([width.min(w), height.min(h)]);
        }
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Smallest {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

delegate_noop!(Smallest: ignore WlOutput);
delegate_noop!(Smallest: ignore ZxdgOutputManagerV1);

/// Frames in shared memory. The compositor may hold one on screen and another
/// for its next refresh, which leaves one to draw on.
const FRAMES: usize = 3;

pub struct Overlay {
    queue: EventQueue<Panels>,
    memory: File,
    panels: Panels,
    scale: f32,
    opacity: u8,
}

enum Kind {
    Centered,
    Notification,
    ClickableNotice,
}

struct Panels {
    layers: Vec<Panel>,
    // Only clickable notices have an input region or binds input devices.
    pointers: Option<HashMap<u32, wl_pointer::WlPointer>>,
    width: f32,
    hit: Option<NoticeHit>,
}

struct Panel {
    surface: WlSurface,
    fade: Option<WpAlphaModifierSurfaceV1>,
    frames: [Frame; FRAMES],
    configured: bool,
    closed: bool,
}

struct Frame {
    buffer: WlBuffer,
    /// The compositor can read the buffer until it releases it.
    busy: bool,
}

impl Panel {
    fn show(&mut self, frame: usize) {
        let frame = &mut self.frames[frame];
        self.surface.attach(Some(&frame.buffer), 0, 0);
        self.surface.damage_buffer(0, 0, i32::MAX, i32::MAX);
        self.surface.commit();
        frame.busy = true;
    }
}

fn write(memory: &File, frame: usize, image: &Pixmap) -> Result<(), String> {
    // wl_shm::Argb8888 is premultiplied BGRA on little-endian machines.
    let mut data = image.data().to_vec();
    for p in data.as_chunks_mut::<4>().0 {
        p.swap(0, 2);
    }
    memory
        .write_all_at(&data, (frame * data.len()) as u64)
        .map_err(|e| e.to_string())
}

/// The buffers have two pixels per point, so their sides stay even.
fn resize(image: &Pixmap, scale: f32) -> Pixmap {
    if scale == 2. {
        return image.clone();
    }
    let side = |pixels: u32| ((pixels as f32 / scale) as u32).max(1) * 2;
    let mut resized = Pixmap::new(side(image.width()), side(image.height())).unwrap();
    let paint = PixmapPaint {
        quality: FilterQuality::Bilinear,
        ..Default::default()
    };
    let place = Transform::from_scale(2. / scale, 2. / scale);
    resized.draw_pixmap(0, 0, image.as_ref(), &paint, place, None);
    resized
}

impl Panels {
    fn remove_pointer(&mut self, name: u32) {
        if let Some(pointer) = self.pointers.as_mut().and_then(|p| p.remove(&name))
            && pointer.version() >= 3
        {
            pointer.release();
        }
    }
}

impl Overlay {
    /// Show an image in the middle of every output, with `scale` pixels per
    /// point.
    pub fn show(image: Pixmap, scale: f32) -> Result<Self, String> {
        let mut overlay = Self::place(resize(&image, scale), Kind::Centered)?;
        overlay.scale = scale;
        Ok(overlay)
    }

    pub fn notification(image: Pixmap, _icon: &tray_icon::TrayIcon) -> Result<Self, String> {
        Self::place(image, Kind::Notification)
    }

    pub fn clickable_notice(image: Pixmap, _icon: &tray_icon::TrayIcon) -> Result<Self, String> {
        Self::place(image, Kind::ClickableNotice)
    }

    pub fn notice_hit(&self) -> Option<NoticeHit> {
        self.panels.hit
    }

    fn place(image: Pixmap, kind: Kind) -> Result<Self, String> {
        let conn = Connection::connect_to_env().map_err(|e| e.to_string())?;
        let (globals, queue) = registry_queue_init::<Panels>(&conn).map_err(|e| e.to_string())?;
        let qh = queue.handle();
        let compositor: WlCompositor = globals.bind(&qh, 4..=4, ()).map_err(|e| e.to_string())?;
        let shell: ZwlrLayerShellV1 = globals
            .bind(&qh, 1..=4, ())
            .map_err(|_| "A Wayland compositor with layer-shell support is required")?;
        let fade: Option<WpAlphaModifierV1> = globals.bind(&qh, 1..=1, ()).ok();
        let shm: wl_shm::WlShm = globals.bind(&qh, 1..=1, ()).map_err(|e| e.to_string())?;

        let fd = memfd_create("keywave", MemfdFlags::CLOEXEC).map_err(|e| e.to_string())?;
        let memory = File::from(fd);
        let size = image.data().len();
        memory
            .set_len((FRAMES * size) as u64)
            .map_err(|e| e.to_string())?;
        write(&memory, 0, &image)?;
        let pool = shm.create_pool(memory.as_fd(), (FRAMES * size) as i32, &qh, ());
        let region = compositor.create_region(&qh, ());
        let mut panels = Panels {
            layers: Vec::new(),
            pointers: matches!(kind, Kind::ClickableNotice).then(HashMap::new),
            width: image.width() as f32 / 2.,
            hit: None,
        };
        if panels.pointers.is_some() {
            // The pixmap is 2×. Leave the shadow and transparent margin click-through.
            let inset = MARGIN as i32;
            region.add(
                inset,
                inset,
                (image.width() / 2) as i32 - 2 * inset,
                (image.height() / 2) as i32 - 2 * inset,
            );
            for global in globals.contents().clone_list() {
                if global.interface == "wl_seat" {
                    globals.registry().bind::<wl_seat::WlSeat, _, _>(
                        global.name,
                        global.version.min(3),
                        &qh,
                        global.name,
                    );
                }
            }
        }
        // StatusNotifierItem doesn't expose an icon rectangle. Let the compositor
        // pick one output for notifications and respect the bar's reserved space.
        let notification = !matches!(kind, Kind::Centered);
        let outputs = if notification {
            vec![None]
        } else {
            globals
                .contents()
                .clone_list()
                .iter()
                .filter(|g| g.interface == "wl_output")
                .map(|output| {
                    Some(
                        globals
                            .registry()
                            .bind::<WlOutput, _, _>(output.name, 1, &qh, ()),
                    )
                })
                .collect()
        };
        for monitor in outputs {
            let surface = compositor.create_surface(&qh, ());
            surface.set_input_region(Some(&region));
            surface.set_buffer_scale(2);
            let layer = shell.get_layer_surface(
                &surface,
                monitor.as_ref(),
                Layer::Overlay,
                "keywave".into(),
                &qh,
                panels.layers.len(),
            );
            layer.set_size(image.width() / 2, image.height() / 2);
            if notification {
                layer.set_anchor(Anchor::Top | Anchor::Right);
                layer.set_exclusive_zone(0);
            } else {
                // Center switch feedback on the full display, including Waybar.
                layer.set_exclusive_zone(-1);
            }
            layer.set_keyboard_interactivity(KeyboardInteractivity::None);
            let fade = fade.as_ref().map(|m| m.get_surface(&surface, &qh, ()));
            // Surfaces are opaque by default. Match the initial opacity.
            if let Some(fade) = &fade {
                fade.set_multiplier(0);
            }
            let index = panels.layers.len();
            let frames = std::array::from_fn(|frame| Frame {
                buffer: pool.create_buffer(
                    (frame * size) as i32,
                    image.width() as i32,
                    image.height() as i32,
                    image.width() as i32 * 4,
                    wl_shm::Format::Argb8888,
                    &qh,
                    (index, frame),
                ),
                busy: false,
            });
            // Wait for the compositor's initial configure before attaching.
            surface.commit();
            panels.layers.push(Panel {
                surface,
                fade,
                frames,
                configured: false,
                closed: false,
            });
        }
        queue.flush().map_err(|e| e.to_string())?;
        Ok(Self {
            queue,
            memory,
            panels,
            scale: 2.,
            opacity: 0,
        })
    }

    /// Replace the artwork with a frame of the same size, or skip the frame if
    /// the compositor still uses the previous ones.
    pub fn draw(&mut self, image: &Pixmap) -> Result<(), String> {
        let mut layers: Vec<&mut Panel> = (self.panels.layers.iter_mut())
            .filter(|panel| panel.configured && !panel.closed)
            .collect();
        let free = (0..FRAMES).find(|&frame| layers.iter().all(|panel| !panel.frames[frame].busy));
        if let Some(frame) = free
            && !layers.is_empty()
        {
            write(&self.memory, frame, &resize(image, self.scale))?;
            layers.iter_mut().for_each(|panel| panel.show(frame));
        }
        Ok(())
    }

    pub fn update(&mut self, alpha: u8) -> Result<(), String> {
        if let Some(read) = self.queue.prepare_read() {
            match read.read() {
                Ok(_) => (),
                Err(WaylandError::Io(e)) if e.kind() == std::io::ErrorKind::WouldBlock => (),
                Err(e) => return Err(e.to_string()),
            }
        }
        self.queue
            .dispatch_pending(&mut self.panels)
            .map_err(|e| e.to_string())?;
        if self.panels.pointers.is_some() && self.panels.layers.iter().all(|layer| layer.closed) {
            return Err("Wayland closed the notification".into());
        }
        if self.opacity != alpha {
            self.opacity = alpha;
            for panel in &self.panels.layers {
                if !panel.closed
                    && let Some(fade) = &panel.fade
                {
                    fade.set_multiplier(u32::from(alpha) * (u32::MAX / 255));
                    if panel.configured {
                        panel.surface.commit();
                    }
                }
            }
        }
        self.queue.flush().map_err(|e| e.to_string())
    }
}

impl Dispatch<ZwlrLayerSurfaceV1, usize> for Panels {
    fn event(
        panels: &mut Self,
        layer: &ZwlrLayerSurfaceV1,
        event: Event,
        index: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let panel = &mut panels.layers[*index];
        match event {
            Event::Configure { serial, .. } => {
                layer.ack_configure(serial);
                if panel.configured {
                    panel.surface.commit();
                } else {
                    panel.configured = true;
                    panel.show(0);
                }
            }
            Event::Closed => {
                panel.closed = true;
                layer.destroy();
            }
            _ => (),
        }
    }
}

impl Dispatch<WlBuffer, (usize, usize)> for Panels {
    fn event(
        panels: &mut Self,
        _: &WlBuffer,
        event: wl_buffer::Event,
        &(layer, frame): &(usize, usize),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_buffer::Event::Release = event {
            panels.layers[layer].frames[frame].busy = false;
        }
    }
}

impl Dispatch<wl_seat::WlSeat, u32> for Panels {
    fn event(
        panels: &mut Self,
        seat: &wl_seat::WlSeat,
        event: wl_seat::Event,
        name: &u32,
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_seat::Event::Capabilities {
            capabilities: WEnum::Value(caps),
        } = event
            && let Some(pointers) = &mut panels.pointers
        {
            if caps.contains(wl_seat::Capability::Pointer) {
                pointers
                    .entry(*name)
                    .or_insert_with(|| seat.get_pointer(qh, std::sync::Mutex::new(None)));
            } else {
                panels.remove_pointer(*name);
            }
        }
    }
}

type PointerHit = std::sync::Mutex<Option<NoticeHit>>;

impl Dispatch<wl_pointer::WlPointer, PointerHit> for Panels {
    fn event(
        panels: &mut Self,
        _: &wl_pointer::WlPointer,
        event: wl_pointer::Event,
        hover: &PointerHit,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use wl_pointer::Event;
        let mut hover = hover.lock().unwrap();
        match event {
            Event::Enter {
                surface_x,
                surface_y,
                ..
            }
            | Event::Motion {
                surface_x,
                surface_y,
                ..
            } => {
                *hover = Some(NoticeHit::at(
                    panels.width,
                    surface_x as f32,
                    surface_y as f32,
                ));
            }
            Event::Leave { .. } => *hover = None,
            Event::Button {
                button: 0x110, // Linux BTN_LEFT
                state: WEnum::Value(wl_pointer::ButtonState::Pressed),
                ..
            } => panels.hit = *hover,
            _ => {}
        }
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Panels {
    fn event(
        panels: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        // A sticky notice can outlive a seat. Re-enumerate displays at the next switch.
        match event {
            wl_registry::Event::Global {
                name,
                interface,
                version,
            } if panels.pointers.is_some() && interface == "wl_seat" => {
                registry.bind::<wl_seat::WlSeat, _, _>(name, version.min(3), qh, name);
            }
            wl_registry::Event::GlobalRemove { name } => panels.remove_pointer(name),
            _ => (),
        }
    }
}

delegate_noop!(Panels: ignore WlCompositor);
delegate_noop!(Panels: ignore WlOutput);
delegate_noop!(Panels: ignore WlSurface);
delegate_noop!(Panels: ignore WlRegion);
delegate_noop!(Panels: ignore wl_shm::WlShm);
delegate_noop!(Panels: ignore WlShmPool);
delegate_noop!(Panels: ignore ZwlrLayerShellV1);
delegate_noop!(Panels: ignore WpAlphaModifierV1);
delegate_noop!(Panels: ignore WpAlphaModifierSurfaceV1);
