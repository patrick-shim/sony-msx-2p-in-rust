// V9988 2.5D lighting pass over the composed HD image (see hd.wgsl).

struct Params {
    lines: u32,
    tile_edge: u32,     // pixels per tile cell in the atlas (8 x pack scale)
    sprite_edge: u32,   // 16 x pack scale
    tile_columns: u32,  // cells per atlas page row
    sprite_columns: u32,
    tile_per_page: u32,
    sprite_per_page: u32,
    has_material: u32,
    light_direction: vec4f, // xyz toward the light, w = ambient
    light_color: vec4f,     // rgb, w = shadow strength
    heights: vec4f,         // x height scale, y sprite base, z output px per native px
}

struct Vertex {
    @builtin(position) position: vec4f,
    @location(0) uv: vec2f,
}

@vertex
fn vertex(@builtin(vertex_index) index: u32) -> Vertex {
    let uv = vec2f(f32((index << 1u) & 2u), f32(index & 2u));
    return Vertex(vec4f(uv * vec2f(2.0, -2.0) + vec2f(-1.0, 1.0), 0.0, 1.0), uv);
}

@group(0) @binding(0) var composed_color: texture_2d<f32>;
@group(0) @binding(1) var composed_material: texture_2d<f32>;
@group(0) @binding(2) var<uniform> params: Params;

fn height_at(p: vec2i) -> f32 {
    let size = vec2i(textureDimensions(composed_material));
    return textureLoad(composed_material, clamp(p, vec2i(0), size - 1), 0).r;
}

// Lambert term with a height-field shadow march, normalized so a flat,
// unshadowed surface keeps its original color exactly.
@fragment
fn light(input: Vertex) -> @location(0) vec4f {
    let size = vec2i(textureDimensions(composed_color));
    let p = clamp(vec2i(input.position.xy), vec2i(0), size - 1);
    let base = textureLoad(composed_color, p, 0).rgb;
    let material = textureLoad(composed_material, p, 0);
    let per_native = params.heights.z;
    let dx = (height_at(p + vec2i(1, 0)) - height_at(p - vec2i(1, 0))) * per_native / 2.0;
    let dy = (height_at(p + vec2i(0, 1)) - height_at(p - vec2i(0, 1))) * per_native / 2.0;
    let normal = normalize(vec3f(-dx, -dy, 1.0));
    let l = normalize(params.light_direction.xyz);
    let ambient = params.light_direction.w;
    let diffuse = max(dot(normal, l), 0.0);
    let flat = ambient + (1.0 - ambient) * max(l.z, 0.0);
    var shadow = 0.0;
    let planar = length(l.xy);
    if planar > 1e-4 && l.z > 0.0 {
        let step = l.xy / planar;
        let rise = l.z / planar / per_native;
        let stride = max(per_native * 0.5, 1.0);
        for (var i = 1; i <= 48; i++) {
            let distance = stride * f32(i);
            let q = vec2f(p) + 0.5 + step * distance;
            if any(q < vec2f(0.0)) || any(q >= vec2f(size)) {
                break;
            }
            if height_at(vec2i(q)) > material.r + rise * distance + 0.05 {
                shadow = params.light_color.w;
                break;
            }
        }
    }
    let lit = ambient + (1.0 - ambient) * diffuse * (1.0 - shadow);
    let factor = select(lit, lit / flat, flat > 0.0);
    return vec4f(base * factor * params.light_color.rgb + material.gba, 1.0);
}
