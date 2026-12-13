// Dollyscope compositor: one instanced pass of typed quads over a procedural background.
// Colours are sRGB-encoded and premultiplied, blended the way browsers and design tools blend.

struct Globals {
    a: vec4<f32>,      // out_w, out_h, inv_scale (canvas units per px), canvas_w
    b: vec4<f32>,      // view_origin.xy (canvas units at px 0,0), screen_w, screen_h
    c: vec4<f32>,      // cam_w, cam_h, bg_angle (radians), grain
    d: vec4<u32>,      // bg_kind, bg_count, seed, _
    base: vec4<f32>,   // solid colour (srgb) or base colour (oklab)
    img: vec4<f32>,    // image/blur: canvas -> bg texture uv (offset.xy, scale.xy) | gradient: precomputed dir/len in xy
    stops: array<vec4<f32>, 8>,  // gradient: oklab.xyz + position | blobs: center.xy, -1/r^2, strength
    blobs: array<vec4<f32>, 8>,  // blob colours (oklab.xyz)
};

@group(0) @binding(0) var<uniform> g: Globals;
@group(0) @binding(1) var samp: sampler;
@group(0) @binding(2) var bg_tex: texture_2d<f32>;
@group(1) @binding(0) var screen_y: texture_2d<f32>;
@group(1) @binding(1) var screen_uv: texture_2d<f32>;
@group(2) @binding(0) var cam_y: texture_2d<f32>;
@group(2) @binding(1) var cam_uv: texture_2d<f32>;
@group(3) @binding(0) var atlas: texture_2d<f32>;

struct VIn {
    @builtin(vertex_index) vi: u32,
    @location(0) rect: vec4<f32>,
    @location(1) uv: vec4<f32>,
    @location(2) color: vec4<f32>,
    @location(3) p: vec4<f32>,
    @location(4) q: vec4<f32>,
    @location(5) kind: u32,
};

struct VOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) px: vec2<f32>,
    @location(1) @interpolate(flat) rect: vec4<f32>,
    @location(2) @interpolate(flat) uv: vec4<f32>,
    @location(3) @interpolate(flat) color: vec4<f32>,
    @location(4) @interpolate(flat) p: vec4<f32>,
    @location(5) @interpolate(flat) q: vec4<f32>,
    @location(6) @interpolate(flat) kind: u32,
};

const KIND_BG: u32 = 0u;
const KIND_CARD: u32 = 1u;
const KIND_SHADOW: u32 = 2u;
const KIND_SPRITE: u32 = 3u;
const KIND_RING: u32 = 4u;
const KIND_CAM: u32 = 5u;
const KIND_RECT: u32 = 6u;

@vertex
fn vs(v: VIn) -> VOut {
    var corners = array<vec2<f32>, 6>(vec2(0.0, 0.0), vec2(1.0, 0.0), vec2(0.0, 1.0), vec2(0.0, 1.0), vec2(1.0, 0.0), vec2(1.0, 1.0));
    // Quads for anti-aliased shapes grow by `pad` pixels so their soft edge isn't clipped.
    var pad = 0.0;
    if (v.kind == KIND_CARD || v.kind == KIND_RING || v.kind == KIND_CAM || v.kind == KIND_RECT) { pad = 1.5; }
    let c = corners[v.vi % 6u];
    let px = v.rect.xy - vec2(pad) + c * (v.rect.zw + vec2(2.0 * pad));
    let ndc = vec2(px.x / g.a.x * 2.0 - 1.0, 1.0 - px.y / g.a.y * 2.0);
    var o: VOut;
    o.pos = vec4(ndc, 0.0, 1.0);
    o.px = px;
    o.rect = v.rect;
    o.uv = v.uv;
    o.color = v.color;
    o.p = v.p;
    o.q = v.q;
    o.kind = v.kind;
    return o;
}

// ---- colour ----

fn linear_to_srgb(c: vec3<f32>) -> vec3<f32> {
    let x = max(c, vec3(0.0));
    return select(1.055 * pow(x, vec3(1.0 / 2.4)) - 0.055, x * 12.92, x <= vec3(0.0031308));
}
fn oklab_to_srgb(lab: vec3<f32>) -> vec3<f32> {
    let l_ = lab.x + 0.3963377774 * lab.y + 0.2158037573 * lab.z;
    let m_ = lab.x - 0.1055613458 * lab.y - 0.0638541728 * lab.z;
    let s_ = lab.x - 0.0894841775 * lab.y - 1.2914855480 * lab.z;
    let l = l_ * l_ * l_;
    let m = m_ * m_ * m_;
    let s = s_ * s_ * s_;
    let rgb = vec3(
        4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
        -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
        -0.0041960863 * l - 0.7034186147 * m + 1.7076147010 * s,
    );
    return clamp(linear_to_srgb(rgb), vec3(0.0), vec3(1.0));
}

// BT.709 limited-range YUV -> sRGB-encoded RGB.
fn yuv_to_rgb(y: f32, uv: vec2<f32>) -> vec3<f32> {
    let Y = y * 1.16438356 - 0.07305936;
    let cb = uv.x * 1.13839286 - 0.57142857;
    let cr = uv.y * 1.13839286 - 0.57142857;
    return clamp(vec3(Y + 1.5748 * cr, Y - 0.1873 * cb - 0.4681 * cr, Y + 1.8556 * cb), vec3(0.0), vec3(1.0));
}

// Interleaved Gradient Noise (Jimenez 2014): trig-free and immune to 4K float32 sin() banding.
fn hash(p: vec2<f32>) -> f32 {
    let q = p + vec2(f32(g.d.z) * 5.588238);
    return fract(52.9829189 * fract(dot(q, vec2(0.06711056, 0.00583715))));
}

// ---- background, in canvas units (height 1, width canvas_w) ----

fn background(c: vec2<f32>, px: vec2<f32>) -> vec3<f32> {
    let kind = g.d.x;
    var col = g.base.rgb;
    if (kind == 1u) {
        // Linear gradient, CSS angle convention (dir / len precomputed on CPU in g.img.xy), interpolated in OKLab.
        let t = clamp(dot(c - vec2(g.a.w * 0.5, 0.5), g.img.xy) + 0.5, 0.0, 1.0);
        let n = max(g.d.y, 1u);
        var lab = g.stops[0].xyz;
        for (var i = 1u; i < n; i = i + 1u) {
            let a = g.stops[i - 1u];
            let b = g.stops[i];
            if (t >= a.w) {
                lab = mix(a.xyz, b.xyz, clamp((t - a.w) / max(b.w - a.w, 1e-5), 0.0, 1.0));
            }
        }
        col = oklab_to_srgb(lab);
    } else if (kind == 2u) {
        // Soft light pools over a base colour, blended in OKLab (s.z holds precomputed -1 / max(r^2, 1e-4)).
        let uv = vec2(c.x / g.a.w, c.y);
        let aspect = g.a.w;
        var lab = g.base.xyz;
        for (var i = 0u; i < g.d.y; i = i + 1u) {
            let s = g.stops[i];
            let d = (uv - s.xy) * vec2(aspect, 1.0);
            let w = exp(dot(d, d) * s.z) * s.w;
            lab = mix(lab, g.blobs[i].xyz, clamp(w, 0.0, 1.0));
        }
        col = oklab_to_srgb(lab);
    } else if (kind == 3u || kind == 4u) {
        let uv = (c - g.img.xy) * g.img.zw;
        col = textureSampleLevel(bg_tex, samp, uv, 0.0).rgb;
        if (kind == 4u) {
            // Dim the blurred screen so the recording stays the subject.
            col = col * 0.72;
        }
    }
    // Film grain keeps gradients from banding in 8-bit video.
    let n = hash(floor(px)) - 0.5;
    return clamp(col + vec3(n * g.c.w), vec3(0.0), vec3(1.0));
}

// ---- shapes ----

fn sd_round_rect(p: vec2<f32>, center: vec2<f32>, half: vec2<f32>, r: f32) -> f32 {
    let q = abs(p - center) - half + vec2(r);
    return length(max(q, vec2(0.0))) + min(max(q.x, q.y), 0.0) - r;
}

// Rounded-rectangle Gaussian shadow (after Evan Wallace's closed form: erf across x, sampled
// over y).
fn erf2(x: vec2<f32>) -> vec2<f32> {
    let s = sign(x);
    let a = abs(x);
    var y = 1.0 + (0.278393 + (0.230389 + 0.078108 * (a * a)) * a) * a;
    y = y * y;
    return s - s / (y * y);
}
fn shadow_x(x: f32, y: f32, inv_sigma_sqrt2: f32, corner: f32, half: vec2<f32>) -> f32 {
    let delta = min(half.y - corner - abs(y), 0.0);
    let curved = half.x - corner + sqrt(max(0.0, corner * corner - delta * delta));
    let integral = 0.5 + 0.5 * erf2((x + vec2(-curved, curved)) * inv_sigma_sqrt2);
    return integral.y - integral.x;
}
fn rounded_box_shadow(lower: vec2<f32>, upper: vec2<f32>, point: vec2<f32>, sigma: f32, corner: f32) -> f32 {
    let center = (lower + upper) * 0.5;
    let half = (upper - lower) * 0.5;
    let p = point - center;
    let low = p.y - half.y;
    let high = p.y + half.y;
    let start = clamp(-3.0 * sigma, low, high);
    let end = clamp(3.0 * sigma, low, high);
    if (end <= start) {
        return 0.0;
    }
    let step = (end - start) * 0.25;
    let inv_sigma_sqrt2 = 0.70710678 / sigma;
    let inv_2s2 = -0.5 / (sigma * sigma);
    let norm = step / (2.5066282746 * sigma);
    var y = start + step * 0.5;
    var v = 0.0;
    for (var i = 0; i < 4; i = i + 1) {
        v = v + shadow_x(p.x, p.y - y, inv_sigma_sqrt2, corner, half) * exp((y * y) * inv_2s2);
        y = y + step;
    }
    return v * norm;
}

// Samples an NV12 texture pair, averaging over the pixel's footprint when shrinking so small
// text doesn't shimmer. Chroma (tuv) is half-resolution, so it needs 4x fewer taps than luma.
fn sample_nv12(ty: texture_2d<f32>, tuv: texture_2d<f32>, uv: vec2<f32>, texels_per_px: vec2<f32>, tex_size: vec2<f32>) -> vec3<f32> {
    if (texels_per_px.x <= 2.0 && texels_per_px.y <= 2.0) {
        let y = textureSampleLevel(ty, samp, uv, 0.0).r;
        let c = textureSampleLevel(tuv, samp, uv, 0.0).rg;
        return yuv_to_rgb(y, c);
    }
    let n = vec2<i32>(clamp(ceil(texels_per_px * 0.5), vec2(1.0), vec2(4.0)));
    var y = 0.0;
    let step = texels_per_px / vec2<f32>(n) / tex_size;
    let origin = uv - step * (vec2<f32>(n) - 1.0) * 0.5;
    for (var j = 0; j < n.y; j = j + 1) {
        for (var i = 0; i < n.x; i = i + 1) {
            let s = origin + step * vec2(f32(i), f32(j));
            y = y + textureSampleLevel(ty, samp, s, 0.0).r;
        }
    }
    y = y / f32(n.x * n.y);
    var c: vec2<f32>;
    if (texels_per_px.x <= 4.0 && texels_per_px.y <= 4.0) {
        c = textureSampleLevel(tuv, samp, uv, 0.0).rg;
    } else {
        let nc = vec2<i32>(clamp(ceil(texels_per_px * 0.25), vec2(1.0), vec2(2.0)));
        let cstep = texels_per_px / vec2<f32>(nc) / tex_size;
        let corigin = uv - cstep * (vec2<f32>(nc) - 1.0) * 0.5;
        c = vec2(0.0);
        for (var j = 0; j < nc.y; j = j + 1) {
            for (var i = 0; i < nc.x; i = i + 1) {
                let s = corigin + cstep * vec2(f32(i), f32(j));
                c = c + textureSampleLevel(tuv, samp, s, 0.0).rg;
            }
        }
        c = c / f32(nc.x * nc.y);
    }
    return yuv_to_rgb(y, c);
}

@fragment
fn fs(v: VOut) -> @location(0) vec4<f32> {
    let kind = v.kind;
    if (kind == KIND_BG) {
        let c = g.b.xy + v.px * g.a.z;
        return vec4(background(c, v.px), 1.0);
    }
    let center = v.rect.xy + v.rect.zw * 0.5;
    let half = v.rect.zw * 0.5;
    if (kind == KIND_CARD || kind == KIND_CAM) {
        let r = v.p.x;
        let cov = clamp(0.5 - sd_round_rect(v.px, center, half, r), 0.0, 1.0);
        if (cov <= 0.0) { discard; }
        var local = clamp((v.px - v.rect.xy) / v.rect.zw, vec2(0.0), vec2(1.0));
        if (v.p.y > 0.5) { local.x = 1.0 - local.x; }
        let uv = mix(v.uv.xy, v.uv.zw, local);
        var rgb: vec3<f32>;
        if (kind == KIND_CARD) {
            let tex = g.b.zw;
            let tpp = abs(v.uv.zw - v.uv.xy) * tex / max(v.rect.zw, vec2(1.0));
            rgb = sample_nv12(screen_y, screen_uv, uv, tpp, tex);
        } else {
            let tex = g.c.xy;
            let tpp = abs(v.uv.zw - v.uv.xy) * tex / max(v.rect.zw, vec2(1.0));
            rgb = sample_nv12(cam_y, cam_uv, uv, tpp, tex);
        }
        let a = cov * v.color.a;
        return vec4(rgb * a, a);
    }
    if (kind == KIND_SHADOW) {
        // q: the casting rectangle; p.x radius, p.y sigma.
        let lower = v.q.xy;
        let upper = v.q.xy + v.q.zw;
        let s = rounded_box_shadow(lower, upper, v.px, max(v.p.y, 0.5), v.p.x);
        return v.color * clamp(s, 0.0, 1.0);
    }
    if (kind == KIND_SPRITE) {
        let local = clamp((v.px - v.rect.xy) / v.rect.zw, vec2(0.0), vec2(1.0));
        let uv = mix(v.uv.xy, v.uv.zw, local);
        let t = textureSampleLevel(atlas, samp, uv, 0.0);
        return t * v.color;
    }
    if (kind == KIND_RING) {
        // p.x radius, p.y thickness, p.z inner fill alpha, p.w dark outline alpha (so a white
        // ripple still reads on a white app).
        let d = length(v.px - center);
        let ring = clamp(0.5 - (abs(d - v.p.x) - v.p.y * 0.5), 0.0, 1.0);
        let fill = clamp(0.5 - (d - v.p.x), 0.0, 1.0) * v.p.z;
        let a = max(ring, fill);
        let outline = clamp(0.5 - (abs(d - v.p.x - v.p.y) - v.p.y * 0.6), 0.0, 1.0) * v.p.w * v.color.a;
        let ink = v.color * a;
        return ink + vec4(0.0, 0.0, 0.0, outline) * (1.0 - ink.a);
    }
    if (kind == KIND_RECT) {
        // p.x radius, p.y border width; q border colour (premultiplied).
        let sd = sd_round_rect(v.px, center, half, v.p.x);
        let cov = clamp(0.5 - sd, 0.0, 1.0);
        let inner = clamp(0.5 - (sd + v.p.y), 0.0, 1.0);
        let fill = v.color * inner;
        let border = v.q * (cov - inner);
        return fill + border * (1.0 - fill.a);
    }
    // Unknown kinds draw nothing. (A trailing `discard` is valid WGSL, but D3D's FXC rejects the
    // HLSL it becomes: "not all control paths return a value".) Premultiplied transparent black
    // leaves the target unchanged.
    return vec4<f32>(0.0);
}
