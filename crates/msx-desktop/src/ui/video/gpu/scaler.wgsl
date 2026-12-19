@group(0) @binding(0) var image: texture_2d<f32>;
@group(0) @binding(1) var bilinear: sampler;
@group(0) @binding(2) var<uniform> modes: vec2u; // smooth filter, sRGB render target

struct Vertex {
    @builtin(position) position: vec4f,
    @location(0) uv: vec2f,
}

// A single oversized triangle avoids an interpolation seam across the image.
@vertex
fn vertex(@builtin(vertex_index) index: u32) -> Vertex {
    let uv = vec2f(f32((index << 1u) & 2u), f32(index & 2u));
    return Vertex(vec4f(uv * vec2f(2.0, -2.0) + vec2f(-1.0, 1.0), 0.0, 1.0), uv);
}

fn tap(uv: vec2f) -> vec3f {
    return textureSampleLevel(image, bilinear, uv, 0.0).rgb;
}

fn bounds(c: vec4f) -> vec2f {
    return vec2f(min(min(c.x, c.y), min(c.z, c.w)), max(max(c.x, c.y), max(c.z, c.w)));
}

// Combine adjacent positive Catmull-Rom coefficients into one bilinear
// lookup per axis. This reconstructs the 4x4 kernel with nine filtered taps.
fn cubic(uv: vec2f, pos: vec2f, size: vec2f) -> vec3f {
    let center = floor(pos - 0.5) + 0.5;
    let f = pos - center;
    let w0 = f * (-0.5 + f * (1.0 - 0.5 * f));
    let w1 = 1.0 + f * f * (-2.5 + 1.5 * f);
    let w2 = f * (0.5 + f * (2.0 - 1.5 * f));
    let w3 = f * f * (-0.5 + 0.5 * f);
    let middle = w1 + w2;
    let a = (center - 1.0) / size;
    let b = (center + w2 / middle) / size;
    let c = (center + 2.0) / size;
    let row0 = w0.x * tap(a) + middle.x * tap(vec2f(b.x, a.y)) + w3.x * tap(vec2f(c.x, a.y));
    let row1 = w0.x * tap(vec2f(a.x, b.y)) + middle.x * tap(b) + w3.x * tap(vec2f(c.x, b.y));
    let row2 = w0.x * tap(vec2f(a.x, c.y)) + middle.x * tap(vec2f(b.x, c.y)) + w3.x * tap(c);
    // Bound negative-lobe overshoot by the four surrounding source colors.
    let r = bounds(textureGather(0, image, bilinear, uv));
    let g = bounds(textureGather(1, image, bilinear, uv));
    let blue = bounds(textureGather(2, image, bilinear, uv));
    return clamp(w0.y * row0 + middle.y * row1 + w3.y * row2,
                 vec3f(r.x, g.x, blue.x), vec3f(r.y, g.y, blue.y));
}

// Blend only the output pixel crossing an edge. Integer scales retain
// exact solid blocks. Coordinates are measured in source pixels.
fn sharp(pos: vec2f, footprint: vec2f) -> vec2f {
    let center = floor(pos - 0.5) + 0.5;
    let coverage = clamp((pos - center - 0.5) / footprint + 0.5, vec2f(0.0), vec2f(1.0));
    return center + coverage;
}

fn reconstruct(uv: vec2f) -> vec3f {
    let size = vec2f(textureDimensions(image));
    let pos = uv * size;
    let footprint = fwidth(pos);
    let shrinking = footprint > vec2f(1.001);
    if any(shrinking) {
        // Integrate both halves of a reduced footprint. The other axis
        // may still be magnified, especially for woven 256 x 424 frames.
        var sample_uv = uv;
        if modes.x == 0u {
            sample_uv = select(sharp(pos, footprint) / size, uv, shrinking);
        }
        let d = 0.5 * max(footprint - 1.0, vec2f(0.0)) / size;
        if !all(shrinking) {
            return 0.5 * (tap(sample_uv - d) + tap(sample_uv + d));
        }
        let q = vec2f(d.x, -d.y);
        return 0.25 * (tap(uv - d) + tap(uv + d) + tap(uv - q) + tap(uv + q));
    }
    if modes.x != 0u {
        return cubic(uv, pos, size);
    }
    return tap(sharp(pos, footprint) / size);
}

@fragment
fn fragment(input: Vertex) -> @location(0) vec4f {
    let rgb = reconstruct(input.uv);
    if modes.y != 0u {
        let linear = select(rgb / 12.92, pow((rgb + 0.055) / 1.055, vec3f(2.4)), rgb > vec3f(0.04045));
        return vec4f(linear, 1.0);
    }
    return vec4f(rgb, 1.0);
}
