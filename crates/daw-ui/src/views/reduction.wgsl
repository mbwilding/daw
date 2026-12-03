const POINTS: i32 = 64;

fn level(i: i32) -> f32 {
    return rune_param(u32(clamp(i, 0, POINTS - 1)));
}

fn curve(t: f32) -> f32 {
    let i = i32(floor(t));
    let f = t - floor(t);
    return clamp(mix(level(i), level(i + 1), f), 0.0, 1.0);
}

@fragment
fn fs_main(in: RuneShaderIn) -> @location(0) vec4<f32> {
    let size = max(u_rune.size, vec2<f32>(1.0));
    let span = f32(POINTS - 1);
    let t = clamp(in.uv.x, 0.0, 1.0) * span;
    let depth = curve(t);
    let dt = 1.0 / size.x * span;
    let slope = (curve(t + dt) - curve(t - dt)) * size.y * 0.5;
    let gap = (depth - in.uv.y) * size.y / sqrt(1.0 + slope * slope);
    let amber = vec3<f32>(1.0, 0.70, 0.28);
    var a = 0.0;
    if (gap > 0.0 && depth > 0.002) {
        a = 0.22 * smoothstep(0.0, 0.03, depth);
    }
    let line = exp(-gap * gap / 1.2) * smoothstep(0.0, 0.02, depth);
    a = clamp(a + line * 0.9, 0.0, 1.0);
    return rune_from_srgb(vec4<f32>(mix(amber, vec3<f32>(1.0, 0.86, 0.6), line), a));
}
