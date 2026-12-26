// The letters of the names. Their atlas has the coverage of each one in red,
// its near glow in green, its wide glow in blue and its outline in alpha.
// The glow of all letters is below their outlines, and those are below the
// letters, so no letter covers a part of the next one.

const GLOW = 0;
const OUTLINE = 1;

struct Letter {
    @location(0) origin: vec2f,  // the middle of the letter in pixels
    @location(1) box: vec4f,     // its part of the atlas around the middle: left, top, right, bottom
    @location(2) atlas: vec2f,   // where the middle is in the atlas
    @location(3) pose: vec4f,    // shift in x and y, slope and size
    @location(4) light: vec4f,   // brightness, of the filled part, glow, and pixels that the colors split
    @location(5) fill: f32,      // the row from which it is filled
    @location(6) ink: vec3f,
    @location(7) near: vec3f,
    @location(8) wide: vec3f,
    @location(9) split: vec3f,
    @location(10) edge: vec3f,   // the color of the outline
    @location(11) layer: f32,
}

struct Corner {
    @builtin(position) position: vec4f,
    @location(0) at: vec2f,
    @location(1) @interpolate(flat) atlas: vec2f,
    @location(2) @interpolate(flat) box: vec4f,
    @location(3) @interpolate(flat) light: vec4f,
    @location(4) @interpolate(flat) fill: f32,
    @location(5) @interpolate(flat) ink: vec3f,
    @location(6) @interpolate(flat) near: vec3f,
    @location(7) @interpolate(flat) wide: vec3f,
    @location(8) @interpolate(flat) split: vec3f,
    @location(9) @interpolate(flat) edge: vec4f,  // and the layer
}

@group(0) @binding(0) var<uniform> target_size: vec4f;
@group(1) @binding(0) var atlas: texture_2d<f32>;
@group(1) @binding(1) var smooth_pixels: sampler;

@vertex
fn place(letter: Letter, @builtin(vertex_index) i: u32) -> Corner {
    let corner = vec2f(f32(i & 1u), f32(i >> 1u));
    let at = mix(letter.box.xy, letter.box.zw, corner);
    let grown = at * letter.pose.w;
    let leaning = vec2f(grown.x, grown.y - letter.pose.z * grown.x);
    let pixel = letter.origin + letter.pose.xy + leaning;
    let clip = pixel / target_size.xy * vec2f(2.0, -2.0) + vec2f(-1.0, 1.0);
    return Corner(vec4f(clip, 0.0, 1.0), at, letter.atlas, letter.box, letter.light, letter.fill,
                  letter.ink, letter.near, letter.wide, letter.split,
                  vec4f(letter.edge, letter.layer));
}

fn read(corner: Corner, shift: f32) -> vec4f {
    let at = vec2f(corner.at.x + shift, corner.at.y);
    let inside = step(corner.box.x, at.x) * step(at.x, corner.box.z);
    let size = vec2f(textureDimensions(atlas));
    return inside * textureSampleLevel(atlas, smooth_pixels, (corner.atlas + at) / size, 0.0);
}

fn over(below: vec4f, color: vec3f, alpha: f32) -> vec4f {
    return vec4f(color * alpha, alpha) + below * (1.0 - alpha);
}

@fragment
fn ink(corner: Corner) -> @location(0) vec4f {
    let here = read(corner, 0.0);
    let bright = corner.light.x;
    let layer = i32(corner.edge.w);
    if layer == GLOW {
        let wide = over(vec4f(0.0), corner.wide, here.b);
        return over(wide, corner.near, here.g) * corner.light.z;
    }
    if layer == OUTLINE {
        return over(vec4f(0.0), corner.edge.rgb, 0.85 * here.a);
    }
    var color = vec4f(0.0);
    // Copies in the accent and its opposite peek out on both sides.
    let split = corner.light.w;
    if split > 0.01 {
        color = over(color, corner.split, 0.75 * bright * read(corner, -split).r);
        color = over(color, corner.wide, 0.75 * bright * read(corner, split).r);
    }
    // A dim letter is closer to its outline in color. It never lets the wave
    // through.
    let filled = corner.light.y * clamp(corner.at.y - corner.fill + 0.5, 0.0, 1.0);
    let lit = clamp(1.0 - (1.0 - bright) * (1.0 - filled), 0.0, 1.0);
    return over(color, mix(corner.edge.rgb, corner.ink, lit), here.r);
}
