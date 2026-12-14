// Each tile carries eight stereo min/max pairs and eight pairs of low/high energy fractions.
@fragment
fn fs_main(in: RuneShaderIn) -> @location(0) vec4<f32> {
    let right = !MONO && in.uv.y >= 0.5;
    // Preserve narrow peaks even when a pixel covers several history columns.
    let half_pixel = 4.0 / max(u_rune.size.x, 1.0);
    let first = u32(max(0.0, in.uv.x * 8.0 - half_pixel + 0.001));
    let last = min(7u, u32(in.uv.x * 8.0 + half_pixel - 0.001));
    var tint = vec2<f32>(0.0);
    var low = 0.0;
    var high = 0.0;
    for (var i = first; i <= last; i++) {
        let slot = i * 4u + select(0u, 2u, right);
        if max(-rune_param(slot), rune_param(slot + 1u)) >= max(-low, high) {
            tint = vec2<f32>(rune_param(slot + 32u), rune_param(slot + 33u));
        }
        low = min(low, rune_param(slot));
        high = max(high, rune_param(slot + 1u));
    }
    let height = max(u_rune.size.y, 1.0);
    let y = (select(select(0.25, 0.75, right), 0.5, MONO) - in.uv.y) * height;
    let scale = height * select(0.22, 0.44, MONO);
    let dist = max(y - min(high, 1.0) * scale, max(low, -1.0) * scale - y);
    let wave = 1.0 - smoothstep(0.0, 1.0, dist);
    let axis = 1.0 - smoothstep(0.0, 1.0, abs(y));
    var hue = select(vec3<f32>(0.23, 0.88, 0.95), vec3<f32>(0.55, 0.52, 1.0), right);
    if tint.x >= 0.0 {
        hue = tint.x * vec3<f32>(1.0, 0.61, 0.26)
            + max(0.0, 1.0 - tint.x - tint.y) * vec3<f32>(0.14, 0.89, 0.85)
            + tint.y * vec3<f32>(0.70, 0.49, 1.0);
    }
    let over = max(-low, high) >= 1.0 && abs(y) > scale - 2.0;
    let color = select(hue, vec3<f32>(1.0, 0.34, 0.28), over);
    return rune_from_srgb(vec4<f32>(color, max(axis * 0.22, wave * select(0.18, 0.94, max(high, -low) > 0.0001))));
}
