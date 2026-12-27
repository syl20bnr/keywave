// The look of the app: cut metal cards, crisp traces inside the outline of the
// loudness, and light that the bevels catch.

const HOT = vec3f(1.0);

fn absorbed(light: f32) -> f32 {
    return 1.0 - 1.0 / (1.0 + light + 0.6 * light * light);
}

// A box with cut corners.
fn cut_box(p: vec2f, half_size: vec2f, cut: f32) -> f32 {
    let q = abs(p) - half_size;
    return max(max(q.x, q.y), (q.x + q.y + cut) * 0.7071);
}

// The metal clip on the clipboard, which is as large as `half_size`.
fn clip(p: vec2f, half_size: vec2f) -> f32 {
    return cut_box(p + vec2f(0.0, half_size.y - 10.0), vec2f(21.0, 10.0), 6.0);
}

// A clipboard with the clip on its upper edge.
fn clipboard(p: vec2f, half_size: vec2f) -> f32 {
    let board = cut_box(p - vec2f(0.0, 4.0), half_size - vec2f(0.0, 4.0), 12.0);
    return min(board, clip(p, half_size));
}

fn covers(distance: f32) -> f32 {
    return clamp(0.5 - distance * scene.scale, 0.0, 1.0);
}

// Traces, outline, the inside of the outline, and light, on one side.
fn trail(p: vec2f, end: f32) -> vec4f {
    if p.x < -70.0 || p.x > STEP * f32(POINTS - 1) { return vec4f(0.0); }
    let at = max(p.x, 0.0) / STEP;
    let here = min(i32(at), POINTS - 2);
    let first = max(here - NEAR, 0);
    let last = min(here + NEAR, POINTS - 2);
    var along = exp(-max(p.x, 0.0) / scene.fall);
    along *= 1.0 - smoothstep(0.6, 1.0, p.x / (STEP * f32(POINTS)));
    let left = 0.3 * scene.energy * (1.0 - smoothstep(0.7, 1.0, p.x / (scene.flown + 1.0)));
    var sum = vec4f(0.0);
    var envelope = vec2f(0.0);
    for (var k = 0; k < 3; k++) {
        var near = 1e3;
        var loud = 0.0;
        var a = vec2f(0.0);
        for (var i = first; i <= last + 1; i++) {
            let point = strand(k, i);
            let x = min(f32(i) * STEP, end);
            let open = opens(x, end, 26.0, scene.fall * 2.2);
            let b = vec2f(x, point.x * scene.reach * open);
            if i > first { near = min(near, segment(p, a, b)); }
            a = b;
            loud = max(loud, point.y);
            if i == here { envelope.x = max(envelope.x, point.y * open); }
            if i == here + 1 { envelope.y = max(envelope.y, point.y * open); }
        }
        let bright = sqrt(along) * (left + loud) * (1.0 - 0.16 * f32(k));
        sum.x = max(sum.x, min(bright * 1.8, 1.0) * clamp(1.15 - near * 0.9, 0.0, 1.0));
        sum.w += bright * (0.75 * exp(-near * near / 14.0) + 0.42 * exp(-near / 13.0));
    }
    // The outline floats just outside the traces.
    envelope *= 0.78 * scene.reach;
    let edge = mix(envelope.x, envelope.y, fract(at)) + 1.0;
    let slope = (envelope.y - envelope.x) / STEP;
    let off = (abs(p.y) - edge) / sqrt(1.0 + slope * slope);
    let shown = step(0.0, p.x) * sqrt(along) * smoothstep(1.5, 6.0, edge);
    sum.y = shown * clamp(1.1 - abs(off) * 1.1, 0.0, 1.0);
    sum.z = shown * clamp(0.5 - off, 0.0, 1.0);
    return sum;
}

// The steady wave of a ring in the parts of `trail`.
fn flow(s: f32, y: f32, open: f32, over: f32) -> vec4f {
    var sum = vec4f(0.0);
    var edge = 0.0;
    for (var k = 0; k < 3; k++) {
        let crest = crest(k, s, open);
        let near = length(vec2f((y - crest.x) / sqrt(1.0 + crest.y * crest.y), over));
        let bright = crest.z * (1.0 - 0.16 * f32(k));
        sum.x = max(sum.x, min(bright * 1.8, 1.0) * clamp(1.15 - near * 0.9, 0.0, 1.0));
        sum.w += bright * (0.60 * exp(-near * near / 14.0) + 0.30 * exp(-near / 13.0));
        edge = max(edge, crest.w);
    }
    let off = abs(y) - edge - 1.0;
    let shown = smoothstep(1.5, 6.0, edge) * step(over, 0.0);
    sum.y = shown * clamp(1.1 - abs(off) * 1.1, 0.0, 1.0);
    sum.z = shown * clamp(0.5 - off, 0.0, 1.0);
    return sum;
}

fn joined(a: vec4f, b: vec4f) -> vec4f {
    return vec4f(max(a.xyz, b.xyz), a.w + b.w);
}

@fragment
fn paint(@builtin(position) pixel: vec4f) -> @location(0) vec4f {
    let p = pixel.xy / scene.scale;
    let q = along(p);
    let paper = scene.paper > 0.5;
    let count = i32(scene.count);
    let heartbeat = scene.highlight < 0.5;
    let beacon = scene.highlight > 1.5;
    let spotlight = !heartbeat && !beacon;

    var wave = vec4f(0.0);
    if scene.sides.x > 0.004 { wave += scene.sides.x * trail(vec2f(-q.x, q.y), scene.ends.x); }
    if scene.sides.y > 0.004 { wave += scene.sides.y * trail(q, scene.ends.y); }

    if scene.ring > 0.0 { wave = ring(p); }

    // The light is a cut gem that stretches while it flies.
    let power = clamp(max(scene.energy, 0.9 * scene.level), 0.0, 1.0);
    // It leads the wave of a ring instead.
    let past = select(along(scene.before), vec2f(0.0), scene.ring > 0.0);
    let speed = length(past);
    let far = segment(q, past, vec2f(0.0));
    let gem = abs(q.x - 0.5 * past.x) / (1.5 + 0.09 * speed) + abs(q.y - 0.5 * past.y);
    let core = smoothstep(0.0, 0.25, power) * clamp((mix(2.5, 6.5, power) - gem) * scene.scale, 0.0, 1.0);
    wave.w += power * (1.5 * exp(-far / 7.0) + 0.55 * exp(-far / 30.0));

    let accent = scene.accent.rgb;
    let hot = select(mix(accent, HOT, 0.75), accent * 0.66, paper);
    // A dark accent such as red fills a card with a deep shade. A bright one
    // stays light enough for the dark letters on it.
    let weight = smoothstep(0.4, 0.6, dot(accent, vec3f(0.30, 0.59, 0.11)));
    let deep = accent * mix(0.60, 0.86, weight);
    let ambient = select(1.0, 0.32, paper);

    var sum = vec3f(0.0);
    var alpha = 0.0;
    var clear = 0.0;
    var rim = 0.0;
    var mine = 0.0;
    var rings = 0.0;
    var held = 0.0;
    let cut = 16.0 * scene.card.x / 204.0;
    for (var i = 0; i < count; i++) {
        let card = scene.cards[i];
        let grown = card.z;
        let delta = p - spot(i);
        let icon = i == 0 && scene.card.z > 0.0;
        let half_size = select(0.5 * scene.card.xy, scene.card.zw, icon);
        // Most pixels are beyond this card's shadow, even at the peak of a beat.
        if any(abs(delta) > half_size * grown + vec2f(60.0)) { continue; }
        let c = delta / grown;
        let below = c - vec2f(0.0, 4.0);
        let edge = select(cut_box(c, half_size, cut), clipboard(c, half_size), icon) * grown;
        if edge > 60.0 { continue; }
        let lit = card.x;
        let burst = card.y;
        let beat = card.w;
        // How far this card stands out, and how far it steps back.
        let stands = clamp((grown - 1.0) / select(0.06, 0.16, spotlight), 0.0, 1.0);
        let back = scene.spots[i].z;
        // The shadow of every card in the app.
        let shade = 0.42 * exp(-pow(max(select(cut_box(below, half_size, cut), clipboard(below, half_size), icon), 0.0) / 8.0, 1.3));
        alpha = max(alpha, shade);
        let body = covers(edge);
        if body > 0.0 {
            let t = clamp(0.5 + 0.5 * c.y / half_size.y, 0.0, 1.0);
            var bevel = mix(vec3f(0.404, 0.447, 0.510), vec3f(0.176, 0.200, 0.239), t);
            var metal = mix(vec3f(0.176, 0.204, 0.255), vec3f(0.047, 0.059, 0.082), t);
            if paper {
                bevel = mix(vec3f(1.0), vec3f(0.604, 0.643, 0.698), t);
                metal = mix(vec3f(1.0), vec3f(0.878, 0.886, 0.898), t);
            }
            let face = covers(edge + 1.0 + 0.5 * smoothstep(0.8, 1.0, t));
            if heartbeat {
                // Blood rushes in with each beat.
                metal = mix(metal, deep * mix(1.0, 0.62, t), stands * (0.25 + 0.60 * beat));
                bevel = mix(bevel, accent, stands * (0.5 + 0.5 * beat));
            } else if spotlight {
                metal = mix(metal, deep * mix(1.0, 0.68, t), stands * 0.96);
                bevel = mix(bevel, mix(accent, HOT, 0.15), stands);
            } else {
                metal = mix(metal, deep * 0.8, stands * 0.35);
            }
            // The cards without the control step back into the dark.
            metal *= 1.0 - back * select(0.62, 0.24, paper);
            bevel *= 1.0 - back * select(0.62, 0.20, paper);
            sum = mix(sum, mix(bevel, metal, face), body);
            if icon {
                // The waves come out from behind it.
                held = body;
                wave *= mix(vec4f(1.0), vec4f(0.0, 0.0, 0.0, 0.3), body);
                // Lines of text on the paper.
                let ink = mix(bevel, accent, 0.45 * lit);
                for (var k = 0; k < 3; k++) {
                    let wide = select(27.0, 17.0, k == 2);
                    let at = c - vec2f(wide - 27.0, 21.0 * f32(k) - 13.0);
                    sum = mix(sum, ink, 0.8 * covers(cut_box(at, vec2f(wide, 2.2), 1.6)));
                }
                // The clip stands out of a dark groove, with a slot in it.
                let metal_clip = clip(c, half_size);
                sum = mix(sum, metal * select(0.45, 0.80, paper), face * covers(metal_clip - 3.0));
                let shine = clamp(0.5 + 0.05 * (c.y + half_size.y - 10.0), 0.0, 1.0);
                let steel = bevel * mix(1.35, 0.75, shine);
                sum = mix(sum, min(steel, vec3f(1.0)), covers(metal_clip));
                let slot = cut_box(c + vec2f(0.0, half_size.y - 9.0), vec2f(8.0, 2.2), 1.6);
                sum = mix(sum, metal * 0.6, covers(slot));
            }
            clear = max(clear, body);
            rim = max(rim, body - face);
            // The accent runs along the left and the lower edge, like on the
            // cards of the app, and all around as the light lands.
            let share = 0.5 * c.x / half_size.x + 0.5;
            let low = max(1.0 - smoothstep(0.0, cut + 3.0, c.x + half_size.x), smoothstep(-cut - 3.0, 0.0, c.y - half_size.y));
            let run = low * exp(-1.5 * share) * smoothstep(-0.9, 0.6, c.y / half_size.y);
            let band = covers(edge) * covers(-(edge + 2.0));
            mine += band * (lit * (1.35 * run + 0.30) + 0.7 * burst);
            let thick = covers(edge) * covers(-(edge + select(3.0, 2.5 + 1.5 * beat, heartbeat)));
            if heartbeat {
                mine += thick * stands * (0.65 + 0.45 * beat);
                wave.w += stands * beat * 0.25 * exp(min(edge, 0.0) / 12.0);
            } else if spotlight {
                mine += thick * stands * 0.75;
            } else {
                // Two lights chase each other around the edge.
                let around = atan2(c.y / half_size.y, c.x / half_size.x) / 6.2832;
                let chase = pow(0.5 + 0.5 * cos(6.2832 * (2.0 * around - 1.1 * scene.time)), 5.0);
                mine += thick * stands * (0.75 + 1.6 * chase);
                wave.w += stands * chase * 0.9 * exp(min(edge, 0.0) / 9.0);
            }
            wave.w += select(1.0 - 0.7 * stands, 1.0, beacon) * lit * (0.16 + 0.20 * scene.level) * (0.35 + run) * exp(min(edge, 0.0) / 11.0)
                + 0.3 * burst * exp(min(edge, 0.0) / 14.0);
        } else {
            wave.w += (0.24 * lit * (0.5 + scene.level) + 0.4 * burst) * exp(-edge / 9.0);
            if heartbeat {
                wave.w += stands * (0.25 + 0.7 * beat) * exp(-edge / (8.0 + 9.0 * beat));
            } else if spotlight {
                wave.w += stands * 0.35 * exp(-edge / 12.0);
            } else {
                wave.w += stands * 0.45 * exp(-edge / 9.0);
                for (var k = 0; k < 2; k++) {
                    let phase = fract(1.05 * beat + 0.5 * f32(k));
                    let ring = abs(edge - 50.0 * phase);
                    let faint = stands * pow(1.0 - phase, 1.4);
                    rings = max(rings, faint * clamp(1.9 - 0.4 * phase - ring, 0.0, 1.0));
                    wave.w += 0.5 * faint * exp(-ring / 5.0);
                }
            }
        }
    }
    // The shadow lies behind the cards.
    sum += vec3f(0.027, 0.039, 0.059) * alpha * (1.0 - clear);
    alpha = max(alpha, clear);

    let light = wave.w * ambient * (1.0 + 2.2 * rim * clear);
    let glow = absorbed(1.15 * light);
    let reached = alpha + (1.0 - alpha) * 0.75 * absorbed(light);
    let flare = clamp(0.4 * (light - 0.9), 0.0, 0.6);
    sum = mix(sum, mix(accent, hot, flare) * reached, glow);
    alpha = reached;

    // The curves run on across the gaps between the cards.
    let line = 0.5 * wave.y;
    let inner = 0.13 * wave.z;
    let hair = joins(q.x) * (0.30 * clamp(1.0 - abs(q.y) * 1.2, 0.0, 1.0));
    let under = clamp(max(max(line, inner), hair), 0.0, 1.0);
    alpha += (1.0 - alpha) * under;
    sum = mix(sum, accent * alpha, under);
    let bright = clamp(max(wave.x, core * (1.0 - held)), 0.0, 1.0);
    alpha += (1.0 - alpha) * max(bright, clamp(mine, 0.0, 1.0));
    sum = mix(sum, mix(accent, hot, clamp(mine - 0.7, 0.0, 0.7)) * alpha, clamp(mine, 0.0, 1.0));
    sum = mix(sum, mix(hot, select(HOT, accent * 0.5, paper), core) * alpha, bright);

    // Rings pass behind the other cards.
    rings *= mix(1.0, 0.25, clear);
    alpha += (1.0 - alpha) * rings;
    sum = mix(sum, hot * alpha, rings);

    let noise = grain(pixel.xy) / 255.0 * step(0.004, alpha);
    return vec4f(clamp(sum + noise, vec3f(0.0), vec3f(alpha)), alpha) * vignette(p);
}
