// The look of the app: cut metal cards, crisp traces inside the outline of the
// loudness, and light that the bevels catch.

const vec3 HOT = vec3(1.0);

float absorbed(float light) {
    return 1.0 - 1.0 / (1.0 + light + 0.6 * light * light);
}

// A box with cut corners.
float cut_box(vec2 p, vec2 half_size, float cut) {
    vec2 q = abs(p) - half_size;
    return max(max(q.x, q.y), (q.x + q.y + cut) * 0.7071);
}

float covers(float distance) {
    return clamp(0.5 - distance * scale, 0.0, 1.0);
}

// Traces, outline, the inside of the outline, and light, on one side.
vec4 trail(vec2 p) {
    if (p.x < -70.0 || p.x > STEP * float(POINTS - 1)) return vec4(0.0);
    float at = max(p.x, 0.0) / STEP;
    int here = min(int(at), POINTS - 2);
    int first = max(here - NEAR, 0), last = min(here + NEAR, POINTS - 2);
    float along = exp(-max(p.x, 0.0) / fall);
    along *= 1.0 - smoothstep(0.6, 1.0, p.x / (STEP * float(POINTS)));
    float left = 0.3 * energy * (1.0 - smoothstep(0.7, 1.0, p.x / (flown + 1.0)));
    vec4 sum = vec4(0.0);
    vec2 envelope = vec2(0.0);
    for (int k = 0; k < 3; k++) {
        float near = 1e3, loud = 0.0;
        vec2 a = vec2(0.0);
        for (int i = first; i <= last + 1; i++) {
            vec2 point = texelFetch(strands, ivec2(i, k), 0).rg;
            float x = float(i) * STEP;
            float open = smoothstep(0.0, 26.0, x) * exp(-x / (fall * 2.2));
            vec2 b = vec2(x, point.r * reach * open);
            if (i > first) near = min(near, segment(p, a, b));
            a = b;
            loud = max(loud, point.g);
            if (i == here || i == here + 1) envelope[i - here] = max(envelope[i - here], point.g * open);
        }
        float bright = sqrt(along) * (left + loud) * (1.0 - 0.16 * float(k));
        sum.x = max(sum.x, min(bright * 1.8, 1.0) * clamp(1.15 - near * 0.9, 0.0, 1.0));
        sum.w += bright * (0.75 * exp(-near * near / 14.0) + 0.42 * exp(-near / 13.0));
    }
    // The outline floats just outside the traces.
    envelope *= 0.78 * reach;
    float edge = mix(envelope.x, envelope.y, fract(at)) + 1.0;
    float slope = (envelope.y - envelope.x) / STEP;
    float off = (abs(p.y) - edge) / sqrt(1.0 + slope * slope);
    float shown = step(0.0, p.x) * sqrt(along) * smoothstep(1.5, 6.0, edge);
    sum.y = shown * clamp(1.1 - abs(off) * 1.1, 0.0, 1.0);
    sum.z = shown * clamp(0.5 - off, 0.0, 1.0);
    return sum;
}

void main() {
    vec2 p = vec2(gl_FragCoord.x, size.y * scale - gl_FragCoord.y) / scale;
    vec2 q = p - vec2(0.0, 0.5 * size.y);
    // The wave ends with the outer cards, which may have shrunk.
    float left = row.x + 0.5 * row.y * (1.0 - cards[0].z);
    float right = row.x + float(count) * (row.y + row.z) - row.z - 0.5 * row.y * (1.0 - cards[count - 1].z);
    float inside = smoothstep(left - 4.0, left + 30.0, q.x) * (1.0 - smoothstep(right - 30.0, right + 4.0, q.x));

    vec4 wave = vec4(0.0);
    if (sides.x > 0.004) wave += sides.x * trail(vec2(head.x - q.x, q.y));
    if (sides.y > 0.004) wave += sides.y * trail(vec2(q.x - head.x, q.y));
    wave *= inside;

    // The light is a cut gem that stretches while it flies.
    float power = clamp(max(energy, 0.9 * level), 0.0, 1.0);
    float speed = abs(head.x - head.y);
    float far = segment(q, vec2(head.y, 0.0), vec2(head.x, 0.0));
    float gem = abs(q.x - 0.5 * (head.x + head.y)) / (1.5 + 0.09 * speed) + abs(q.y);
    float core = smoothstep(0.0, 0.25, power) * clamp((mix(2.5, 6.5, power) - gem) * scale, 0.0, 1.0);
    wave.w += power * (1.5 * exp(-far / 7.0) + 0.55 * exp(-far / 30.0));

    vec3 tint = accent;
    vec3 hot = paper > 0.5 ? accent * 0.66 : mix(accent, HOT, 0.75);
    // A dark accent such as red fills a card with a deep shade. A bright one
    // stays light enough for the dark letters on it.
    float weight = smoothstep(0.4, 0.6, dot(accent, vec3(0.30, 0.59, 0.11)));
    vec3 deep = accent * mix(0.60, 0.86, weight);
    float ambient = paper > 0.5 ? 0.32 : 1.0;

    vec3 sum = vec3(0.0);
    float alpha = 0.0, clear = 0.0, rim = 0.0, mine = 0.0, rings = 0.0;
    float cut = 16.0 * row.y / 204.0;
    vec2 half_size = 0.5 * vec2(row.y, row.w);
    for (int i = 0; i < count; i++) {
        vec2 c = q - vec2(row.x + float(i) * (row.y + row.z) + half_size.x, 0.0);
        float grown = cards[i].z;
        c /= grown;
        float edge = cut_box(c, half_size, cut) * grown;
        if (edge > 60.0) continue;
        float lit = cards[i].x, burst = cards[i].y, beat = cards[i].w;
        // How far this card stands out, and how far it steps back.
        float stands = clamp(highlight == 1 ? (grown - 1.0) / 0.16 : (grown - 1.0) / 0.06, 0.0, 1.0);
        float back = dims[i];
        // The shadow of every card in the app.
        float shade = 0.42 * exp(-pow(max(cut_box(c - vec2(0.0, 4.0), half_size, cut), 0.0) / 8.0, 1.3));
        alpha = max(alpha, shade);
        float body = covers(edge);
        if (body > 0.0) {
            float t = clamp(0.5 + c.y / row.w, 0.0, 1.0);
            vec3 bevel = paper > 0.5 ? mix(vec3(1.0), vec3(0.604, 0.643, 0.698), t)
                                     : mix(vec3(0.404, 0.447, 0.510), vec3(0.176, 0.200, 0.239), t);
            vec3 metal = paper > 0.5 ? mix(vec3(1.0), vec3(0.878, 0.886, 0.898), t)
                                     : mix(vec3(0.176, 0.204, 0.255), vec3(0.047, 0.059, 0.082), t);
            float face = covers(edge + 1.0 + 0.5 * smoothstep(0.8, 1.0, t));
            if (highlight == 0) {
                // Blood rushes in with each beat.
                metal = mix(metal, deep * mix(1.0, 0.62, t), stands * (0.25 + 0.60 * beat));
                bevel = mix(bevel, tint, stands * (0.5 + 0.5 * beat));
            } else if (highlight == 1) {
                metal = mix(metal, deep * mix(1.0, 0.68, t), stands * 0.96);
                bevel = mix(bevel, mix(tint, vec3(1.0), 0.15), stands);
            } else {
                metal = mix(metal, deep * 0.8, stands * 0.35);
            }
            // The cards without the control step back into the dark.
            metal *= 1.0 - back * (paper > 0.5 ? 0.24 : 0.62);
            bevel *= 1.0 - back * (paper > 0.5 ? 0.20 : 0.62);
            sum = mix(sum, mix(bevel, metal, face), body);
            clear = max(clear, body);
            rim = max(rim, body - face);
            // The accent runs along the left and the lower edge, like on the
            // cards of the app, and all around as the light lands.
            float share = c.x / row.y + 0.5;
            float low = max(1.0 - smoothstep(0.0, cut + 3.0, c.x + half_size.x), smoothstep(-cut - 3.0, 0.0, c.y - half_size.y));
            float run = low * exp(-1.5 * share) * smoothstep(-0.9, 0.6, c.y / half_size.y);
            float band = covers(edge) * covers(-(edge + 2.0));
            mine += band * (lit * (1.35 * run + 0.30) + 0.7 * burst);
            float thick = covers(edge) * covers(-(edge + (highlight == 0 ? 2.5 + 1.5 * beat : 3.0)));
            if (highlight == 0) mine += thick * stands * (0.65 + 0.45 * beat);
            if (highlight == 1) mine += thick * stands * 0.75;
            if (highlight == 2) {
                // Two lights chase each other around the edge.
                float around = atan(c.y / half_size.y, c.x / half_size.x) / 6.2832;
                float chase = pow(0.5 + 0.5 * cos(6.2832 * (2.0 * around - 1.1 * time)), 5.0);
                mine += thick * stands * (0.75 + 1.6 * chase);
                wave.w += stands * chase * 0.9 * exp(min(edge, 0.0) / 9.0);
            }
            if (highlight == 0) wave.w += stands * beat * 0.25 * exp(min(edge, 0.0) / 12.0);
            wave.w += (highlight == 2 ? 1.0 : 1.0 - 0.7 * stands) * lit * (0.16 + 0.20 * level) * (0.35 + run) * exp(min(edge, 0.0) / 11.0) + 0.3 * burst * exp(min(edge, 0.0) / 14.0);
        } else {
            wave.w += (0.24 * lit * (0.5 + level) + 0.4 * burst) * exp(-edge / 9.0);
            if (highlight == 0) wave.w += stands * (0.25 + 0.7 * beat) * exp(-edge / (8.0 + 9.0 * beat));
            if (highlight == 1) wave.w += stands * 0.35 * exp(-edge / 12.0);
            if (highlight == 2) {
                wave.w += stands * 0.45 * exp(-edge / 9.0);
                for (int k = 0; k < 2; k++) {
                    float phase = fract(1.05 * cards[i].w + 0.5 * float(k));
                    float ring = abs(edge - 50.0 * phase);
                    float faint = stands * pow(1.0 - phase, 1.4);
                    rings = max(rings, faint * clamp(1.9 - 0.4 * phase - ring, 0.0, 1.0));
                    wave.w += 0.5 * faint * exp(-ring / 5.0);
                }
            }
        }
    }
    // The shadow lies behind the cards.
    sum += vec3(0.027, 0.039, 0.059) * alpha * (1.0 - clear);
    alpha = max(alpha, clear);

    float light = wave.w * ambient * (1.0 + 2.2 * rim * clear);
    float glow = absorbed(1.15 * light);
    float reached = alpha + (1.0 - alpha) * 0.75 * absorbed(light);
    float flare = clamp(0.4 * (light - 0.9), 0.0, 0.6);
    sum = mix(sum, mix(tint, hot, flare) * reached, glow);
    alpha = reached;

    // The curves run on across the gaps between the cards.
    float line = 0.5 * wave.y;
    float inner = 0.13 * wave.z;
    float hair = inside * (0.30 * clamp(1.0 - abs(q.y) * 1.2, 0.0, 1.0));
    float cover = clamp(max(max(line, inner), hair), 0.0, 1.0);
    alpha += (1.0 - alpha) * cover;
    sum = mix(sum, tint * alpha, cover);
    float bright = clamp(max(wave.x, core), 0.0, 1.0);
    alpha += (1.0 - alpha) * max(bright, clamp(mine, 0.0, 1.0));
    sum = mix(sum, mix(tint, hot, clamp(mine - 0.7, 0.0, 0.7)) * alpha, clamp(mine, 0.0, 1.0));
    sum = mix(sum, mix(hot, paper > 0.5 ? accent * 0.5 : HOT, core) * alpha, bright);

    // Rings pass behind the other cards.
    rings *= mix(1.0, 0.25, clear);
    alpha += (1.0 - alpha) * rings;
    sum = mix(sum, hot * alpha, rings);

    vec2 border = min(p, size - p);
    float vignette = smoothstep(0.0, 56.0, border.y) * smoothstep(0.0, 8.0, border.x);
    float noise = fract(52.9829189 * fract(dot(gl_FragCoord.xy, vec2(0.06711056, 0.00583715)))) - 0.5;
    color = vec4(clamp(sum + noise / 255.0 * step(0.004, alpha), 0.0, alpha), alpha) * vignette;
}
