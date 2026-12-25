#version 300 es
// What every look of the popup shares.
precision highp float;

uniform vec2 size;        // of the page in points
uniform float scale;      // pixels per point
uniform vec2 head;        // where the light is now, and one frame ago
uniform vec2 sides;       // shares of the trail to the left and to the right
uniform float energy;     // brightness of the light without the sound
uniform float level;      // loudness of the moment
uniform float reach;      // height of a strand
uniform float fall;       // points for the trail to fade to a third
uniform float flown;      // points from where the light left
uniform float time;
uniform vec3 accent;
uniform float paper;      // 1 over light cards
uniform vec4 row;         // left edge, card width, gap, card height
uniform int count;
uniform vec4 cards[16];   // how lit each card is, its burst, its size and its beat
uniform float dims[16];   // how far each card steps back
uniform int highlight;     // how the card in use stands out
uniform sampler2D strands; // height and loudness, one row for each strand

out vec4 color;

const float STEP = 2.0;
const int POINTS = 384;
const int NEAR = 9;

float segment(vec2 p, vec2 a, vec2 b) {
    vec2 ab = b - a;
    float t = clamp(dot(p - a, ab) / max(dot(ab, ab), 1e-4), 0.0, 1.0);
    return length(p - a - ab * t);
}
