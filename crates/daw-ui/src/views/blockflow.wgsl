// Sound running along a cable between two blocks: dots moving from its start to its end.
// params[0]: the cable's colour. params[1]: its start and first handle, params[2]: its second
// handle and end, in pixels of the element.

fn bez(a: vec2<f32>, b: vec2<f32>, c: vec2<f32>, d: vec2<f32>, t: f32) -> vec2<f32> {
    let u = 1.0 - t;
    return a * (u * u * u) + b * (3.0 * u * u * t) + c * (3.0 * u * t * t) + d * (t * t * t);
}

@fragment
fn fs_main(in: RuneShaderIn) -> @location(0) vec4<f32> {
    let size = max(u_rune.size, vec2<f32>(1.0));
    let colour = u_rune.params[0];
    let a = u_rune.params[1].xy;
    let b = u_rune.params[1].zw;
    let c = u_rune.params[2].xy;
    let d = u_rune.params[2].zw;
    let p = in.uv * size;
    let steps = 40;
    var best = 1e9;
    var at = 0.0;
    var run = 0.0;
    var prev = a;
    for (var i = 1; i <= steps; i = i + 1) {
        let q = bez(a, b, c, d, f32(i) / f32(steps));
        let seg = q - prev;
        let len = max(length(seg), 1e-3);
        let t = clamp(dot(p - prev, seg) / (len * len), 0.0, 1.0);
        let gap = length(p - prev - seg * t);
        if (gap < best) {
            best = gap;
            at = run + len * t;
        }
        run = run + len;
        prev = q;
    }
    let spacing = 26.0;
    let k = fract(at / spacing - u_rune.time * 2.2);
    let near = min(k, 1.0 - k) * spacing;
    let blob = 1.0 - smoothstep(1.8, 3.4, length(vec2<f32>(near, best)));
    let glow = exp(-best * best / 10.0) * 0.35;
    let fade = smoothstep(0.0, 10.0, at) * smoothstep(run, run - 10.0, at);
    return vec4<f32>(colour.rgb, clamp(max(blob, glow) * fade, 0.0, 1.0) * colour.a);
}
