const POINTS: i32 = 64;

fn level(i: i32) -> f32 {
    return rune_param(u32(clamp(i, 0, POINTS - 1)));
}

fn curve(t: f32) -> f32 {
    let i = i32(floor(t));
    let f = t - floor(t);
    let p0 = level(i - 1);
    let p1 = level(i);
    let p2 = level(i + 1);
    let p3 = level(i + 2);
    let a = -0.5 * p0 + 1.5 * p1 - 1.5 * p2 + 0.5 * p3;
    let b = p0 - 2.5 * p1 + 2.0 * p2 - 0.5 * p3;
    let c = -0.5 * p0 + 0.5 * p2;
    return clamp(((a * f + b) * f + c) * f + p1, 0.0, 1.0);
}

@fragment
fn fs_main(in: RuneShaderIn) -> @location(0) vec4<f32> {
    let size = max(u_rune.size, vec2<f32>(1.0));
    let span = f32(POINTS - 1);
    let t = clamp(in.uv.x, 0.0, 1.0) * span;
    let top = curve(t);
    let dt = 1.0 / size.x * span;
    let slope = (curve(t + dt) - curve(t - dt)) * size.y * 0.5;
    let up = 1.0 - in.uv.y;
    let gap = (top - up) * size.y / sqrt(1.0 + slope * slope);

    let low = vec3<f32>(0.42, 0.50, 1.00);
    let high = vec3<f32>(0.36, 0.92, 1.00);
    let hue = mix(low, high, smoothstep(0.1, 0.9, in.uv.x));

    var rgb = vec3<f32>(0.0);
    var a = 0.0;
    if (gap > 0.0 && top > 0.002) {
        let depth = clamp(up / max(top, 1e-3), 0.0, 1.0);
        let body = mix(0.03, 0.30, pow(depth, 2.2)) * smoothstep(0.0, 0.04, top);
        rgb = hue;
        a = body;
    }
    let line = exp(-abs(gap) * abs(gap) / 1.4) * smoothstep(0.0, 0.03, top);
    let glow = exp(-abs(gap) / 7.0) * 0.22 * smoothstep(0.0, 0.05, top);
    let edge = mix(hue, vec3<f32>(1.0), 0.55);
    let lit = max(line * 0.6, glow);
    rgb = mix(rgb, edge, lit / max(lit + a, 1e-4));
    a = clamp(a + lit, 0.0, 1.0);
    return rune_from_srgb(vec4<f32>(rgb, a));
}
