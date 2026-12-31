// The 3D view of a board. Colors are sRGB values as egui uses them, with premultiplied alpha.
struct View {
    // Right, up and towards the viewer.
    right: vec4f,
    up: vec4f,
    near: vec4f,
    // The point in the middle (mm), and the scale from there to the edges.
    map: vec4f,
    // Depth per mm, how much of the laminate covers, strength of the edges, mm that edges are lifted.
    more: vec4f,
    // By the flags of a texel; from 16 on the inner copper layers.
    face: array<vec4f, 22>,
}
@group(0) @binding(0) var<uniform> view: View;

struct Lit {
    @builtin(position) @invariant at: vec4f,
    @location(0) color: vec3f,
    @location(1) normal: vec3f,
    @location(2) gloss: f32,
}
fn turn(v: vec3f) -> vec3f {
    return vec3f(dot(view.right.xyz, v), dot(view.up.xyz, v), dot(view.near.xyz, v));
}
fn clip(p: vec3f) -> vec4f {
    let v = turn(p);
    return vec4f((v.xy - view.map.xy) * view.map.zw, 0.5 - v.z * view.more.x, 1.0);
}

@vertex
fn wipe(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    return vec4f(f32(i & 1u) * 4.0 - 1.0, f32(i >> 1u) * 4.0 - 1.0, 0.0, 1.0);
}
@vertex
fn area(@location(0) p: vec3f) -> @builtin(position) vec4f {
    return clip(p);
}
@vertex
fn cover(@location(0) p: vec3f, @builtin(instance_index) i: u32) -> Lit {
    let c = view.face[i];
    return Lit(clip(p), c.rgb, turn(vec3f(0.0, 0.0, 1.0)), c.a);
}
@vertex
fn body(
    @location(0) p: vec3f,
    @location(1) n: vec4f,
    @location(2) c: vec4f,
    @location(3) x: vec4f,
    @location(4) y: vec4f,
    @location(5) z: vec4f,
    @location(6) tint: vec4f,
) -> Lit {
    let q = vec4f(p, 1.0);
    let at = vec3f(dot(x, q), dot(y, q), dot(z, q));
    // Right for every scale, also a different one along each axis.
    let a = vec3f(x.x, y.x, z.x);
    let b = vec3f(x.y, y.y, z.y);
    let d = vec3f(x.z, y.z, z.z);
    let normal = cross(b, d) * n.x + cross(d, a) * n.y + cross(a, b) * n.z;
    return Lit(clip(at), mix(c.rgb, tint.rgb, tint.a), turn(normalize(normal)), c.a);
}
fn light(v: Lit) -> vec3f {
    var n = normalize(v.normal);
    // The visible side always faces the viewer.
    if n.z < 0.0 {
        n = -n;
    }
    // Above the viewer's left shoulder, as in the picture drawn without a graphics card.
    let l = vec3f(-0.35, 0.5, 0.79);
    let shine = pow(max(dot(n, normalize(l + vec3f(0.0, 0.0, 1.0))), 0.0), 40.0);
    return v.color * (0.62 + 0.42 * max(dot(n, l), 0.0)) + v.gloss * shine;
}
@fragment
fn solid(v: Lit) -> @location(0) vec4f {
    return vec4f(min(light(v), vec3f(1.0)), 1.0);
}
@fragment
fn glass(v: Lit) -> @location(0) vec4f {
    return vec4f(min(light(v), vec3f(1.0)), 1.0) * view.more.y;
}

@vertex
fn edge(
    @location(0) p: vec3f,
    @location(3) x: vec4f,
    @location(4) y: vec4f,
    @location(5) z: vec4f,
) -> @builtin(position) vec4f {
    let q = vec4f(p, 1.0);
    let at = vec3f(dot(x, q), dot(y, q), dot(z, q));
    return clip(at + view.near.xyz * view.more.w);
}
@fragment
fn ink() -> @location(0) vec4f {
    return vec4f(0.0, 0.0, 0.0, view.more.z);
}

struct Soft {
    @builtin(position) at: vec4f,
    @location(0) p: vec2f,
    @location(1) @interpolate(flat) half: vec2f,
}
const REACH = 1.2;
// A soft shadow around the foot of a part.
@vertex
fn shadow(
    @builtin(vertex_index) i: u32,
    @location(0) base: vec4f,
    @location(1) turned: vec4f,
) -> Soft {
    var corner = array(vec2f(-1.0, -1.0), vec2f(1.0, -1.0), vec2f(-1.0, 1.0), vec2f(1.0, 1.0));
    let p = corner[i] * (base.zw + REACH);
    let q = vec2f(p.x * turned.x - p.y * turned.y, p.x * turned.y + p.y * turned.x);
    return Soft(clip(vec3f(base.xy + q, turned.z)), p, base.zw);
}
@fragment
fn soft(v: Soft) -> @location(0) vec4f {
    // Round corners: right for round parts, and the corners of square ones hide what is missing.
    let r = min(v.half.x, v.half.y);
    let d = length(max(abs(v.p) - v.half + r, vec2f(0.0))) - r;
    let k = clamp(1.0 - d / REACH, 0.0, 1.0);
    return vec4f(0.0, 0.0, 0.0, 0.32 * k * k);
}
