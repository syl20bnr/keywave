// What every look of the popup shares.

struct Scene {
    size: vec2f,        // of the picture in points
    scale: f32,         // pixels per point
    energy: f32,        // brightness of the light without the sound
    head: vec2f,        // where the light is
    before: vec2f,      // where it was one frame ago
    way: vec2f,         // direction of the trail
    sides: vec2f,       // shares of the trail behind the light and ahead of it
    ends: vec2f,        // points from the light to where the wave ends on both sides
    level: f32,         // loudness of the moment
    reach: f32,         // height of a strand
    fall: f32,          // points for the trail to fade to a third
    flown: f32,         // points from where the light left
    time: f32,
    paper: f32,         // 1 over light cards
    highlight: f32,     // how the card in use stands out
    count: f32,         // of the cards
    ring: f32,          // radius of the circle of cards, or 0
    around: f32,        // how far the wave went around it, from 0 to 1
    accent: vec4f,
    card: vec4f,        // width and height
    spots: array<vec4f, 8>,     // the middles of two cards each
    cards: array<vec4f, 16>,    // how lit each card is, its burst, its size and its beat
    dims: array<vec4f, 4>,      // how far each card steps back
    strands: array<vec4f, 576>, // height and loudness of two points each
}

@group(0) @binding(0) var<uniform> scene: Scene;

const STEP = 2.0;
const POINTS = 384;
const NEAR = 9;

@vertex
fn cover(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    return vec4f(select(-1.0, 3.0, i == 1u), select(-1.0, 3.0, i == 2u), 0.0, 1.0);
}

fn strand(k: i32, i: i32) -> vec2f {
    let pair = scene.strands[(k * POINTS + i) / 2];
    return select(pair.xy, pair.zw, i % 2 == 1);
}

fn spot(i: i32) -> vec2f {
    let pair = scene.spots[i / 2];
    return select(pair.xy, pair.zw, i % 2 == 1);
}

// Along the way of the light and across it, measured from the light.
fn along(p: vec2f) -> vec2f {
    let q = p - scene.head;
    return vec2f(dot(q, scene.way), dot(q, vec2f(-scene.way.y, scene.way.x)));
}

// How far a strand opens, `x` points from the light. It closes at the end.
fn opens(x: f32, end: f32, wide: f32, fall: f32) -> f32 {
    return smoothstep(0.0, wide, x) * smoothstep(0.0, 44.0, end - x) * exp(-x / fall);
}

// Whether the line at rest runs here.
fn joins(x: f32) -> f32 {
    return smoothstep(-scene.ends.x - 8.0, -scene.ends.x, x) * (1.0 - smoothstep(scene.ends.y, scene.ends.y + 8.0, x));
}

fn segment(p: vec2f, a: vec2f, b: vec2f) -> f32 {
    let ab = b - a;
    let t = clamp(dot(p - a, ab) / max(dot(ab, ab), 1e-4), 0.0, 1.0);
    return length(p - a - ab * t);
}

fn grain(pixel: vec2f) -> f32 {
    return fract(52.9829189 * fract(dot(pixel, vec2f(0.06711056, 0.00583715)))) - 0.5;
}

// The light fades before the picture ends.
fn vignette(p: vec2f) -> f32 {
    let border = min(p, scene.size - p);
    return smoothstep(0.0, 56.0, border.y) * smoothstep(0.0, 40.0, border.x);
}

// A strand of the steady wave of a ring, which flows away from its start. `s`
// points along the wave it has this height, slope, loudness and greatest height.
fn crest(k: i32, s: f32, open: f32) -> vec4f {
    let t = scene.time;
    let n = f32(k);
    let q = 0.027 * pow(2.1, n);
    let w = 4.6 * pow(1.75, n);
    // Louder parts run along with it.
    let loud = 0.66 + 0.34 * sin(0.016 * s - 3.6 * t + 2.1 * n);
    let tall = 0.4 * scene.reach * open * (0.75 + 0.4 * scene.level) * loud * (1.0 - 0.27 * n);
    let a = q * s - w * t + 1.7 * n;
    let b = 0.57 * q * s - 0.8 * w * t;
    let line = tall * (0.68 * sin(a) + 0.32 * sin(b));
    return vec4f(line, tall * q * (0.68 * cos(a) + 0.182 * cos(b)), loud, tall);
}

// From the middle of a ring to the light, and around through all the cards.
// Each look has a `flow` for the wave, `s` points along it and `y` across, as high
// as it is `open`, and `over` points past its end. It has a way to put two together.
fn ring(p: vec2f) -> vec4f {
    let d = p - spot(0);
    var sum = vec4f(0.0);
    let long = distance(scene.head, spot(0));
    let x = dot(d, scene.way);
    let y = dot(d, vec2f(-scene.way.y, scene.way.x));
    let s = clamp(x, 0.0, long);
    if abs(x - s) < 110.0 && abs(y) < 110.0 {
        let open = smoothstep(0.0, 46.0, s) * smoothstep(0.0, 46.0, long - s);
        sum = flow(s, y, open, abs(x - s));
    }
    let far = length(d);
    let off = far - scene.ring;
    if scene.around > 0.0 && abs(off) < 110.0 {
        // It leaves the last card both ways and meets on the other side.
        let start = normalize(spot(i32(scene.count) - 1) - spot(0));
        let round = acos(clamp(dot(d / max(far, 1.0), start), -1.0, 1.0)) * scene.ring;
        let half_way = 3.1415927 * scene.ring;
        let end = half_way * scene.around;
        let at = min(round, end);
        let shut = mix(smoothstep(0.0, 46.0, end - at), 1.0, smoothstep(0.9, 1.0, scene.around));
        // Both ways slow down where they meet, so that they join without a corner.
        let left = half_way - at;
        let phase = at + left - sqrt(left * left + 1600.0);
        sum = joined(sum, flow(phase, off, smoothstep(0.0, 46.0, at) * shut, round - at));
    }
    return sum;
}
