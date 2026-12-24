// Every pass covers its target with one triangle. In order: `average` shrinks the picture, step by step, and then to
// 4 x 6 samples for each cell, or one for each dot or block; `gradient` finds the edges in those, `detail` how much of a
// dot is lit; `choose` picks a character and a colour for each cell; `paint` draws them. `original` is the picture itself.
// With effects `finish` takes the place of `paint`, after `shed` and `blur` made the light for the glow.

struct Settings {
    grid: vec2f,
    cell: vec2f,
    // 0 for the picture's colours, 1 for one, 2 for a scale, 3 for the nearest, and how many of `colours` there are.
    ink: f32,
    colour_count: f32,
    dithering: f32,
    // By how much a new character must fit better than the one a cell has; 0 where a cell has none to keep.
    margin: f32,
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
    // For `finish`: pixels of the drawing for each of the target. For `blur`: how far and which way, in its own pixels.
    span: vec2f,
    glow: f32,
    scanlines: f32,
    grain: f32,
    shift: f32,
    // Another one for each picture, so that the grain of a video moves.
    frame: f32,
    colours: array<vec4f, 16>,
}

@group(0) @binding(0) var<uniform> look: Settings;
// For each character: its six regions, and its ink in the last place but one.
@group(0) @binding(1) var<uniform> glyphs: array<array<vec4f, 2>, 256>;
@group(0) @binding(2) var first: texture_2d<f32>;
@group(0) @binding(3) var second: texture_2d<f32>;
@group(0) @binding(4) var atlas: texture_2d_array<f32>;
// The cells of the drawing before, for `choose`.
@group(0) @binding(5) var before: texture_2d<f32>;
@group(0) @binding(6) var noise: texture_2d<f32>;
@group(0) @binding(7) var between: sampler;

const PER_CELL = vec2i(4, 6);
const SHAPE = 1.0;
const EDGES = 2.0;
const DOTS = 3.0;
const BLOCKS = 4.0;
// Characters whose inks are nearer than this look alike in weight: a flat part mixes them, or each would make a band.
const ALIKE = 0.07;
// How much worse it is where the ground shows and shouldn't than where an edge is soft.
const HOLE = 60.0;
// Scanlines in the height of a picture, about, and grains along its longer side.
const LINES = 130.0;
const GRAINS = 1100.0;
// How far red and blue go at the edges: in widths of a cell, but at least a part of the picture's longer side.
const SHIFT = 0.5;
const LEAST_SHIFT = 0.004;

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

// When the next step up is taken in this place, between 0 and 1. It never changes, so that video holds still.
fn turn(at: vec2i) -> f32 {
    return (textureLoad(noise, at & vec2i(63), 0).r * 255.0 + 0.5) / 256.0;
}

// How much of a dot is lit, with the difference to what is around it made larger; and how light it is around.
@fragment fn detail(@builtin(position) p: vec4f) -> @location(0) vec4f {
    let here = tone(light(ground_or(vec2i(p.xy))));
    var sum = vec2f(0.0);
    for (var y = -4; y <= 4; y++) {
        for (var x = -4; x <= 4; x++) {
            let weight = exp(-f32(x * x + y * y) / 8.0);
            sum += vec2f(tone(light(ground_or(vec2i(p.xy) + vec2i(x, y) * 2))), 1.0) * weight;
        }
    }
    let around = sum.x / sum.y;
    let more = mix(2.0, 0.8, look.dithering);
    return vec4f(here + (here - around) * more, around, 0.0, 1.0);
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

// Oklab, where equal steps look equal.
fn oklab(c: vec3f) -> vec3f {
    let lms = pow(max(mat3x3f(0.4122214708, 0.2119034982, 0.0883024619, 0.5363325363, 0.6806995451, 0.2817188376,
        0.0514459929, 0.1073969566, 0.6299787005) * c, vec3f(0.0)), vec3f(1.0 / 3.0));
    return mat3x3f(0.2104542553, 1.9779984951, 0.0259040371, 0.7936177850, -2.4285922050, 0.7827717662,
        -0.0040720468, 0.4505937099, -0.8086757660) * lms;
}

fn from_oklab(c: vec3f) -> vec3f {
    let lms = mat3x3f(1.0, 1.0, 1.0, 0.3963377774, -0.1055613458, -0.0894841775,
        0.2158037573, -0.0638541728, -1.2914855480) * c;
    return mat3x3f(4.0767416621, -1.2684380046, -0.0041960863, -3.3077115913, 2.6097574011, -0.7034186147,
        0.2309699292, -0.3413193965, 1.7076147010) * (lms * lms * lms);
}

// The colour for the picture's `c`, which is as light as `seen`.
fn coloured(c: vec3f, seen: f32, cell: vec2i) -> vec3f {
    let last = i32(look.colour_count) - 1;
    if (look.ink == 1.0) { return look.colours[0].rgb; }
    if (look.ink == 2.0) {
        let place = clamp(seen, 0.0, 1.0) * f32(last);
        let low = i32(place);
        return from_oklab(mix(oklab(look.colours[low].rgb), oklab(look.colours[min(low + 1, last)].rgb), fract(place)));
    }
    if (look.ink == 3.0) {
        let goal = oklab(c);
        let had = oklab(linear(textureLoad(before, cell, 0).rgb));
        let threshold = mix(0.5, turn(cell + vec2i(23, 41)), look.dithering);
        let chosen = nearest(goal, threshold);
        // The colour the cell has stays as long as it would still be chosen a little nearer to it.
        if (look.margin > 0.0) {
            let away = had - goal;
            let kept = nearest(goal + away * min(1.0, 0.03 / max(length(away), 1e-4)), threshold);
            if (distance(oklab(kept), had) < 0.01) { return kept; }
        }
        return chosen;
    }
    return c;
}

// Of the two colours whose mix comes nearest to `goal`, one: the nearer more often.
fn nearest(goal: vec3f, threshold: f32) -> vec3f {
    var labs: array<vec3f, 16>;
    for (var i = 0; i < i32(look.colour_count); i++) { labs[i] = oklab(look.colours[i].rgb); }
    var least = 1e9;
    var found = vec3f(0.0);
    for (var i = 0; i < i32(look.colour_count); i++) {
        let a = labs[i];
        for (var j = i; j < i32(look.colour_count); j++) {
            let step = labs[j] - a;
            let long = dot(step, step);
            let part = clamp(dot(goal - a, step) / max(long, 1e-6), 0.0, 1.0);
            let off = goal - a - step * part;
            // Two that are far apart make a coarse mix, and more so two hues: red and cyan never look grey.
            let coarse = long + 0.5 * dot(step.yz, step.yz);
            let far = dot(off, off) + coarse * part * (1.0 - part) * mix(1.0, 0.5, look.dithering);
            if (far < least) {
                least = far;
                found = select(look.colours[i].rgb, look.colours[j].rgb, part > threshold);
            }
        }
    }
    return found;
}

fn linear(c: vec3f) -> vec3f {
    return select(pow((c + 0.055) / 1.055, vec3f(2.4)), c / 12.92, c <= vec3f(0.04045));
}

// What the ink must be for a cell that is `cover` ink to look like the picture's `c`, as far as there is such a colour.
fn stretched(c: vec3f, cover: f32) -> vec3f {
    let away = c * exp2(max(look.exposure, 0.0)) - look.ground;
    let room = select(look.ground / max(-away, vec3f(1e-4)), (1.0 - look.ground) / max(away, vec3f(1e-4)), light(away) >= 0.0);
    return look.ground + away * min(1.0 / max(cover, 0.05), min(room.x, min(room.y, room.z)));
}

// How bright the picture is there, whether or not that is inverted.
fn seen(tone: f32) -> f32 {
    return select(tone, 1.0 - tone, look.invert > 0.0);
}

fn dots(cell: vec2i, had: i32) -> vec4f {
    var bits = 0;
    var lit = vec4f(0.0);
    var all = vec4f(0.0);
    for (var i = 0; i < 8; i++) {
        // Braille counts down the columns, but the last row came later.
        let at = cell * vec2i(2, 4) + select(vec2i(i / 3, i % 3), vec2i(i - 6, 3), i >= 6);
        let value = textureLoad(second, at, 0);
        // Where it is dark all around a dot takes more light, and where it is light a hole takes more shade: the grain of a
        // plain wall would throw lone specks into it.
        let lone = 0.4 * (1.0 - smoothstep(0.1, 0.26, value.g)) - 0.15 * smoothstep(0.76, 0.9, value.g);
        var threshold = mix(0.5, clamp(0.1 + 0.87 * turn(at), 0.14, 0.93) + lone, look.dithering);
        // Each dot stays as it is for a while, whatever the others do.
        if (had >= 0) { threshold += select(1.0, -1.0, ((had >> u32(i)) & 1) == 1) * look.margin * 2.5; }
        let c = vec4f(ground_or(at), 1.0);
        all += c;
        if (value.r > threshold) {
            bits |= 1 << u32(i);
            lit += c;
        }
    }
    if (bits == 0) { lit = all; }
    // How many dots there are says how light it is; their colour only says which.
    let c = lit.rgb / lit.a;
    let lightness = tone(light(c));
    return vec4f(encode(coloured(stretched(c, lightness), seen(lightness), cell)), f32(bits) / 255.0);
}

fn blocks(cell: vec2i, had: i32) -> vec4f {
    var goal: vec4f;
    var colours: array<vec3f, 4>;
    // How wrong the ground would look in each quarter, squared: a hole in the picture is worse than a blurred edge.
    var hole = vec4f(0.0);
    var all = vec3f(0.0);
    for (var i = 0; i < 4; i++) {
        let at = cell * 2 + vec2i(i % 2, i / 2);
        goal[i] = clamp(textureLoad(second, at, 0).r, 0.0, 1.0);
        colours[i] = ground_or(at);
        all += colours[i] * 0.25;
        if (look.ink != 1.0) {
            var c = shown(colours[i]);
            if (look.ink == 2.0) { c = encode(coloured(colours[i], seen(tone(light(colours[i]))), cell)); }
            let off = c - encode(look.ground);
            hole[i] = dot(off, off) / 3.0 * HOLE * look.dithering;
        }
    }
    let mean = dot(goal, vec4f(0.25));
    let uneven = max(dot(goal, goal) * 0.25 - mean * mean, 0.0);
    // How full an even cell is. With one colour that alone says how light it is; other inks say so themselves, and want
    // a cell full enough to show them.
    var full = mean;
    if (look.ink != 1.0) { full = tone(light(all)); }
    let clean = smoothstep(0.0, 0.04, min(full, 1.0 - full));
    if (look.ink == 0.0) {
        let away = shown(all) - encode(look.ground);
        let reach = select(away / max(1.0 - encode(look.ground), vec3f(0.01)), -away / max(encode(look.ground), vec3f(0.01)), look.invert > 0.0);
        full = max(max(reach.x, reach.y), max(reach.z, 0.0)) + 0.25 * clean;
    } else if (look.ink > 1.0) {
        full *= 3.0;
    }
    full = clamp(full + (turn(cell) - 0.5) * 0.25 * look.dithering * clean, 0.0, 1.0);
    var nearest = 1e9;
    var kept = 1e9;
    var found = 0;
    for (var i = 0; i < i32(look.count); i++) {
        let glyph = glyphs[i][0];
        let off = goal - glyph;
        var far = sqrt((dot(off, off) + dot(hole, 1.0 - glyph)) * 0.25);
        if (i == 0 || i >= 15) {
            far = sqrt(uneven + (glyph.x - full) * (glyph.x - full));
            // Without dithering each quarter is on or off.
            if (look.dithering == 0.0) { far = select(sqrt(dot(off, off) * 0.25), 1e8, i > 15); }
        }
        if (i == had) { kept = far; }
        if (far < nearest) {
            nearest = far;
            found = i;
        }
    }
    if (had >= 0 && kept <= nearest + look.margin) { found = had; }
    var sum = vec4f(0.0);
    for (var i = 0; i < 4; i++) { sum += vec4f(colours[i], 1.0) * select(1.0, glyphs[found][0][i], found > 0); }
    let c = sum.rgb / sum.a;
    // A grey gets the colour that looks like the picture's once it is mixed with the ground, as far as there is one.
    let under = encode(look.ground);
    let away = shown(c) - under;
    let room = select(under / max(-away, vec3f(1e-4)), (1.0 - under) / max(away, vec3f(1e-4)), away >= vec3f(0.0));
    let cover = select(1.0, glyphs[found][1].z, found > 15);
    var ink = shown(c);
    // Palettes have the colour that is wanted, not one to be mixed.
    if (look.ink == 0.0) { ink = under + away * min(1.0 / cover, min(room.x, min(room.y, room.z))); }
    return vec4f(encode(coloured(linear(ink), seen(tone(light(c))), cell)), f32(found) / 255.0);
}

// The picture's colour as it should look, in sRGB.
fn shown(c: vec3f) -> vec3f {
    return encode(c * exp2(max(look.exposure, 0.0)));
}

@fragment fn choose(@builtin(position) p: vec4f) -> @location(0) vec4f {
    let cell = vec2i(p.xy);
    var had = -1;
    if (look.margin > 0.0) { had = i32(round(textureLoad(before, cell, 0).a * 255.0)); }
    if (look.style == DOTS) { return dots(cell, had); }
    if (look.style == BLOCKS) { return blocks(cell, had); }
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
        // In a flat part cells ask for a little more or less ink than they should have, at least as much as it takes to
        // reach the characters on both sides, so that these mix the more evenly the farther it is between them.
        var less = 0.0;
        var more = 1.0;
        for (var i = 0; i < i32(look.count); i++) {
            let ink = glyphs[i][1].z;
            if (ink <= wanted) { less = max(less, ink); } else { more = min(more, ink); }
        }
        let gap = more - less;
        // Nothing is thrown into what is as good as empty or full.
        let clean = smoothstep(0.0, 0.04, min(wanted, 1.0 - wanted));
        let soft = look.dithering * (1.0 - shaped) * clean;
        let goal_ink = clamp(wanted + (turn(cell) - 0.5) * max(gap, ALIKE) * soft, min(less, wanted - ALIKE / 2.0), max(more, wanted + ALIKE / 2.0));
        var nearest = 1e9;
        var kept = 1e9;
        found = 0;
        for (var i = 0; i < i32(look.count); i++) {
            let a = glyphs[i][0];
            let b = glyphs[i][1];
            var far = abs(b.z - goal_ink);
            if (look.style == SHAPE) {
                let own = (dot(a, vec4f(1.0)) + dot(b.xy, vec2f(1.0))) / 6.0;
                let above = upper - middle - (a - own);
                let below = lower - middle - (b.xy - own);
                let ink = b.z - mix(goal_ink, middle, shaped);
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
    let ink = coloured(stretched(sum, glyphs[found][1].z), seen(wanted), cell);
    return vec4f(encode(ink), f32(found) / 255.0);
}

// What a cell of this ink shows where `cover` of a pixel is covered. The greys of blocks are mixed as the eye sees them,
// or the first would be a big step from nothing.
fn laid(ink: vec3f, cover: f32) -> vec3f {
    if (look.style == BLOCKS) { return mix(encode(look.ground), ink, cover); }
    return encode(mix(look.ground, linear(ink), cover));
}

@fragment fn paint(@builtin(position) p: vec4f) -> @location(0) vec4f {
    let at = vec2i(p.xy);
    let size = vec2i(look.cell);
    let cell = textureLoad(first, at / size, 0);
    let cover = textureLoad(atlas, at % size, i32(round(cell.a * 255.0)), 0).r;
    return vec4f(laid(cell.rgb, cover), 1.0);
}

// The effects. Every length in them goes by the cell or the picture, so that a drawing of any size looks the same.

// The light of the drawing around `middle`, which is in pixels, over so many of them. As `paint` has it.
fn drawn(middle: vec2f, span: vec2f) -> vec3f {
    let size = vec2i(look.cell);
    let last = vec2f(vec2i(textureDimensions(first)) * size - 1);
    let low = middle - span * 0.5;
    let high = low + span;
    var sum = vec3f(0.0);
    var weight = 0.0;
    for (var y = floor(low.y); y < high.y; y += 1.0) {
        for (var x = floor(low.x); x < high.x; x += 1.0) {
            let inside = max(min(high, vec2f(x, y) + 1.0) - max(low, vec2f(x, y)), vec2f(0.0));
            let at = vec2i(clamp(vec2f(x, y), vec2f(0.0), last));
            let cell = textureLoad(first, at / size, 0);
            let cover = textureLoad(atlas, at % size, i32(round(cell.a * 255.0)), 0).r;
            sum += linear(laid(cell.rgb, cover)) * inside.x * inside.y;
            weight += inside.x * inside.y;
        }
    }
    return sum / weight;
}

// By how much the drawing is lighter than its ground, or darker: what the glow is made of. Dim characters shed next to
// nothing, or a dark picture would lie in fog.
@fragment fn shed(@builtin(position) p: vec4f) -> @location(0) vec4f {
    let part = vec2f(textureDimensions(first)) * look.cell / look.size;
    let away = drawn(p.xy * part, max(part, vec2f(1.0))) - look.ground;
    let strong = max(abs(away.r), max(abs(away.g), abs(away.b)));
    return vec4f(away * strong / (strong + 0.2), 1.0);
}

@fragment fn blur(@builtin(position) p: vec4f) -> @location(0) vec4f {
    let reach = max(look.span.x, look.span.y);
    let way = vec2i(sign(look.span));
    let there = vec2i(textureDimensions(first));
    let far = i32(ceil(reach * 3.0));
    var sum = vec3f(0.0);
    var weight = 0.0;
    for (var i = -far; i <= far; i++) {
        let near = exp(-f32(i * i) / (2.0 * reach * reach));
        let at = vec2i(p.xy) + way * i;
        weight += near;
        // There is no light beyond the picture.
        if (all(at >= vec2i(0)) && all(at < there)) { sum += textureLoad(first, at, 0).rgb * near; }
    }
    return vec4f(sum / weight, 1.0);
}

// Between the pixels of a small texture by a cubic B-spline: with straight lines between them they would show.
fn smoothed(image: texture_2d<f32>, place: vec2f) -> vec3f {
    let size = vec2f(textureDimensions(image));
    let at = place * size - 0.5;
    let f = fract(at);
    let g = 1.0 - f;
    let a = g * g * g / 6.0;
    let b = (4.0 - 6.0 * f * f + 3.0 * f * f * f) / 6.0;
    let d = f * f * f / 6.0;
    let c = 1.0 - a - b - d;
    // Two of the four at once, by the place between them.
    let low = (floor(at) - 0.5 + b / (a + b)) / size;
    let high = (floor(at) + 1.5 + d / (c + d)) / size;
    let part = a + b;
    let upper = mix(textureSampleLevel(image, between, vec2f(high.x, low.y), 0.0), textureSampleLevel(image, between, low, 0.0), part.x);
    let lower = mix(textureSampleLevel(image, between, high, 0.0), textureSampleLevel(image, between, vec2f(low.x, high.y), 0.0), part.x);
    return mix(lower, upper, part.y).rgb;
}

fn chance(at: vec2i, frame: u32) -> f32 {
    // PCG, by Jarzynski and Olano.
    var v = vec3u(vec2u(at), frame) * 1664525u + 1013904223u;
    v.x += v.y * v.z;
    v.y += v.z * v.x;
    v.z += v.x * v.y;
    v = v ^ (v >> vec3u(16u));
    v.x += v.y * v.z;
    return f32(v.x >> 8u) / 16777216.0;
}

// Soft grains, one for each whole step of `at`, around 0.
fn grains(at: vec2f, frame: u32) -> f32 {
    let f = fract(at);
    let g = 1.0 - f;
    let b = (4.0 - 6.0 * f * f + 3.0 * f * f * f) / 6.0;
    let c = (4.0 - 6.0 * g * g + 3.0 * g * g * g) / 6.0;
    let across = vec4f(g.x * g.x * g.x / 6.0, b.x, c.x, f.x * f.x * f.x / 6.0);
    let down = vec4f(g.y * g.y * g.y / 6.0, b.y, c.y, f.y * f.y * f.y / 6.0);
    var sum = 0.0;
    for (var y = 0; y < 4; y++) {
        for (var x = 0; x < 4; x++) {
            sum += (chance(vec2i(floor(at)) + vec2i(x, y), frame) - 0.5) * across[x] * down[y];
        }
    }
    return sum;
}

// For colours that have no red or no blue: some of their strength counts as both, or nothing would be seen to shift.
fn greyed(c: vec3f) -> vec3f {
    return mix(c, vec3f(max(c.r, max(c.g, c.b))), 0.5);
}

@fragment fn finish(@builtin(position) p: vec4f) -> @location(0) vec4f {
    let cells = vec2f(textureDimensions(first));
    let whole = cells * look.cell;
    let at = p.xy * look.span;
    let span = max(look.span, vec2f(1.0));
    let place = at / whole;
    let long = max(whole.x, whole.y);
    var c = drawn(at, span);

    if (look.shift > 0.0) {
        let away = (place * 2.0 - 1.0) * look.shift * max(look.cell.x * SHIFT, long * LEAST_SHIFT);
        let here = greyed(c);
        c.r += greyed(drawn(at - away, span)).r - here.r;
        c.b += greyed(drawn(at + away, span)).b - here.b;
        c = max(c, vec3f(0.0));
    }

    var lines = 1.0;
    if (look.scanlines > 0.0) {
        // Always whole lines in a cell: others would beat with the rows of characters.
        let count = max(round(LINES / cells.y), 1.0);
        let pitch = look.cell.y / look.span.y / count;
        let half = 3.14159265 / pitch;
        // What a pixel covers of the wave, and none of it where it has too few pixels.
        let seen = sin(half) / half * smoothstep(2.4, 4.0, pitch);
        let wave = -cos(6.2831853 * at.y / look.cell.y * count) * seen;
        // A bright line of a tube is wider.
        lines = 1.0 + wave * look.scanlines * mix(0.9, 0.5, light(c));
    }
    c *= lines;

    var around = vec3f(0.0);
    if (look.glow > 0.0 || look.grain > 0.0) { around = smoothed(second, place); }
    if (look.glow > 0.0) {
        let glow = (around * 1.1 + smoothed(before, place) * 0.8) * look.glow;
        let lit = max(glow, vec3f(0.0)) * mix(lines, 1.0, 0.5);
        c += lit * max(1.0 - c, vec3f(0.0));
        c *= 1.0 + min(glow, vec3f(0.0)) / max(look.ground, vec3f(0.01)) * 0.5;
    }

    var v = encode(c);
    if (look.grain > 0.0) {
        // Pixels for a grain. Several grains in one pixel are paler, but not as much as they would be: they must show.
        let size = long / GRAINS / max(look.span.x, look.span.y);
        let tone = light(v);
        let near = light(encode(look.ground + around));
        let middle = mix(tone * (1.0 - tone), near * (1.0 - near), 0.5) * 4.0;
        let grain = grains(at / long * GRAINS, u32(look.frame)) * sqrt(min(size, 1.0));
        v += grain * look.grain * mix(0.25, 1.1, middle);
    }
    // Wide soft light has fewer steps than a screen shows as bands.
    v += (turn(vec2i(p.xy)) - 0.5) / 255.0;
    return vec4f(clamp(v, vec3f(0.0), vec3f(1.0)), 1.0);
}

// `paint` without the ground, with straight alpha. Programs mix in sRGB, not in light, so the alpha is not the coverage
// but what gives the same pixel over the ground there. The colour is the ink's, moved at soft edges where the three
// channels would want different alphas.
@fragment fn clear(@builtin(position) p: vec4f) -> @location(0) vec4f {
    let at = vec2i(p.xy);
    let size = vec2i(look.cell);
    let cell = textureLoad(first, at / size, 0);
    let cover = textureLoad(atlas, at % size, i32(round(cell.a * 255.0)), 0).r;
    let under = encode(look.ground);
    let step = cell.rgb - under;
    let seen = laid(cell.rgb, cover) - under;
    let part = select(seen / step, vec3f(0.0), abs(step) < vec3f(0.002));
    var alpha = max(max(part.x, part.y), part.z);
    // Ink of the ground's own colour: nothing to tell by.
    if (alpha <= 0.0) { alpha = cover; }
    alpha = ceil(clamp(alpha, 0.0, 1.0) * 255.0 - 0.01) / 255.0;
    if (alpha <= 0.0) { return vec4f(cell.rgb, 0.0); }
    return vec4f(clamp(under + seen / alpha, vec3f(0.0), vec3f(1.0)), alpha);
}
