// Genie minimize / restore: the window's snapshot drawn on a 64 x 64 vertex grid. Each grid row j is placed by
// rows[j] = (screen y, left x, right x, source v), computed per frame on the CPU from lucent-core's genie `Shape`
// (the same two-stage C² funnel as the Tauri dock: neck pinch toward the icon, then suction into it). The grid
// columns spread evenly between the row's walls, so the sides follow the curve row by row.

struct GenieU {
    // Target size (px), the overall opacity, unused.
    size_alpha: vec4<f32>,
    rows: array<vec4<f32>, 64>,
};

@group(0) @binding(0) var snap: texture_2d<f32>;
@group(0) @binding(1) var samp: sampler;
@group(0) @binding(2) var<uniform> u: GenieU;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_genie(@builtin(vertex_index) vid: u32) -> VsOut {
    let i = vid % 64u;
    let j = vid / 64u;
    let row = u.rows[j];
    let s = f32(i) / 63.0;
    let x = mix(row.y, row.z, s);
    var out: VsOut;
    out.pos = vec4<f32>(x / u.size_alpha.x * 2.0 - 1.0, 1.0 - row.x / u.size_alpha.y * 2.0, 0.0, 1.0);
    out.uv = vec2<f32>(s, row.w);
    return out;
}

@fragment
fn fs_genie(in: VsOut) -> @location(0) vec4<f32> {
    // Trilinear: the mip follows how hard the neck squeezes the picture (no shimmer on text squeezed 20x).
    let c = textureSample(snap, samp, in.uv);
    // Analytic edge coverage over the last screen pixel of the curved sides and of the top / bottom rows.
    let du = max(fwidth(in.uv.x), 1e-5);
    let dv = max(fwidth(in.uv.y), 1e-5);
    let edge = clamp(min(in.uv.x, 1.0 - in.uv.x) / du + 0.5, 0.0, 1.0) * clamp(min(in.uv.y, 1.0 - in.uv.y) / dv + 0.5, 0.0, 1.0);
    let a = u.size_alpha.z * edge;
    // Premultiplied for DirectComposition; the snapshot itself is opaque.
    return vec4<f32>(c.rgb * a, a);
}
