// Signed samples from the watched cable. Params 1 and 2 hold the curve,
// 3 holds height, distance offset and total length. Params 4..11 are
// post-gain signed peaks, 12 is the fractional bin time and clip hold,
// 13 is the theme clip color.
fn sample_peak(i: i32) -> f32 {
    return u_rune.params[4 + i / 4][i % 4];
}

fn amplitude(v: f32) -> f32 {
    return sign(v) * sqrt(min(1.0, abs(v)));
}

fn bez(a: vec2<f32>, b: vec2<f32>, c: vec2<f32>, d: vec2<f32>, t: f32) -> vec2<f32> {
    let u = 1.0 - t;
    return a * (u * u * u) + b * (3.0 * u * u * t) + c * (3.0 * u * t * t) + d * (t * t * t);
}

@fragment
fn fs_main(in: RuneShaderIn) -> @location(0) vec4<f32> {
    let size = max(u_rune.size, vec2<f32>(1.0));
    let color = u_rune.params[0];
    let a = u_rune.params[1].xy * size;
    let b = u_rune.params[1].zw * size;
    let c = u_rune.params[2].xy * size;
    let d = u_rune.params[2].zw * size;
    let px = size.y / max(u_rune.params[3].x, 1.0);
    let p = in.uv * size;
    // Straight vertical cables only need a single projection.
    let steps = select(16, 1, abs(d.x - a.x) < 0.01);
    var best = 1e9;
    var at = 0.0;
    var side = 0.0;
    var run = 0.0;
    var prev = a;
    for (var i = 1; i <= steps; i = i + 1) {
        let q = bez(a, b, c, d, f32(i) / f32(steps));
        let seg = q - prev;
        let len = max(length(seg), 1e-3);
        let t = clamp(dot(p - prev, seg) / (len * len), 0.0, 1.0);
        let delta = p - prev - seg * t;
        let gap = dot(delta, delta);
        if (gap < best) {
            best = gap;
            at = run + len * t;
            side = dot(delta, vec2<f32>(seg.y, -seg.x)) / len;
        }
        run = run + len;
        prev = q;
    }
    if (at <= 0.0 || at >= run) { return vec4<f32>(0.0); }
    let total = max(1.0, u_rune.params[3].z);
    let distance = (at / px + u_rune.params[3].y) / total;
    // Keep at least three logical pixels per bin on short runs. Longer
    // paths show the complete history, with one phase through every bend.
    let bins = clamp(total / 3.0, 1.0, 30.0);
    let stride = total / bins;
    let sample_pos = clamp(1.0 + bins * distance - u_rune.params[12].x, 0.0, 31.0);
    let i = min(i32(sample_pos), 30);
    let scale = clamp(total * 0.48, 8.0, 18.0);
    let y = side / px;
    let aa = 0.65 / px;
    let radius = 0.8;
    // Distance to the actual trace, including the adjoining line caps.
    // Vertical jumps stay continuous without broadening gentle slopes.
    let first = max(0, i - 1);
    let last = min(30, i + 1);
    var v = sample_peak(first);
    var h = scale * amplitude(v);
    var trace = 1e6;
    var fill = 0.0;
    var clipped = 0.0;
    for (var j = first; j <= last; j = j + 1) {
        let next = sample_peak(j + 1);
        let k = scale * amplitude(next);
        let relative = vec2<f32>((sample_pos - f32(j)) * stride, y - h);
        let segment = vec2<f32>(stride, k - h);
        let t = clamp(dot(relative, segment) / dot(segment, segment), 0.0, 1.0);
        let delta = relative - segment * t;
        let gap = dot(delta, delta);
        trace = min(trace, gap);
        if (max(abs(v), abs(next)) >= 1.0) {
            clipped = max(clipped, 1.0 - smoothstep(radius, radius + aa, sqrt(gap)));
        }
        if (j == i) {
            let wave = mix(h, k, sample_pos - f32(i));
            let slope = (k - h) / stride;
            let span = aa * sqrt(1.0 + slope * slope);
            let edge = abs(y - wave * 0.5) - abs(wave) * 0.5;
            fill = 1.0 - smoothstep(-span, span, edge);
        }
        v = next;
        h = k;
    }
    let edge = 1.0 - smoothstep(radius - aa, radius + aa, sqrt(trace));
    let alpha = max(edge, 0.38 * fill) * color.a;
    let warning = max(clipped, 0.65 * u_rune.params[12].y);
    let ink = mix(color.rgb, u_rune.params[13].rgb, warning);
    return vec4<f32>(ink * alpha, alpha);
}
