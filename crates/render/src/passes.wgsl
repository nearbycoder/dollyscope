// Helper passes: the screen drawn to cover the canvas (for the blurred background), a separable
// Gaussian blur, and RGBA -> NV12 (BT.709 limited range) for the encoder.

struct Params {
    a: vec4<f32>,  // blur: direction.xy (texels), sigma, _ | cover: uv offset.xy, uv scale.xy
    b: vec4<f32>,  // cover: screen texel size; nv12: output size
};

@group(0) @binding(0) var<uniform> pr: Params;
@group(0) @binding(1) var samp: sampler;
@group(0) @binding(2) var src: texture_2d<f32>;
@group(0) @binding(3) var src_uv: texture_2d<f32>;

struct VOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs(@builtin(vertex_index) vi: u32) -> VOut {
    // One triangle covering the target.
    let p = vec2<f32>(f32((vi << 1u) & 2u), f32(vi & 2u));
    var o: VOut;
    o.pos = vec4(p * vec2(2.0, -2.0) + vec2(-1.0, 1.0), 0.0, 1.0);
    o.uv = p;
    return o;
}

fn yuv_to_rgb(y: f32, uv: vec2<f32>) -> vec3<f32> {
    let Y = y * 1.16438356 - 0.07305936;
    let cb = uv.x * 1.13839286 - 0.57142857;
    let cr = uv.y * 1.13839286 - 0.57142857;
    return clamp(vec3(Y + 1.5748 * cr, Y - 0.1873 * cb - 0.4681 * cr, Y + 1.8556 * cb), vec3(0.0), vec3(1.0));
}

// The screen (NV12 in src/src_uv), mapped so it covers the target.
@fragment
fn fs_cover(v: VOut) -> @location(0) vec4<f32> {
    let uv = pr.a.xy + v.uv * pr.a.zw;
    // A few taps: the target is small, so average a neighbourhood instead of point sampling.
    var acc = vec3(0.0);
    let d = pr.b.xy * 2.0;
    for (var j = -1; j <= 1; j = j + 1) {
        for (var i = -1; i <= 1; i = i + 1) {
            let s = uv + vec2(f32(i), f32(j)) * d;
            acc = acc + yuv_to_rgb(textureSampleLevel(src, samp, s, 0.0).r, textureSampleLevel(src_uv, samp, s, 0.0).rg);
        }
    }
    return vec4(acc / 9.0, 1.0);
}

@fragment
fn fs_blur(v: VOut) -> @location(0) vec4<f32> {
    let dir = pr.a.xy;
    let sigma = max(pr.a.z, 0.5);
    let inv_2s2 = -0.5 / (sigma * sigma);
    var acc = textureSampleLevel(src, samp, v.uv, 0.0);
    var wsum = 1.0;
    // Symmetric linear-sampled taps: 8 exp() evaluations cover ±16 texels.
    for (var i = 1; i <= 8; i = i + 1) {
        let x = f32(i) * 2.0;
        let w = exp((x * x) * inv_2s2);
        let off = dir * x;
        acc = acc + (textureSampleLevel(src, samp, v.uv + off, 0.0) + textureSampleLevel(src, samp, v.uv - off, 0.0)) * w;
        wsum = wsum + 2.0 * w;
    }
    return acc / wsum;
}

fn luma(c: vec3<f32>) -> f32 {
    return dot(c, vec3(0.2126, 0.7152, 0.0722));
}

@fragment
fn fs_y(v: VOut) -> @location(0) vec4<f32> {
    let c = textureSampleLevel(src, samp, v.uv, 0.0).rgb;
    return vec4(0.06274510 + 0.85882353 * luma(c), 0.0, 0.0, 1.0);
}

@fragment
fn fs_uv(v: VOut) -> @location(0) vec4<f32> {
    // The target is half size, so a bilinear tap at this texel's centre averages a 2×2 block.
    let c = textureSampleLevel(src, samp, v.uv, 0.0).rgb;
    let y = luma(c);
    return vec4(0.50196078 + 0.47339006 * (c.b - y), 0.50196078 + 0.55780199 * (c.r - y), 0.0, 1.0);
}
