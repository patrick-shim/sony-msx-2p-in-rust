// V9988 HD compositor. Mirrors msx_v9988::compose::sample and light_factor:
// background (HD tile or captured background) -> sprites from lowest to
// highest priority (HD image or the native dots the sprite owns) -> R25 mask.
// Pass `compose` renders at pack scale; pass `light` applies 2.5D lighting.

struct Line {
    width: u32,
    tile_first: u32,
    tile_count: u32,
    sprite_first: u32,
    sprite_count: u32,
    shift: i32,
    sprite_scale: u32,
    flags: u32,      // bit0 valid, bit1 R25 mask
    backdrop: vec4f,
}
struct Tile {
    x: i32,
    row: u32,
    slot: u32,
    pad: u32,
}
struct Sprite {
    x: i32,
    row: u32,
    row_sub: u32,
    size: u32,
    magnified: u32,
    slot: u32,       // 0xffffffff = no replacement
    owner: u32,      // index used in the owner map
    pad: u32,
}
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

@group(0) @binding(0) var native: texture_2d<f32>;
@group(0) @binding(1) var background: texture_2d<f32>;
@group(0) @binding(2) var owners: texture_2d<u32>;
@group(0) @binding(3) var<storage, read> lines: array<Line>;
@group(0) @binding(4) var<storage, read> tiles: array<Tile>;
@group(0) @binding(5) var<storage, read> sprites: array<Sprite>;
@group(0) @binding(6) var tile_atlas: texture_2d_array<f32>;
@group(0) @binding(7) var sprite_atlas: texture_2d_array<f32>;
@group(0) @binding(8) var tile_material: texture_2d_array<f32>;
@group(0) @binding(9) var sprite_material: texture_2d_array<f32>;
@group(0) @binding(10) var<uniform> params: Params;

struct Vertex {
    @builtin(position) position: vec4f,
    @location(0) uv: vec2f,
}

@vertex
fn vertex(@builtin(vertex_index) index: u32) -> Vertex {
    let uv = vec2f(f32((index << 1u) & 2u), f32(index & 2u));
    return Vertex(vec4f(uv * vec2f(2.0, -2.0) + vec2f(-1.0, 1.0), 0.0, 1.0), uv);
}

struct Texel {
    color: vec4f,
    material: vec4f, // r height 0..1, gba emissive
}

fn atlas_texel(sprite: bool, slot: u32, u: f32, v: f32) -> Texel {
    var edge = params.tile_edge;
    var columns = params.tile_columns;
    var per_page = params.tile_per_page;
    if sprite {
        edge = params.sprite_edge;
        columns = params.sprite_columns;
        per_page = params.sprite_per_page;
    }
    let page = slot / per_page;
    let cell = slot % per_page;
    let x = min(u32(u * f32(edge)), edge - 1u) + (cell % columns) * edge;
    let y = min(u32(v * f32(edge)), edge - 1u) + (cell / columns) * edge;
    var out: Texel;
    if sprite {
        out.color = textureLoad(sprite_atlas, vec2u(x, y), page, 0);
        if params.has_material != 0u {
            out.material = textureLoad(sprite_material, vec2u(x, y), page, 0);
        }
    } else {
        out.color = textureLoad(tile_atlas, vec2u(x, y), page, 0);
        if params.has_material != 0u {
            out.material = textureLoad(tile_material, vec2u(x, y), page, 0);
        }
    }
    return out;
}

struct Sample {
    color: vec3f,
    height: f32,
    emissive: vec3f,
}

fn sample_line(index: u32, fx_dots: f32, fv: f32) -> Sample {
    let line = lines[index];
    var out: Sample;
    if (line.flags & 1u) == 0u {
        return out;
    }
    let fx = fx_dots * f32(line.width) / 256.0;
    let nx = min(u32(max(fx, 0.0)), line.width - 1u);
    out.color = textureLoad(background, vec2u(nx, index), 0).rgb;
    for (var i = 0u; i < line.tile_count; i++) {
        let tile = tiles[line.tile_first + i];
        let left = f32(tile.x);
        if left <= fx && fx < left + 8.0 {
            let t = atlas_texel(false, tile.slot, (fx - left) / 8.0, (f32(tile.row) + fv) / 8.0);
            out.color = mix(line.backdrop.rgb, t.color.rgb, t.color.a);
            out.height = t.material.r * params.heights.x;
            out.emissive = t.material.gba * t.color.a;
            break;
        }
    }
    let scale = f32(max(line.sprite_scale, 1u));
    let plane = (fx - f32(line.shift)) / scale;
    for (var j = i32(line.sprite_count) - 1; j >= 0; j--) {
        let sprite = sprites[line.sprite_first + u32(j)];
        let magnify = select(1.0, 2.0, sprite.magnified != 0u);
        let relative = plane - f32(sprite.x);
        if relative < 0.0 || relative >= f32(sprite.size) * magnify {
            continue;
        }
        if sprite.slot != 0xffffffffu {
            let u = relative / magnify / 16.0;
            let v = (f32(sprite.row) + (f32(sprite.row_sub) + fv) / magnify) / 16.0;
            let t = atlas_texel(true, sprite.slot, u, v);
            if t.color.a > 0.0 {
                out.color = mix(out.color, t.color.rgb, t.color.a);
                out.height = params.heights.y + t.material.r * params.heights.x;
                out.emissive = t.material.gba * t.color.a;
            }
        } else if plane >= 0.0 && plane < 256.0 {
            let owner = textureLoad(owners, vec2u(u32(plane), index), 0).r;
            if owner == sprite.owner {
                out.color = textureLoad(native, vec2u(nx, index), 0).rgb;
                out.height = params.heights.y;
                out.emissive = vec3f(0.0);
            }
        }
    }
    if (line.flags & 2u) != 0u && fx < 8.0 * scale {
        out.color = line.backdrop.rgb;
        out.height = 0.0;
        out.emissive = vec3f(0.0);
    }
    return out;
}

struct Composed {
    @location(0) color: vec4f,
    @location(1) material: vec4f,
}

@fragment
fn compose(input: Vertex) -> Composed {
    let fy = input.uv.y * f32(params.lines);
    let index = min(u32(fy), params.lines - 1u);
    let s = sample_line(index, input.uv.x * 256.0, fract(fy));
    return Composed(vec4f(s.color, 1.0), vec4f(s.height, s.emissive));
}

