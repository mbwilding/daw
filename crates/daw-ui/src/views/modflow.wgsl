// Lines from a modulation source to what it moves, with dots running along them.
// params[0]: the source's colour. params[1]: the number of lines, how hard the source is
// moving (0 to 1). params[2..]: each line's ends, from 0 to 1 of the element.

@fragment
fn fs_main(in: RuneShaderIn) -> @location(0) vec4<f32> {
    let size = max(u_rune.size, vec2<f32>(1.0));
    let colour = u_rune.params[0];
    let count = i32(u_rune.params[1].x);
    let level = clamp(u_rune.params[1].y, 0.0, 1.0);
    let p = in.uv * size;
    var a = 0.0;
    for (var i = 0; i < count; i = i + 1) {
        let seg = u_rune.params[2 + i];
        let start = seg.xy * size;
        let end = seg.zw * size;
        let d = end - start;
        let len = max(length(d), 1.0);
        let t = clamp(dot(p - start, d) / (len * len), 0.0, 1.0);
        let gap = length(p - start - d * t);
        let line = exp(-gap * gap / 1.5) * 0.35;
        let spacing = 22.0;
        let along = t * len / spacing - u_rune.time * (1.2 + 2.0 * level);
        let k = fract(along);
        let near = min(k, 1.0 - k) * spacing;
        let dot_r = 2.6;
        let blob = 1.0 - smoothstep(dot_r - 1.0, dot_r + 0.5, length(vec2<f32>(near, gap)));
        let fade = smoothstep(0.0, 0.06, t) * smoothstep(1.0, 0.94, t);
        a = max(a, (line + blob * (0.55 + 0.45 * level)) * fade);
    }
    return vec4<f32>(colour.rgb, clamp(a, 0.0, 1.0) * colour.a);
}
