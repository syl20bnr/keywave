//! Paints the light with WebGL2.
use wasm_bindgen::{JsCast as _, JsValue};
use web_sys::{
    HtmlCanvasElement, WebGl2RenderingContext as Gl, WebGlContextAttributes, WebGlProgram,
};

use crate::flight::{Flight, Row};
use crate::protocol::{Highlight, Look};
use crate::strands::{COUNT, POINTS, Strands};

const COVER: &str = "#version 300 es
void main() {
    vec2 corner = vec2(gl_VertexID == 1 ? 3. : -1., gl_VertexID == 2 ? 3. : -1.);
    gl_Position = vec4(corner, 0., 1.);
}";

/// As many as the shader has room for.
pub const MOST_CARDS: usize = 16;

pub struct Canvas {
    element: HtmlCanvasElement,
    gl: Gl,
    /// One for each look.
    programs: [WebGlProgram; 2],
    texels: Vec<f32>,
}

/// Everything about a frame that is not a strand.
pub struct Frame<'a> {
    pub flight: &'a Flight,
    /// Where the light was one frame ago.
    pub before: f32,
    pub row: Row,
    pub accent: [u8; 3],
    pub light: bool,
    pub look: Look,
    pub highlight: Highlight,
    pub time: f32,
}

impl Canvas {
    pub fn new(element: HtmlCanvasElement) -> Result<Self, JsValue> {
        let attributes = WebGlContextAttributes::new();
        attributes.set_alpha(true);
        attributes.set_premultiplied_alpha(true);
        attributes.set_antialias(false);
        attributes.set_depth(false);
        let gl: Gl = element
            .get_context_with_context_options("webgl2", &attributes)?
            .ok_or("no WebGL2")?
            .dyn_into()?;
        let programs = [
            concat!(include_str!("common.glsl"), include_str!("keywave.glsl")),
            concat!(include_str!("common.glsl"), include_str!("glow.glsl")),
        ]
        .map(|source| program(&gl, source));
        let [keywave, glow] = programs;
        let programs = [keywave?, glow?];
        gl.bind_texture(Gl::TEXTURE_2D, gl.create_texture().as_ref());
        for side in [Gl::TEXTURE_MIN_FILTER, Gl::TEXTURE_MAG_FILTER] {
            gl.tex_parameteri(Gl::TEXTURE_2D, side, Gl::NEAREST as i32);
        }
        Ok(Self {
            element,
            gl,
            programs,
            texels: vec![],
        })
    }

    pub fn lost(&self) -> bool {
        self.gl.is_context_lost()
    }

    pub fn clear(&self) {
        self.gl.clear_color(0., 0., 0., 0.);
        self.gl.clear(Gl::COLOR_BUFFER_BIT);
    }

    /// Wait for the graphics card. Reading a pixel back is the one sure way.
    pub fn finish(&self) {
        let _ = self.gl.read_pixels_with_opt_u8_array(
            0,
            0,
            1,
            1,
            Gl::RGBA,
            Gl::UNSIGNED_BYTE,
            Some(&mut [0; 4]),
        );
    }

    pub fn paint(&mut self, page: [f32; 2], scale: f32, strands: &Strands, frame: &Frame) {
        let size = page.map(|side| (side * scale).round() as u32);
        if [self.element.width(), self.element.height()] != size {
            self.element.set_width(size[0]);
            self.element.set_height(size[1]);
        }
        let gl = &self.gl;
        let program = &self.programs[frame.look as usize];
        let at = |name: &str| gl.get_uniform_location(program, name);
        gl.use_program(Some(program));
        gl.viewport(0, 0, size[0] as i32, size[1] as i32);
        self.texels.clear();
        self.texels
            .extend(strands.curves.iter().flatten().flatten());
        // SAFETY: nothing allocates while the view into `texels` is alive.
        let texels = unsafe { js_sys::Float32Array::view(&self.texels) };
        let _ = gl
            .tex_image_2d_with_i32_and_i32_and_i32_and_format_and_type_and_opt_array_buffer_view(
                Gl::TEXTURE_2D,
                0,
                Gl::RG32F as i32,
                POINTS as i32,
                COUNT as i32,
                0,
                Gl::RG,
                Gl::FLOAT,
                Some(&texels),
            );
        let Frame { flight, row, .. } = frame;
        // The shaders draw at the plain size, with more pixels per point.
        let zoom = row.zoom;
        let page = page.map(|side| side / zoom);
        let accent = frame.accent.map(|c| f32::from(c) / 255.);
        gl.uniform2f(at("size").as_ref(), page[0], page[1]);
        gl.uniform1f(at("scale").as_ref(), scale * zoom);
        gl.uniform2f(at("head").as_ref(), flight.head / zoom, frame.before / zoom);
        gl.uniform2f(at("sides").as_ref(), flight.sides[0], flight.sides[1]);
        gl.uniform1f(at("energy").as_ref(), flight.energy);
        gl.uniform1f(at("level").as_ref(), strands.level);
        gl.uniform1f(at("reach").as_ref(), 0.74 * row.height / zoom);
        gl.uniform1f(at("fall").as_ref(), 1.05 * row.card / zoom);
        gl.uniform1f(at("flown").as_ref(), flight.flown() / zoom);
        gl.uniform1f(at("time").as_ref(), frame.time);
        gl.uniform3fv_with_f32_array(at("accent").as_ref(), &accent);
        gl.uniform1f(at("paper").as_ref(), f32::from(u8::from(frame.light)));
        let [left, card, gap, height] = [row.left, row.card, row.gap, row.height].map(|v| v / zoom);
        gl.uniform4f(at("row").as_ref(), left, card, gap, height);
        let cards = flight.cards.iter().take(MOST_CARDS);
        let busy = flight.busy();
        let cards: Vec<f32> = cards
            .flat_map(|card| {
                let scale = card.scale(frame.highlight, busy);
                let pulse = match frame.highlight {
                    // The rings need the time itself.
                    Highlight::Beacon => card.age,
                    _ => card.beat(),
                };
                [card.lit, card.burst, scale, pulse]
            })
            .collect();
        let dims: Vec<f32> = flight
            .cards
            .iter()
            .take(MOST_CARDS)
            .map(|card| card.dim)
            .collect();
        gl.uniform1fv_with_f32_array(at("dims").as_ref(), &dims);
        gl.uniform1i(at("highlight").as_ref(), frame.highlight as i32);
        gl.uniform1i(at("count").as_ref(), cards.len() as i32 / 4);
        gl.uniform4fv_with_f32_array(at("cards").as_ref(), &cards);
        gl.draw_arrays(Gl::TRIANGLES, 0, 3);
    }
}

fn program(gl: &Gl, source: &str) -> Result<WebGlProgram, JsValue> {
    let program = gl.create_program().ok_or("no program")?;
    for (kind, source) in [(Gl::VERTEX_SHADER, COVER), (Gl::FRAGMENT_SHADER, source)] {
        let shader = gl.create_shader(kind).ok_or("no shader")?;
        gl.shader_source(&shader, source);
        gl.compile_shader(&shader);
        if gl.get_shader_parameter(&shader, Gl::COMPILE_STATUS) != JsValue::TRUE {
            return Err(gl.get_shader_info_log(&shader).unwrap_or_default().into());
        }
        gl.attach_shader(&program, &shader);
    }
    gl.link_program(&program);
    if gl.get_program_parameter(&program, Gl::LINK_STATUS) != JsValue::TRUE {
        return Err(gl.get_program_info_log(&program).unwrap_or_default().into());
    }
    Ok(program)
}
