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
    ring: f32,          // points between the card in the middle and those around it, or 0
    around: f32,        // how far the wave went around it, from 0 to 1
    accent: vec4f,
    card: vec4f,        // width and height
    spots: array<vec4f, 8>,     // the middles of two cards each
    cards: array<vec4f, 16>,    // how lit each card is, its burst, its size and its beat
    dims: array<vec4f, 4>,      // how far each card steps back
    beams: array<vec4f, 8>,     // start and end of the waves to two cards each, from 0 to 1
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

// The wave between two neighbors in a ring. It has gone a share `gone` of the way
// from `a`, and from `b` too if it comes from `both` sides.
fn link(p: vec2f, a: vec2f, b: vec2f, gone: f32, both: bool) -> vec4f {
    let way = b - a;
    let long = max(length(way), 1.0);
    let x = dot(p - a, way) / long;
    let y = dot(p - a, vec2f(-way.y, way.x)) / long;
    if x < -110.0 || x > long + 110.0 || abs(y) > 110.0 { return vec4f(0.0); }
    let from_end = select(x, min(x, long - x), both);
    let end = gone * long;
    let at = clamp(from_end, 0.0, end);
    var shut = smoothstep(0.0, 46.0, end - at);
    var phase = at;
    if both {
        // Both sides slow down where they meet, so that they join without a corner.
        let left = 0.5 * long - at;
        phase = at + left - sqrt(left * left + 1600.0);
        shut = mix(shut, 1.0, smoothstep(0.45, 0.5, gone));
    }
    return flow(phase, y, smoothstep(0.0, 46.0, at) * shut, abs(from_end - at));
}

// From the middle of a ring to the card in use, and in straight lines from the last
// card to all the others.
// Each look has a `flow` for the wave, `s` points along it and `y` across, as high
// as it is `open`, and `over` points past its end. It has a way to put two together.
fn ring(p: vec2f) -> vec4f {
    let d = p - spot(0);
    var sum = vec4f(0.0);
    let count = i32(scene.count);
    for (var i = 1; i < count; i++) {
        let pair = scene.beams[i / 2];
        let beam = select(pair.xy, pair.zw, i % 2 == 1);
        if beam.y <= beam.x { continue; }
        let way = spot(i) - spot(0);
        let long = length(way);
        let start = beam.x * long;
        let end = beam.y * long;
        let x = dot(d, way) / long;
        let y = dot(d, vec2f(-way.y, way.x)) / long;
        let s = clamp(x, start, end);
        if abs(x - s) < 110.0 && abs(y) < 110.0 {
            let open = smoothstep(0.0, 46.0, s - start) * smoothstep(0.0, 46.0, end - s);
            sum = joined(sum, flow(s, y, open, abs(x - s)));
        }
    }
    if scene.around > 0.0 {
        // It leaves the last card both ways and meets on the other side.
        let others = count - 1;
        let steps = 0.5 * f32(others) * scene.around;
        // Two cards have a single line between them.
        let lines = select(others, others - 1, others < 3);
        for (var i = 1; i <= lines; i++) {
            let next = i % others + 1;
            // How many cards both are away from the last one.
            let here = min(i, others - i);
            let there = min(next, others - next);
            let gone = min(steps - f32(min(here, there)), select(1.0, 0.5, here == there));
            if gone <= 0.0 { continue; }
            let away = here <= there;
            let a = spot(select(next, i, away));
            let b = spot(select(i, next, away));
            sum = joined(sum, link(p, a, b, gone, here == there));
        }
    }
    return sum;
}
