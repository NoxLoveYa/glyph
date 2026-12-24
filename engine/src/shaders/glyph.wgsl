// Every pass covers its target with one triangle. In order: `average` shrinks the picture, step by step, and then to
// 4 x 6 samples for each cell; `gradient` finds the edges in those; `choose` picks a character and a colour for each
// cell; `paint` draws them. `original` is the picture itself.

struct Settings {
    grid: vec2f,
    cell: vec2f,
    one: vec3f,
    has_one: f32,
    ground: vec3f,
    straight: f32,
    exposure: f32,
    contrast: f32,
    gamma: f32,
    invert: f32,
    // The size of the target of `average` and `original`.
    size: vec2f,
    style: f32,
    count: f32,
    // The places of | / - \ _ in the atlas, or -1.
    lines: vec4f,
    under: f32,
    // The height of a cell by its width; `cell` is in whole pixels, only for `paint`.
    aspect: f32,
    // By how much a new character must fit better than the one a cell has; 0 where a cell has none to keep.
    margin: f32,
}

@group(0) @binding(0) var<uniform> look: Settings;
// For each character: its six regions, and its ink in the last place but one.
@group(0) @binding(1) var<uniform> glyphs: array<array<vec4f, 2>, 256>;
@group(0) @binding(2) var first: texture_2d<f32>;
@group(0) @binding(3) var second: texture_2d<f32>;
@group(0) @binding(4) var atlas: texture_2d_array<f32>;
// The cells of the drawing before, for `choose`.
@group(0) @binding(5) var before: texture_2d<f32>;

const PER_CELL = vec2i(4, 6);
const SHAPE = 1.0;
const EDGES = 2.0;

@vertex fn cover(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    return vec4f(vec2f(f32((i << 1u) & 2u), f32(i & 2u)) * 2.0 - 1.0, 0.0, 1.0);
}

fn encode(c: vec3f) -> vec3f {
    let v = clamp(c, vec3f(0.0), vec3f(1.0));
    return select(1.055 * pow(v, vec3f(1.0 / 2.4)) - 0.055, v * 12.92, v <= vec3f(0.0031308));
}

// The mean of what the pixel at `p` covers in `first`; between pixels where it covers less than one.
fn mean(p: vec2f) -> vec4f {
    let there = vec2f(textureDimensions(first));
    let part = there / look.size;
    let span = max(part, vec2f(1.0));
    let low = floor(p) * part + (part - span) * 0.5;
    let high = low + span;
    var sum = vec4f(0.0);
    var weight = 0.0;
    for (var y = floor(low.y); y < high.y; y += 1.0) {
        for (var x = floor(low.x); x < high.x; x += 1.0) {
            let at = vec2f(x, y);
            let inside = max(min(high, at + 1.0) - max(low, at), vec2f(0.0));
            var c = textureLoad(first, vec2i(clamp(at, vec2f(0.0), there - 1.0)), 0);
            c = select(c, vec4f(c.rgb * c.a, c.a), look.straight > 0.0);
            sum += c * inside.x * inside.y;
            weight += inside.x * inside.y;
        }
    }
    return sum / weight;
}

@fragment fn average(@builtin(position) p: vec4f) -> @location(0) vec4f {
    return mean(p.xy);
}

@fragment fn original(@builtin(position) p: vec4f) -> @location(0) vec4f {
    let c = mean(p.xy);
    return vec4f(encode(c.rgb + look.ground * (1.0 - c.a)), 1.0);
}

fn light(c: vec3f) -> f32 {
    return dot(c, vec3f(0.2126, 0.7152, 0.0722));
}

fn ground_or(at: vec2i) -> vec3f {
    let c = textureLoad(first, clamp(at, vec2i(0), vec2i(textureDimensions(first)) - 1), 0);
    return c.rgb + look.ground * (1.0 - c.a);
}

// From light to what the eye makes of it (CIE L*), with the settings of the picture.
fn tone(y: f32) -> f32 {
    let l = clamp(y * exp2(look.exposure), 0.0, 1.0);
    let seen = select(1.16 * pow(l, 1.0 / 3.0) - 0.16, l * 9.033, l < 0.008856);
    let steep = select(1.0 / (1.0 - min(look.contrast, 0.98)), 1.0 + look.contrast, look.contrast < 0.0);
    let p = pow(clamp((seen - 0.5) * steep + 0.5, 0.0, 1.0), 1.0 / look.gamma);
    return select(p, 1.0 - p, look.invert > 0.0);
}

// Which way it gets lighter, and how clearly there is an edge: Sobel's direction with Gaussian weights, and a
// difference of Gaussians.
@fragment fn gradient(@builtin(position) p: vec4f) -> @location(0) vec4f {
    let step = vec2f(1.0, look.aspect) / vec2f(PER_CELL);
    let unit = min(step.x, step.y);
    var narrow = vec2f(0.0);
    var wide = vec2f(0.0);
    var slope = vec2f(0.0);
    for (var y = -3; y <= 3; y++) {
        for (var x = -3; x <= 3; x++) {
            let off = vec2f(f32(x), f32(y)) * step / unit;
            let v = tone(light(ground_or(vec2i(p.xy) + vec2i(x, y))));
            let near = exp(-dot(off, off) / 2.0);
            let far = exp(-dot(off, off) / 5.12);
            narrow += vec2f(v, 1.0) * near;
            wide += vec2f(v, 1.0) * far;
            slope += off * v * near;
        }
    }
    return vec4f(slope / narrow.y, narrow.x / narrow.y - wide.x / wide.y, 1.0);
}

// The line that fits the edge through the cell, or -1. `had` is the character it may keep, or -1.
fn line(cell: vec2i, had: i32) -> i32 {
    let step = vec2f(1.0, look.aspect) / vec2f(PER_CELL);
    var votes = vec4f(0.0);
    var height = 0.0;
    // A line that is there stays on less than it takes to appear, so that noise can't make it blink.
    var held = -1;
    if (had >= 0) {
        if (had == i32(look.lines.x)) { held = 0; }
        if (had == i32(look.lines.y)) { held = 1; }
        if (had == i32(look.lines.z) || had == i32(look.under)) { held = 2; }
        if (had == i32(look.lines.w)) { held = 3; }
    }
    for (var y = 0; y < PER_CELL.y; y++) {
        for (var x = 0; x < PER_CELL.x; x++) {
            let at = cell * PER_CELL + vec2i(x, y);
            let here = textureLoad(second, at, 0);
            let strength = length(here.xy);
            if (strength < 0.08) { continue; }
            // Only the ridge of the edge votes, so that its line is one cell wide.
            let across = here.xy / strength;
            let next = vec2i(round(across * min(step.x, step.y) / step * 1.2));
            let last = vec2i(textureDimensions(second)) - 1;
            let back = textureLoad(second, clamp(at - next, vec2i(0), last), 0);
            let ahead = textureLoad(second, clamp(at + next, vec2i(0), last), 0);
            let sides = abs(back.z - ahead.z);
            if (length(back.xy) > strength || length(ahead.xy) >= strength || sides < 0.03) { continue; }
            // 0 is level, 90 upright; the picture's y goes down.
            let angle = degrees(atan2(across.x, across.y));
            let up = (angle + 360.0) % 180.0;
            let slant = degrees(atan2(look.aspect, 1.0));
            let low = slant * 0.45;
            let high = (slant + 90.0) * 0.5;
            if (up < low || up > 180.0 - low) {
                votes.z += 1.0;
                height += f32(y);
            } else if (up < high) {
                votes.y += 1.0;
            } else if (up > 180.0 - high) {
                votes.w += 1.0;
            } else {
                votes.x += 1.0;
            }
        }
    }
    let most = max(max(votes.x, votes.y), max(votes.z, votes.w));
    var way = -1;
    if (held >= 0 && votes[max(held, 0)] >= max(2.0, most - 1.0)) {
        way = held;
    } else if (most >= 3.0) {
        way = 2;
        if (votes.w == most) { way = 3; }
        if (votes.y == most) { way = 1; }
        if (votes.x == most) { way = 0; }
    }
    if (way < 0) { return -1; }
    if (way == 0) { return i32(look.lines.x); }
    if (way == 1) { return i32(look.lines.y); }
    if (way == 3) { return i32(look.lines.w); }
    // How low in the cell the level line is, with some way to go before `-` and `_` change places.
    var low = 3.6;
    if (held == 2) { low = select(4.0, 3.2, had == i32(look.under)); }
    return select(i32(look.lines.z), i32(look.under), look.under >= 0.0 && height / votes.z > low);
}

@fragment fn choose(@builtin(position) p: vec4f) -> @location(0) vec4f {
    let cell = vec2i(p.xy);
    var sum = vec3f(0.0);
    // The six regions, with one more all around.
    var regions: array<f32, 20>;
    for (var y = -1; y <= 3; y++) {
        for (var x = -1; x <= 2; x++) {
            let at = cell * PER_CELL + vec2i(x, y) * 2;
            let c = (ground_or(at) + ground_or(at + vec2i(1, 0)) + ground_or(at + vec2i(0, 1)) + ground_or(at + vec2i(1, 1))) * 0.25;
            regions[(y + 1) * 4 + x + 1] = tone(light(c));
            if (x >= 0 && x < 2 && y >= 0 && y < 3) { sum += c / 6.0; }
        }
    }
    let wanted = tone(light(sum));
    var had = -1;
    if (look.margin > 0.0) { had = i32(round(textureLoad(before, cell, 0).a * 255.0)); }
    var found = -1;
    if (look.style == EDGES) { found = line(cell, had); }
    if (found < 0) {
        var goal: array<f32, 6>;
        for (var i = 0; i < 6; i++) {
            let at = vec2i(i % 2, i / 2);
            let here = regions[(at.y + 1) * 4 + at.x + 1];
            // A region beside a lighter one gets darker, so the character keeps to the light side of an edge.
            var most = 0.001;
            for (var y = 0; y <= 2; y++) {
                for (var x = 0; x <= 2; x++) { most = max(most, regions[(at.y + y) * 4 + at.x + x]); }
            }
            goal[i] = most * pow(here / most, 2.0);
        }
        // Where the cell is flat its ink decides, or the few characters that are as flat would make bands; the more
        // contrast in it, the more the place of the ink.
        let low = min(min(min(goal[0], goal[1]), min(goal[2], goal[3])), min(goal[4], goal[5]));
        let high = max(max(max(goal[0], goal[1]), max(goal[2], goal[3])), max(goal[4], goal[5]));
        let shaped = smoothstep(0.1, 0.4, high - low);
        let upper = vec4f(goal[0], goal[1], goal[2], goal[3]);
        let lower = vec2f(goal[4], goal[5]);
        let middle = (dot(upper, vec4f(1.0)) + dot(lower, vec2f(1.0))) / 6.0;
        var nearest = 1e9;
        var kept = 1e9;
        found = 0;
        for (var i = 0; i < i32(look.count); i++) {
            let a = glyphs[i][0];
            let b = glyphs[i][1];
            var far = abs(b.z - wanted);
            if (look.style == SHAPE) {
                let own = (dot(a, vec4f(1.0)) + dot(b.xy, vec2f(1.0))) / 6.0;
                let above = upper - middle - (a - own);
                let below = lower - middle - (b.xy - own);
                let ink = b.z - mix(wanted, middle, shaped);
                far = 6.0 * ink * ink + shaped * (dot(above, above) + dot(below, below));
            }
            if (i == had) { kept = far; }
            if (far < nearest) {
                nearest = far;
                found = i;
            }
        }
        // Compared as distances in ink, which `far` of Shape is six squares of.
        if (look.style == SHAPE) {
            kept = sqrt(kept / 6.0);
            nearest = sqrt(nearest / 6.0);
        }
        if (had >= 0 && kept <= nearest + look.margin) { found = had; }
    }
    var ink = look.one;
    if (look.has_one == 0.0) {
        // What the ink must be for the cell as a whole to look like the picture, as far as there is such a colour.
        let away = sum * exp2(max(look.exposure, 0.0)) - look.ground;
        let room = select(look.ground / max(-away, vec3f(1e-4)), (1.0 - look.ground) / max(away, vec3f(1e-4)), light(away) >= 0.0);
        ink = look.ground + away * min(1.0 / max(glyphs[found][1].z, 0.05), min(room.x, min(room.y, room.z)));
    }
    return vec4f(encode(ink), f32(found) / 255.0);
}

@fragment fn paint(@builtin(position) p: vec4f) -> @location(0) vec4f {
    let at = vec2i(p.xy);
    let size = vec2i(look.cell);
    let cell = textureLoad(first, at / size, 0);
    let cover = textureLoad(atlas, at % size, i32(round(cell.a * 255.0)), 0).r;
    let ink = select(pow((cell.rgb + 0.055) / 1.055, vec3f(2.4)), cell.rgb / 12.92, cell.rgb <= vec3f(0.04045));
    return vec4f(encode(mix(look.ground, ink, cover)), 1.0);
}

// `paint` without the ground, with straight alpha. Programs mix in sRGB, not in light, so the alpha is not the coverage
// but what gives the same pixel over the ground there. The colour is the ink's, moved at soft edges where the three
// channels would want different alphas.
@fragment fn clear(@builtin(position) p: vec4f) -> @location(0) vec4f {
    let at = vec2i(p.xy);
    let size = vec2i(look.cell);
    let cell = textureLoad(first, at / size, 0);
    let cover = textureLoad(atlas, at % size, i32(round(cell.a * 255.0)), 0).r;
    let ink = select(pow((cell.rgb + 0.055) / 1.055, vec3f(2.4)), cell.rgb / 12.92, cell.rgb <= vec3f(0.04045));
    let under = encode(look.ground);
    let step = cell.rgb - under;
    let seen = encode(mix(look.ground, ink, cover)) - under;
    let part = select(seen / step, vec3f(0.0), abs(step) < vec3f(0.002));
    var alpha = max(max(part.x, part.y), part.z);
    // Ink of the ground's own colour: nothing to tell by.
    if (alpha <= 0.0) { alpha = cover; }
    alpha = ceil(clamp(alpha, 0.0, 1.0) * 255.0 - 0.01) / 255.0;
    if (alpha <= 0.0) { return vec4f(cell.rgb, 0.0); }
    return vec4f(clamp(under + seen / alpha, vec3f(0.0), vec3f(1.0)), alpha);
}
