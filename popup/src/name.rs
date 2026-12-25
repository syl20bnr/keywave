//! The name of the computer in use, drawn letter by letter over the text that
//! Ueye lays out. That text only hides, so it keeps its place.
use wasm_bindgen::{JsCast as _, JsValue};
use web_sys::{Document, HtmlElement, Window};

use crate::letters::{Letters, separate};
use crate::protocol::Effect;

/// Height of a slice of a glitch, as a share of the size of the text.
const SLICE: f32 = 0.25;

/// A letter in one slice of the name.
struct Glyph {
    index: usize,
    outer: HtmlElement,
    glow: HtmlElement,
    face: HtmlElement,
    /// The filled part, over a dim face.
    full: Option<HtmlElement>,
}

struct Slice {
    element: HtmlElement,
    /// Its place from 0 at the top of the name to 1.
    at: f32,
}

pub struct Name {
    pub card: usize,
    letters: Letters,
    /// Middle of each letter on the page, and from 0 to 1 across the name.
    places: Vec<[f32; 2]>,
    left: f32,
    /// Size of the text.
    size: f32,
    root: HtmlElement,
    slices: Vec<Slice>,
    glyphs: Vec<Glyph>,
    /// The name moves as one. It has less room to grow than a letter.
    whole: bool,
}

impl Name {
    /// Put letters over the name in `text`. None until the page shows `name`.
    pub fn new(
        window: &Window,
        stage: &HtmlElement,
        text: &HtmlElement,
        name: &str,
        card: usize,
        effect: Effect,
        ink: Option<&str>,
    ) -> Result<Option<Self>, JsValue> {
        let document = window.document().ok_or("no document")?;
        if text.text_content().as_deref() != Some(name) {
            return Ok(None);
        }
        let style = window.get_computed_style(text)?.ok_or("no style")?;
        let size = style.get_property_value("font-size")?;
        let size: f32 = size.trim_end_matches("px").parse().unwrap_or(26.);
        let root = element(&document, "div")?;
        root.set_class_name("letters");
        for property in ["font-size", "color"] {
            let value = style.get_property_value(property)?;
            root.style().set_property(property, &value)?;
        }
        if let Some(ink) = ink {
            root.style().set_property("color", ink)?;
        }
        let cut = text.scroll_height() > text.client_height() + 2;
        let mut boxes = vec![];
        if !cut && separate(name) {
            let node = first_text(text).ok_or("no text")?;
            let range = document.create_range()?;
            for (i, letter) in name.chars().enumerate() {
                // Each of these letters is one unit of UTF-16.
                range.set_start(&node, i as u32)?;
                range.set_end(&node, i as u32 + 1)?;
                let rect = range.get_bounding_client_rect();
                if letter != ' ' {
                    boxes.push((letter.to_string(), rect));
                }
            }
        }
        let whole = boxes.is_empty();
        if whole {
            boxes.push((name.into(), text.get_bounding_client_rect()));
        }
        let sides = |f: fn(&web_sys::DomRect) -> f64| boxes.iter().map(move |(_, r)| f(r) as f32);
        let left = sides(|r| r.left()).fold(f32::MAX, f32::min);
        let right = sides(|r| r.right()).fold(f32::MIN, f32::max);
        let top = sides(|r| r.top()).fold(f32::MAX, f32::min);
        let bottom = sides(|r| r.bottom()).fold(f32::MIN, f32::max);
        let count = match effect {
            Effect::Glitch => ((bottom - top) / (SLICE * size)).ceil().max(1.) as usize,
            _ => 1,
        };
        let mut slices = vec![];
        let mut glyphs = vec![];
        let tall = (bottom - top) / count as f32;
        for n in 0..count {
            let slice = element(&document, "div")?;
            if count > 1 {
                // The outer slices keep the glow above and below the name.
                let from = if n == 0 { 0. } else { top + n as f32 * tall };
                let to = match n + 1 {
                    last if last == count => "100%".into(),
                    next => format!("{:.2}px", top + next as f32 * tall),
                };
                let clip = format!("polygon(0 {from:.2}px,100% {from:.2}px,100% {to},0 {to})");
                slice.style().set_property("clip-path", &clip)?;
            }
            for (index, (letter, rect)) in boxes.iter().enumerate() {
                let outer = element(&document, "div")?;
                let style = outer.style();
                style.set_property("left", &format!("{:.3}px", rect.left()))?;
                style.set_property("top", &format!("{:.3}px", rect.top()))?;
                if !whole {
                    let height = format!("{:.3}px", rect.height());
                    style.set_property("line-height", &height)?;
                }
                let part = |class: &str| -> Result<HtmlElement, JsValue> {
                    let part: HtmlElement = if whole {
                        // As Ueye drew it, with its lines and its dots.
                        let copy: HtmlElement = text.clone_node_with_deep(true)?.unchecked_into();
                        copy.remove_attribute("data-ueye-key")?;
                        copy.style().set_property("opacity", "1")?;
                        copy.style().set_property("visibility", "visible")?;
                        copy.style()
                            .set_property("width", &format!("{:.3}px", rect.width()))?;
                        copy
                    } else {
                        element(&document, "span")?
                    };
                    if !whole {
                        part.set_text_content(Some(letter));
                    }
                    let _ = part.class_list().add_1(class);
                    outer.append_child(&part)?;
                    Ok(part)
                };
                let (glow, face) = (part("glow")?, part("face")?);
                let fills = effect == Effect::Fill;
                let full = fills.then(|| part("full")).transpose()?;
                slice.append_child(&outer)?;
                glyphs.push(Glyph {
                    index,
                    outer,
                    glow,
                    face,
                    full,
                });
            }
            root.append_child(&slice)?;
            slices.push(Slice {
                element: slice,
                at: (n as f32 + 0.5) / count as f32,
            });
        }
        let places = boxes
            .iter()
            .map(|(_, rect)| {
                let x = (rect.left() + rect.width() / 2.) as f32;
                [x, (x - left) / (right - left).max(1.)]
            })
            .collect();
        stage.append_child(&root)?;
        Ok(Some(Self {
            card,
            letters: Letters::new(effect, boxes.len()),
            places,
            left,
            size,
            root,
            slices,
            glyphs,
            whole,
        }))
    }

    /// Move with the sound. `loudness` takes a place on the page and one from
    /// 0 to 1 across the name, `trace` one from 0 to 1 along the waveform.
    pub fn animate(
        &mut self,
        level: f32,
        lit: f32,
        loudness: impl Fn(f32, f32) -> f32,
        trace: impl Fn(f32) -> f32,
        elapsed: f32,
    ) -> Result<(), JsValue> {
        let places = &self.places;
        let heard = |i: usize| loudness(places[i][0], places[i][1]);
        self.letters.follow(level, heard, elapsed);
        let split = format!("{:.2}px", 0.12 * self.size * self.letters.split());
        self.root.style().set_property("--split", &split)?;
        for glyph in &self.glyphs {
            let x = (self.places[glyph.index][0] - self.left) / self.size;
            let pose = self.letters.pose(glyph.index, x, lit);
            let grow = if self.whole { 0.3 } else { 1. };
            let place = format!(
                "translateY({:.2}px) skewY({:.3}rad) scale({:.3})",
                -pose.lift * self.size,
                -pose.slope.atan(),
                1. + (pose.scale - 1.) * grow
            );
            glyph.outer.style().set_property("transform", &place)?;
            let halo = format!("{:.3}", pose.halo);
            glyph.glow.style().set_property("opacity", &halo)?;
            let empty = if glyph.full.is_some() { 0.5 } else { 1. };
            let bright = format!("{:.3}", empty * pose.bright);
            glyph.face.style().set_property("opacity", &bright)?;
            if let Some(full) = &glyph.full {
                let full = full.style();
                full.set_property("opacity", &format!("{:.3}", pose.bright))?;
                // Little of a letter is below the line it stands on.
                let clear = 80. * (1. - pose.fill);
                full.set_property("clip-path", &format!("inset({clear:.1}% 0 0 0)"))?;
            }
        }
        if self.slices.len() > 1 {
            for slice in &self.slices {
                let slip = Letters::slip(trace(slice.at)) * self.size;
                let place = format!("translateX({slip:.2}px)");
                slice.element.style().set_property("transform", &place)?;
            }
        }
        Ok(())
    }

    /// How far the logo hops with the name, in points.
    pub fn hop(&self) -> f32 {
        match self.letters.effect {
            Effect::Hop => 0.2 * self.size * self.letters.level * self.letters.level,
            _ => 0.,
        }
    }
}

impl Drop for Name {
    fn drop(&mut self) {
        self.root.remove();
    }
}

fn element(document: &Document, tag: &str) -> Result<HtmlElement, JsValue> {
    Ok(document.create_element(tag)?.unchecked_into())
}

fn first_text(node: &web_sys::Node) -> Option<web_sys::Node> {
    let mut node = node.clone();
    while node.node_type() != web_sys::Node::TEXT_NODE {
        node = node.first_child()?;
    }
    Some(node)
}
