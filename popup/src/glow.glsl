// The look of the website: round cards, and a comet of neon light.

float card(vec2 p, vec2 middle, vec2 half_size, float radius) {
    vec2 q = abs(p - middle) - half_size + radius;
    return min(max(q.x, q.y), 0.0) + length(max(q, 0.0)) - radius;
}

// The trail on one side. `p` is measured from the light, `x` away from it.
vec2 trail(vec2 p) {
    if (p.x < -24.0 || p.x > STEP * float(POINTS - 1)) return vec2(0.0);
    vec2 sum = vec2(0.0);
    float at = p.x / STEP;
    int first = clamp(int(floor(at)) - NEAR, 0, POINTS - 2);
    int last = clamp(int(floor(at)) + NEAR, 0, POINTS - 2);
    float along = exp(-max(p.x, 0.0) / fall);
    // End softly where the strands end.
    along *= 1.0 - smoothstep(0.6, 1.0, p.x / (STEP * float(POINTS)));
    for (int k = 0; k < 3; k++) {
        float near = 1e3, loud = 0.0;
        vec2 a = vec2(0.0);
        for (int i = first; i <= last + 1; i++) {
            vec2 point = texelFetch(strands, ivec2(i, k), 0).rg;
            float x = float(i) * STEP;
            // Every strand leaves from the light itself.
            float open = smoothstep(0.0, 34.0, x) * exp(-x / (fall * 1.7));
            vec2 b = vec2(x, point.r * reach * open);
            if (i > first) near = min(near, segment(p, a, b));
            a = b;
            loud = max(loud, point.g);
        }
        float bright = along * (0.3 * energy * (1.0 - smoothstep(0.7, 1.0, p.x / (flown + 1.0))) + loud) * (1.0 - 0.2 * float(k));
        float line = exp(-near * near / 1.5) + 0.55 * exp(-near * 0.42);
        float halo = 0.24 * exp(-near * 0.075);
        sum += bright * vec2(line + halo, line);
    }
    return sum;
}

void main() {
    vec2 p = vec2(gl_FragCoord.x, size.y * scale - gl_FragCoord.y) / scale;
    float middle = 0.5 * size.y;
    vec2 q = p - vec2(0.0, middle);

    // x is the light in the accent, y is the part that burns white.
    vec2 light = vec2(0.0);
    float right = row.x + float(count) * (row.y + row.z) - row.z;
    float inside = smoothstep(row.x - 30.0, row.x + 40.0, q.x) * (1.0 - smoothstep(right - 40.0, right + 30.0, q.x));
    if (sides.x > 0.004) light += inside * sides.x * trail(vec2(head.x - q.x, q.y));
    if (sides.y > 0.004) light += inside * sides.y * trail(vec2(q.x - head.x, q.y));

    // The light itself, stretched over the way it went in this frame.
    float power = clamp(max(energy, 0.85 * level), 0.0, 1.0);
    float far = segment(q, vec2(head.y, 0.0), vec2(head.x, 0.0));
    float star = exp(-far * far / mix(9.0, 26.0, power));
    float flare = exp(-abs(q.y) * 0.9) * exp(-abs(q.x - head.x) * 0.045);
    light += power * vec2(1.5 * star + 0.95 * exp(-far * 0.075) + 0.20 * exp(-far * 0.028) + 0.5 * flare,
                          1.7 * star + 0.5 * exp(-far * 0.16) + 0.4 * flare);

    // The line that joins the computers at rest.
    float rest = abs(q.y - 1.2 * sin(q.x * 0.021 + time * 1.7) * sin(q.x * 0.0047 - time * 0.6));
    light.x += inside * (0.24 * exp(-rest * 0.9) + 0.06 * exp(-rest * 0.12));

    // The cards catch the light.
    float fill = 0.0;
    for (int i = 0; i < count; i++) {
        float x = row.x + float(i) * (row.y + row.z) + 0.5 * row.y;
        float edge = card(q, vec2(x, 0.0), 0.5 * vec2(row.y, row.w), 10.0);
        if (edge > 110.0) continue;
        float lit = cards[i].x, burst = cards[i].y;
        float rim = exp(-(edge + 0.8) * (edge + 0.8) / 1.1);
        float wide = exp(-max(edge, 0.0) / 15.0) * step(-0.5, edge)
                   + 0.6 * exp(min(edge, 0.0) / 9.0) * step(edge, -0.5);
        float passing = 1.1 * power * exp(-far / 70.0);
        light.x += rim * (0.95 * lit + passing + 1.2 * burst);
        light.y += rim * (0.10 * lit + 0.6 * passing + 1.1 * burst);
        light.x += wide * (lit * (0.17 + 0.22 * level) + 0.55 * burst);
        float body = 1.0 - smoothstep(-1.0, 0.5, edge);
        fill += body * (0.10 * lit + 0.05 * lit * level + 0.10 * burst + 0.16 * power * exp(-far / 110.0));
    }

    // Fade before the page ends.
    vec2 border = min(q + vec2(0.0, middle), size - p);
    float vignette = smoothstep(0.0, 56.0, border.y) * smoothstep(0.0, 20.0, border.x);
    float glow = vignette * (1.0 - exp(-light.x));
    float core = vignette * (1.0 - exp(-1.3 * light.y));

    float noise = fract(52.9829189 * fract(dot(gl_FragCoord.xy, vec2(0.06711056, 0.00583715)))) - 0.5;
    if (paper > 0.5) {
        // Light cannot add to white, so it colors the paper instead.
        vec3 ink = mix(accent, accent * 0.62, core);
        float alpha = clamp(1.0 - (1.0 - glow) * (1.0 - fill), 0.0, 1.0);
        color = vec4(ink * alpha, alpha);
    } else {
        vec3 sum = accent * (glow + fill) + vec3(core) * (1.0 - 0.35 * accent);
        sum = clamp(sum, 0.0, 1.0);
        color = vec4(sum, max(sum.r, max(sum.g, sum.b)));
    }
    color = clamp(color + noise / 255.0 * step(0.002, color.a), 0.0, 1.0);
}
