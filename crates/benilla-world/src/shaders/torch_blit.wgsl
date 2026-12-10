// MODERN (lighting, step B2): one square of the light-shadow atlas, rewritten whole.
//
// The pass sets the viewport (and scissor) to the square; a single triangle covers it. Two
// fragment stages, depth compare Always:
//   `fragment_clear` writes the reverse-Z far value 0.0 — a static face about to be re-rendered
//                    (a render pass can only clear a whole page, and a page holds many lights).
//   `fragment_copy`  copies a light's static face into its live-page square (where the moving
//                    casters are overlaid), reading `op.src` from the static pages. When the static
//                    face is larger than the live one (1024 -> 512), it keeps the NEAREST surface
//                    of each 2x2 (reverse-Z: the larger value), so the copy never loses a caster.
// See `static_gx/torch_depth.rs`.

struct CopyOp {
    // dst: x, y, edge (the live square); src: x, y, edge, page (the static face).
    dst: vec4<u32>,
    src: vec4<u32>,
}
@group(0) @binding(0) var<storage, read> ops: array<CopyOp>;
@group(0) @binding(1) var static_pages: texture_depth_2d_array;

struct VOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) @interpolate(flat) op: u32,
}

@vertex
fn vertex(@builtin(vertex_index) v: u32, @builtin(instance_index) i: u32) -> VOut {
    // A triangle covering the whole viewport.
    let uv = vec2<f32>(f32((v << 1u) & 2u), f32(v & 2u));
    var out: VOut;
    out.pos = vec4<f32>(uv * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0), 0.0, 1.0);
    out.op = i;
    return out;
}

struct FOut {
    @builtin(frag_depth) depth: f32,
}

@fragment
fn fragment_clear(in: VOut) -> FOut {
    return FOut(0.0);
}

@fragment
fn fragment_copy(in: VOut) -> FOut {
    let op = ops[in.op];
    let local = vec2<u32>(in.pos.xy) - op.dst.xy;
    let scale = max(op.src.z / max(op.dst.z, 1u), 1u);
    let base = op.src.xy + local * scale;
    var d = 0.0;
    for (var j = 0u; j < scale; j = j + 1u) {
        for (var k = 0u; k < scale; k = k + 1u) {
            d = max(d, textureLoad(static_pages, vec2<i32>(base + vec2<u32>(j, k)), i32(op.src.w), 0));
        }
    }
    return FOut(d);
}
