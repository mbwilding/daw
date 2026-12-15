// Signed samples from the watched cable. Params 1 and 2 hold the curve,
// 3 holds height, distance offset and total length. Params 4..11 are
// post-gain signed peaks, 12 is the fractional bin time, 13 the clip color.
fn amplitude(v: f32) -> f32 {
    return 18.0 * sign(v) * sqrt(min(1.0, abs(v)));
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
    let sample_pos = clamp(1.0 + 30.0 * distance - u_rune.params[12].x, 0.0, 31.0);
    let i = min(i32(sample_pos), 30);
    let first = u_rune.params[4 + i / 4][i % 4];
    let last = u_rune.params[4 + (i + 1) / 4][(i + 1) % 4];
    let start = amplitude(first);
    let end = amplitude(last);
    let wave = mix(start, end, sample_pos - f32(i));
    let width = min(5.0, 1.0 + abs(end - start) * 15.5 / total);
    let y = side / px;
    let edge = 1.0 - smoothstep(width - 0.7, width + 0.7, abs(y - wave));
    let fill = 1.0 - smoothstep(0.0, 1.0, abs(y - wave * 0.5) - abs(wave) * 0.5);
    let alpha = max(edge, 0.4 * fill) * color.a;
    // Color only the segment containing a full-scale peak as it moves.
    let ink = select(color.rgb, u_rune.params[13].rgb, max(abs(first), abs(last)) >= 1.0);
    return vec4<f32>(ink * alpha, alpha);
}
