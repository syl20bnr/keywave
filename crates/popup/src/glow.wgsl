// The look of the website: round cards, and a comet of neon light.

fn round_box(p: vec2f, half_size: vec2f, radius: f32) -> f32 {
    let q = abs(p) - half_size + radius;
    return min(max(q.x, q.y), 0.0) + length(max(q, vec2f(0.0))) - radius;
}

// The trail on one side. `p` is measured from the light, `x` away from it.
fn trail(p: vec2f, end: f32) -> vec2f {
    if p.x < -24.0 || p.x > STEP * f32(POINTS - 1) { return vec2f(0.0); }
    var sum = vec2f(0.0);
    let at = i32(floor(p.x / STEP));
    let first = clamp(at - NEAR, 0, POINTS - 2);
    let last = clamp(at + NEAR, 0, POINTS - 2);
    var along = exp(-max(p.x, 0.0) / scene.fall);
    // End softly where the strands end.
    along *= 1.0 - smoothstep(0.6, 1.0, p.x / (STEP * f32(POINTS)));
    let left = 0.3 * scene.energy * (1.0 - smoothstep(0.7, 1.0, p.x / (scene.flown + 1.0)));
    for (var k = 0; k < 3; k++) {
        var near = 1e3;
        var loud = 0.0;
        var a = vec2f(0.0);
        for (var i = first; i <= last + 1; i++) {
            let point = strand(k, i);
            let x = min(f32(i) * STEP, end);
            // Every strand leaves from the light itself.
            let open = opens(x, end, 34.0, scene.fall * 1.7);
            let b = vec2f(x, point.x * scene.reach * open);
            if i > first { near = min(near, segment(p, a, b)); }
            a = b;
            loud = max(loud, point.y);
        }
        let bright = along * (left + loud) * (1.0 - 0.2 * f32(k));
        let line = exp(-near * near / 1.5) + 0.55 * exp(-near * 0.42);
        let halo = 0.24 * exp(-near * 0.075);
        sum += bright * vec2f(line + halo, line);
    }
    return sum;
}

// The steady wave of a ring in the parts of `trail`.
fn flow(s: f32, y: f32, open: f32, over: f32) -> vec4f {
    var sum = vec2f(0.0);
    for (var k = 0; k < 3; k++) {
        let crest = crest(k, s, open);
        let near = length(vec2f((y - crest.x) / sqrt(1.0 + crest.y * crest.y), over));
        let bright = 0.8 * crest.z * (1.0 - 0.2 * f32(k));
        let line = exp(-near * near / 1.5) + 0.55 * exp(-near * 0.42);
        sum += bright * vec2f(line + 0.16 * exp(-near * 0.075), line);
    }
    return vec4f(sum, 0.0, 0.0);
}

// Light that meets does not get brighter, or the ends would glare.
fn joined(a: vec4f, b: vec4f) -> vec4f {
    return max(a, b);
}

@fragment
fn paint(@builtin(position) pixel: vec4f) -> @location(0) vec4f {
    let p = pixel.xy / scene.scale;
    let q = along(p);

    // x is the light in the accent, y is the part that burns white.
    var light = vec2f(0.0);
    if scene.sides.x > 0.004 { light += scene.sides.x * trail(vec2f(-q.x, q.y), scene.ends.x); }
    if scene.sides.y > 0.004 { light += scene.sides.y * trail(q, scene.ends.y); }

    if scene.ring > 0.0 { light = ring(p).xy; }

    // The light itself, stretched over the way it went in this frame.
    let power = clamp(max(scene.energy, 0.85 * scene.level), 0.0, 1.0);
    // It turns with the wave of a ring instead.
    let past = select(along(scene.before), vec2f(0.0), scene.ring > 0.0);
    let far = segment(q, past, vec2f(0.0));
    let star = exp(-far * far / mix(9.0, 26.0, power));
    let flare = exp(-abs(q.y) * 0.9) * exp(-abs(q.x) * 0.045);
    light += power * vec2f(1.5 * star + 0.95 * exp(-far * 0.075) + 0.20 * exp(-far * 0.028) + 0.5 * flare,
                           1.7 * star + 0.5 * exp(-far * 0.16) + 0.4 * flare);

    // The line that joins the computers at rest.
    let x = select(dot(p, scene.way), q.x, scene.ring > 0.0);
    let rest = abs(q.y - 1.2 * sin(x * 0.021 + scene.time * 1.7) * sin(x * 0.0047 - scene.time * 0.6));
    light.x += joins(q.x) * (0.24 * exp(-rest * 0.9) + 0.06 * exp(-rest * 0.12));

    // The cards catch the light.
    var fill = 0.0;
    for (var i = 0; i < i32(scene.count); i++) {
        let edge = round_box(p - spot(i), 0.5 * scene.card.xy, 10.0);
        if edge > 110.0 { continue; }
        let lit = scene.cards[i].x;
        let burst = scene.cards[i].y;
        let rim = exp(-(edge + 0.8) * (edge + 0.8) / 1.1);
        let wide = exp(-max(edge, 0.0) / 15.0) * step(-0.5, edge)
                 + 0.6 * exp(min(edge, 0.0) / 9.0) * step(edge, -0.5);
        let passing = 1.1 * power * exp(-far / 70.0);
        light.x += rim * (0.95 * lit + passing + 1.2 * burst);
        light.y += rim * (0.10 * lit + 0.6 * passing + 1.1 * burst);
        light.x += wide * (lit * (0.17 + 0.22 * scene.level) + 0.55 * burst);
        let body = 1.0 - smoothstep(-1.0, 0.5, edge);
        fill += body * (0.10 * lit + 0.05 * lit * scene.level + 0.10 * burst + 0.16 * power * exp(-far / 110.0));
    }

    let shown = vignette(p);
    let glow = shown * (1.0 - exp(-light.x));
    let core = shown * (1.0 - exp(-1.3 * light.y));

    let accent = scene.accent.rgb;
    var color: vec4f;
    if scene.paper > 0.5 {
        // Light cannot add to white, so it colors the paper instead.
        let alpha = clamp(1.0 - (1.0 - glow) * (1.0 - fill), 0.0, 1.0);
        color = vec4f(mix(accent, accent * 0.62, core) * alpha, alpha);
    } else {
        let sum = clamp(accent * (glow + fill) + vec3f(core) * (1.0 - 0.35 * accent), vec3f(0.0), vec3f(1.0));
        color = vec4f(sum, max(sum.r, max(sum.g, sum.b)));
    }
    let noise = grain(pixel.xy) / 255.0 * step(0.002, color.a);
    return clamp(color + noise, vec4f(0.0), vec4f(1.0));
}
