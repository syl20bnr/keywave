//! Runs the popup: listens to Keywave, keeps its clock and paints each frame.
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use ueye::host::ProgramHandle;
use wasm_bindgen::closure::Closure;
use wasm_bindgen::{JsCast as _, JsValue};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{CssStyleDeclaration, Document, HtmlElement, Window};

use crate::canvas::{Canvas, Frame, MOST_CARDS};
use crate::desk::Desk;
use crate::fit;
use crate::flight::{Flight, Row};
use crate::letters::UNLIT;
use crate::name::Name;
use crate::protocol::{Computer, FromPage, Highlight, Look, Playing, Switch, ToPage};
use crate::strands::{COUNT, Clip, POINTS, STEP, Strands};

/// Strength of the logo behind a name.
const WATERMARK: f32 = 0.15;
/// Seconds to appear and to disappear.
const RISE: f32 = 0.12;
const FALL: f32 = 0.4;
/// Milliseconds from drawing a frame to seeing it: one to be shown, half of
/// one while the display draws it, at the usual rates.
const AHEAD_FRAMES: f64 = 1.5;
/// Dark letters on a bright card.
const INK: &str = "#191d25";
/// Two starts further apart than this are two plays of a clip.
const REPLAY_MS: f64 = 60.;
/// Compare the clocks this many times for each switch.
const CLOCKS: u32 = 6;
/// Clocks that disagree by more than this, beyond the round trip, have moved.
const SLEPT_MS: f64 = 20.;

/// How the clock of the page maps to the clock of Keywave.
#[derive(Default)]
struct Clocks {
    /// Keywave's time minus the page's, and the round trip that measured it.
    best: Option<(f64, f64)>,
    asked: u32,
}

struct Page {
    window: Window,
    stage: HtmlElement,
    canvas: Option<Canvas>,
    program: ProgramHandle<Desk>,
    clips: HashMap<usize, Rc<Clip>>,
    clocks: Clocks,
    playing: Option<Playing>,
    /// Plays once its own start comes, so the clip before it can end.
    next: Option<Playing>,
    strands: Strands,
    flight: Flight,
    switch: Option<Switch>,
    /// The names that move: the one in use, and the ones just left.
    names: Vec<Name>,
    /// When the latest switch came.
    since: f64,
    shown: f32,
    last: f64,
    /// Smoothed time between two frames in milliseconds.
    pace: f64,
    running: bool,
}

type Shared = Rc<RefCell<Page>>;
/// The callback that paints a frame and asks for the next one.
type Paint = RefCell<Option<Closure<dyn FnMut(f64)>>>;

pub fn start(program: ProgramHandle<Desk>) {
    let window = web_sys::window().expect("a page has a window");
    let document = window.document().expect("a window has a document");
    let find = |id| document.get_element_by_id(id);
    let (Some(stage), Some(light)) = (find("stage"), find("light")) else {
        return;
    };
    let canvas = light
        .dyn_into()
        .map_err(JsValue::from)
        .and_then(Canvas::new);
    if let Err(error) = &canvas {
        web_sys::console::error_1(error);
    }
    let page = Rc::new(RefCell::new(Page {
        stage: stage.unchecked_into(),
        canvas: canvas.ok(),
        program,
        clips: HashMap::new(),
        clocks: Clocks::default(),
        playing: None,
        next: None,
        strands: Strands::default(),
        flight: Flight::default(),
        switch: None,
        names: vec![],
        since: 0.,
        shown: 0.,
        last: 0.,
        pace: 1000. / 60.,
        running: false,
        window: window.clone(),
    }));
    let hear = Closure::<dyn FnMut(String)>::new({
        let page = page.clone();
        move |text: String| match serde_json::from_str(&text) {
            Ok(message) => receive(&page, message),
            Err(error) => web_sys::console::error_1(&error.to_string().into()),
        }
    });
    let _ = js_sys::Reflect::set(&window, &"keywave".into(), hear.as_ref());
    hear.forget();
    // Without WebGL2, Keywave keeps its own popup.
    if page.borrow().canvas.is_some() {
        send(&window, FromPage::Ready);
    }
}

fn send(window: &Window, message: FromPage) {
    let get = |of: &JsValue, name: &str| js_sys::Reflect::get(of, &name.into());
    let Ok(ipc) = get(window, "ipc") else { return };
    if let Ok(post) = get(&ipc, "postMessage")
        && let Some(post) = post.dyn_ref::<js_sys::Function>()
        && let Ok(text) = serde_json::to_string(&message)
    {
        let _ = post.call1(&ipc, &text.into());
    }
}

fn now(window: &Window) -> f64 {
    window.performance().map_or(0., |clock| clock.now())
}

fn receive(page: &Shared, message: ToPage) {
    match message {
        ToPage::Load(clips) => {
            let page = page.clone();
            spawn_local(async move {
                page.borrow_mut().rehearse();
                for clip in clips {
                    load(page.clone(), clip).await;
                }
                send(&page.borrow().window, FromPage::Loaded);
            });
        }
        ToPage::Clock { page: asked, host } => {
            let mut page = page.borrow_mut();
            let now = now(&page.window);
            let trip = now - asked;
            let offset = host - (asked + now) / 2.;
            // The quickest answer is the most exact one, unless a clock stood
            // still while the computer slept.
            let better = |(old, best): (f64, f64)| {
                trip < best || (offset - old).abs() > trip + best + SLEPT_MS
            };
            if page.clocks.best.is_none_or(better) {
                page.clocks.best = Some((offset, trip));
            }
            if page.clocks.asked < CLOCKS {
                page.clocks.asked += 1;
                send(&page.window, FromPage::Clock(now));
            }
        }
        ToPage::Playing(playing) => {
            spawn_local(load(page.clone(), playing.clip));
            page.borrow_mut().hear(playing);
        }
        ToPage::Switch(switch) => {
            page.borrow_mut().show(switch);
            run(page);
        }
    }
}

/// Fetch a clip and split it, once.
async fn load(page: Shared, clip: usize) {
    if page.borrow().clips.contains_key(&clip) {
        return;
    }
    let window = page.borrow().window.clone();
    let wav = async {
        let response = JsFuture::from(window.fetch_with_str(&format!("clip/{clip}"))).await?;
        let bytes = response.dyn_into::<web_sys::Response>()?.array_buffer()?;
        Ok::<_, JsValue>(js_sys::Uint8Array::new(&JsFuture::from(bytes).await?).to_vec())
    };
    match wav.await {
        Ok(wav) => {
            let split = Rc::new(Clip::from_wav(&wav));
            page.borrow_mut().clips.insert(clip, split);
        }
        Err(error) => web_sys::console::error_1(&error),
    }
}

/// Paint frames until the popup is out of sight.
fn run(page: &Shared) {
    if std::mem::replace(&mut page.borrow_mut().running, true) {
        return;
    }
    let window = page.borrow().window.clone();
    let next: Rc<Paint> = Rc::default();
    let ask = |window: &Window, next: &Paint| {
        if let Some(frame) = next.borrow().as_ref() {
            let _ = window.request_animation_frame(frame.as_ref().unchecked_ref());
        }
    };
    let frame = Closure::new({
        let (page, window, next) = (page.clone(), window.clone(), next.clone());
        move |at: f64| {
            if page.borrow_mut().frame(at) {
                ask(&window, &next);
            } else {
                // Free the closure after this call.
                let next = next.clone();
                spawn_local(async move {
                    next.borrow_mut().take();
                });
            }
        }
    });
    *next.borrow_mut() = Some(frame);
    ask(&window, &next);
}

impl Page {
    /// Draw once out of sight. The first frame prepares the graphics card and
    /// the text, which takes several frames.
    fn rehearse(&mut self) {
        if self.running {
            return;
        }
        let size = self.size();
        let names = ["windows", "macos", "linux"];
        self.program.dispatch().send(Desk {
            computers: names
                .map(|os| Computer {
                    name: os.into(),
                    os: Some(os.into()),
                })
                .into(),
            page: size[0],
            size: 100,
            ..Desk::default()
        });
        let scale = self.window.device_pixel_ratio() as f32;
        if let Some(canvas) = &mut self.canvas {
            for look in [Look::Keywave, Look::Glow] {
                let frame = Frame {
                    flight: &Flight::default(),
                    before: 0.,
                    row: Row::new(names.len(), size[0], look, 100),
                    accent: [0; 3],
                    light: false,
                    look,
                    highlight: Highlight::default(),
                    time: 0.,
                };
                canvas.paint(size, scale, &self.strands, &frame);
                canvas.finish();
            }
            canvas.clear();
        }
    }

    fn hear(&mut self, heard: Playing) {
        for slot in [&mut self.playing, &mut self.next] {
            if let Some(known) = slot
                && known.clip == heard.clip
                && (known.start - heard.start).abs() < REPLAY_MS
            {
                // Follow the audio clock without copying its jitter.
                known.start += (heard.start - known.start) * 0.12;
                return;
            }
        }
        self.next = Some(heard);
    }

    fn show(&mut self, switch: Switch) {
        let time = now(&self.window);
        let resting = !self.running;
        self.stage.set_class_name(match switch.look {
            Look::Keywave => "keywave",
            Look::Glow => "",
        });
        let mut switch = switch;
        switch.computers.truncate(MOST_CARDS);
        let row = Row::new(
            switch.computers.len(),
            self.size()[0],
            switch.look,
            switch.size,
        );
        self.flight.launch(&switch, &row, resting);
        // The names stay only while nothing around them changes.
        let same = self.switch.as_ref().is_some_and(|old| {
            old.computers == switch.computers
                && old.look == switch.look
                && old.light == switch.light
                && old.size == switch.size
        });
        if resting || !same {
            self.names.clear();
        }
        // Coming back to a name starts it anew.
        self.names.retain(|name| name.card != switch.to);
        if resting {
            self.strands = Strands::default();
            self.playing = None;
            self.next = None;
        }
        self.program.dispatch().send(Desk {
            computers: switch.computers.clone(),
            to: switch.to,
            accent: switch.accent,
            light: switch.light,
            look: switch.look,
            size: switch.size,
            page: self.size()[0],
        });
        // The sound splits a name into the accent and its opposite.
        let accent = switch.accent.map(f32::from);
        let least = accent.iter().copied().fold(254., f32::min);
        let split = accent.map(|c| 255. * (255. - c) / (255. - least));
        // Letters glow in the bright color of the traces.
        let glow = accent.map(|c| {
            if switch.light {
                c
            } else {
                c + (255. - c) * 0.35
            }
        });
        let colors = [
            ("--accent", accent),
            ("--split-color", split),
            ("--glow", glow),
        ];
        for (name, [r, g, b]) in colors {
            let color = format!("rgb({r:.0} {g:.0} {b:.0} / .75)");
            let _ = self.stage.style().set_property(name, &color);
        }
        self.since = time;
        self.switch = Some(switch);
        // The clocks may have drifted apart since the last popup.
        self.clocks.asked = 0;
        if let Some((_, trip)) = &mut self.clocks.best {
            *trip += 1.;
        }
        send(&self.window, FromPage::Clock(time));
    }

    fn size(&self) -> [f32; 2] {
        let read = |side: Result<JsValue, JsValue>| side.ok().and_then(|v| v.as_f64());
        [self.window.inner_width(), self.window.inner_height()]
            .map(|side| read(side).unwrap_or(1.) as f32)
    }

    /// The clip and the second of it that is heard when this frame is seen.
    fn playhead(&mut self, at: f64) -> Option<(Rc<Clip>, f32)> {
        let (offset, _) = self.clocks.best?;
        let heard = at + AHEAD_FRAMES * self.pace + offset;
        if let Some(next) = self.next
            && heard >= next.start
            && self.clips.contains_key(&next.clip)
        {
            self.playing = self.next.take();
        }
        let playing = self.playing?;
        let clip = self.clips.get(&playing.clip)?;
        let seconds = ((heard - playing.start) / 1000.) as f32;
        (seconds >= 0. && seconds < clip.seconds() + 0.5).then(|| (clip.clone(), seconds))
    }

    /// Move the name of the computer in use with the sound, and let the one
    /// before it come to rest.
    fn sing(&mut self, switch: &Switch, elapsed: f32) {
        let to = switch.to;
        let landed = switch.look == Look::Keywave && self.flight.landed;
        if landed && !self.names.iter().any(|name| name.card == to) {
            let key = format!("[data-ueye-key='name-{to}']");
            let text = (self.window.document()).and_then(|d| d.query_selector(&key).ok()?);
            if let (Some(text), Some(computer)) = (text, switch.computers.get(to)) {
                let text = text.unchecked_into();
                let name = &computer.name;
                let dark = switch.highlight == Highlight::Spotlight;
                let ink = dark.then(|| {
                    if bright(switch.accent) {
                        "#191d25"
                    } else {
                        "#fff"
                    }
                });
                match Name::new(
                    &self.window,
                    &self.stage,
                    &text,
                    name,
                    to,
                    switch.effect,
                    ink,
                ) {
                    Ok(name) => self.names.extend(name),
                    Err(error) => web_sys::console::error_1(&error),
                }
            }
        }
        let (strands, flight) = (&self.strands, &self.flight);
        let zoom = switch.size as f32 / 100.;
        // The sound runs from the light to both ends of the name, with the
        // low notes on its left and the high ones on its right.
        let loudness = |x: f32, share: f32| {
            let i = ((x - flight.head).abs() / (STEP * zoom)) as usize;
            let level = |k: usize| strands.curves[k].get(i).map_or(0., |[_, level]| *level);
            let band = share.clamp(0., 1.) * (COUNT - 1) as f32;
            let low = (band as usize).min(COUNT - 2);
            let mix = band - low as f32;
            level(low) * (1. - mix) + level(low + 1) * mix
        };
        let trace = |at: f32| strands.curves[1][(at * 0.5 * POINTS as f32) as usize][0];
        self.names.retain_mut(|name| {
            let lit = flight.cards.get(name.card).map_or(0., |card| card.lit);
            let used = name.card == to;
            // Fades out of the name that was left.
            let share = if used { 1. } else { 0. };
            let moved = name.animate(
                strands.level * share,
                lit,
                |x, at| loudness(x, at) * share,
                |at| trace(at) * if used { 1. } else { lit },
                elapsed,
            );
            moved.is_ok() && (used || lit > 0.01)
        });
    }

    /// Paint one frame. Returns false once the popup is out of sight.
    fn frame(&mut self, at: f64) -> bool {
        let Some(switch) = self.switch.clone() else {
            return false;
        };
        let fresh = self.last == 0.;
        // After a pause the light goes on from where it was, without a jump.
        let step = (at - self.last).clamp(0., 34.);
        self.last = at;
        // The first frame has no time before it.
        let elapsed = if fresh { 0. } else { (step / 1000.) as f32 };
        if (2. ..50.).contains(&step) {
            self.pace += (step - self.pace) * 0.1;
        }
        let size = self.size();
        let row = Row::new(switch.computers.len(), size[0], switch.look, switch.size);
        let before = self.flight.head;
        self.flight.advance(&row, elapsed);
        let playhead = self.playhead(at);
        let sound = playhead.as_ref().map(|(clip, at)| (clip.as_ref(), *at));
        let travel = (self.flight.head - before) / row.zoom;
        self.strands.follow(sound, elapsed, travel);

        let leaving = at - self.since > f64::from(switch.hold_ms);
        self.shown = if leaving {
            (self.shown - elapsed / FALL).max(0.)
        } else {
            (self.shown + elapsed / RISE).min(1.)
        };
        let shown = self.shown * self.shown * (3. - 2. * self.shown);
        let _ = self
            .stage
            .style()
            .set_property("opacity", &format!("{shown:.4}"));

        let done = leaving && self.shown == 0.;
        self.sing(&switch, elapsed);
        if let Some(document) = self.window.document() {
            for (i, card) in self.flight.cards.iter().enumerate() {
                let name = self.names.iter().find(|name| name.card == i);
                // Its letters light up one by one when the light arrives.
                let waits = switch.look == Look::Keywave && i == switch.to;
                let dim = match switch.look {
                    Look::Keywave => UNLIT,
                    Look::Glow => 0.5,
                };
                let mut lit = dim + (1. - dim) * card.lit;
                if switch.look == Look::Keywave {
                    lit *= 1. - 0.45 * card.dim;
                }
                if let Some(style) = style(&document, &format!("name-{i}")) {
                    let opacity = if waits { dim } else { lit };
                    let _ = style.set_property("opacity", &format!("{opacity:.3}"));
                    let shows = if name.is_some() { "hidden" } else { "visible" };
                    let _ = style.set_property("visibility", shows);
                }
                if let Some(style) = style(&document, &format!("logo-{i}")) {
                    if switch.look == Look::Keywave {
                        // Dark on a bright card. At the end every logo has the
                        // color again that Ueye gave it.
                        let dark = switch.highlight == Highlight::Spotlight
                            && bright(switch.accent)
                            && card.grown > 0.5
                            && !done;
                        let ink = if dark || switch.light { INK } else { "#fff" };
                        let _ = style.set_property("color", ink);
                    }
                    let hop = name.map_or(0., Name::hop);
                    let os = switch.computers.get(i).and_then(|c| c.os.as_deref());
                    let lift = match os {
                        Some("macos") => fit::APPLE * fit::LOGO * row.card / Row::CARD,
                        _ => 0.,
                    };
                    let shows = match switch.look {
                        Look::Keywave => WATERMARK * lit,
                        Look::Glow => lit,
                    };
                    let _ = style.set_property("opacity", &format!("{shows:.3}"));
                    let _ = style.set_property("--hop", &format!("{:.2}px", -hop - lift));
                }
            }
        }
        if let Some(canvas) = &mut self.canvas {
            if canvas.lost() {
                // Keywave starts a new page.
                let _ = self.window.location().reload();
            } else if done {
                canvas.clear();
            } else {
                let frame = Frame {
                    flight: &self.flight,
                    before,
                    row,
                    accent: switch.accent,
                    light: switch.light,
                    look: switch.look,
                    highlight: switch.highlight,
                    time: ((at / 1000.) % 1000.) as f32,
                };
                canvas.paint(
                    size,
                    self.window.device_pixel_ratio() as f32,
                    &self.strands,
                    &frame,
                );
            }
        }
        if done {
            self.running = false;
            self.names.clear();
            self.last = 0.;
            send(&self.window, FromPage::Hidden(switch.id));
        }
        !done
    }
}

/// Whether dark letters read better on this color.
fn bright([r, g, b]: [u8; 3]) -> bool {
    0.3 * f32::from(r) + 0.59 * f32::from(g) + 0.11 * f32::from(b) > 140.
}

fn style(document: &Document, key: &str) -> Option<CssStyleDeclaration> {
    let element = document.query_selector(&format!("[data-ueye-key='{key}']"));
    Some(element.ok()??.unchecked_into::<HtmlElement>().style())
}
