// Each tile carries sixteen independent stereo min/max pairs.
@fragment
fn fs_main(in: RuneShaderIn) -> @location(0) vec4<f32> {
    let right = in.uv.y >= 0.5;
    let slot = min(u32(in.uv.x * 16.0), 15u) * 4u + select(0u, 2u, right);
    let low = rune_param(slot);
    let high = rune_param(slot + 1u);
    let height = max(u_rune.size.y, 1.0);
    let y = (select(0.25, 0.75, right) - in.uv.y) * height;
    let scale = height * 0.22;
    let dist = max(y - min(high, 1.0) * scale, max(low, -1.0) * scale - y);
    let wave = 1.0 - smoothstep(0.0, 1.0, dist);
    let axis = 1.0 - smoothstep(0.0, 1.0, abs(y));
    let hue = select(vec3<f32>(0.23, 0.88, 0.95), vec3<f32>(0.55, 0.52, 1.0), right);
    let over = max(-low, high) >= 1.0 && abs(y) > scale - 2.0;
    let color = select(hue, vec3<f32>(1.0, 0.34, 0.28), over);
    return rune_from_srgb(vec4<f32>(color, max(axis * 0.22, wave * select(0.18, 0.94, max(high, -low) > 0.0001))));
}
