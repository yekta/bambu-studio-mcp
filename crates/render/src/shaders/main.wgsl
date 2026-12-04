// bambu-render shaders: WGSL ports of Bambu Studio's GLSL shaders
// (resources/shaders/140: gouraud, gouraud_light, hotbed, flat, printbed, gcode,
// silhouette, gaussian_blur33, silhouette_composite) with the same constants.

struct Globals {
    view: mat4x4<f32>,
    proj: mat4x4<f32>,
    view_proj: mat4x4<f32>,
    eye: vec4<f32>,
    // x, y: target size (px); z: render scale; w: 1 = orthographic
    viewport: vec4<f32>,
};

struct Obj {
    model: mat4x4<f32>,
    color: vec4<f32>,
    // print volume (w > 0.5: darken fragments outside it)
    pv_min: vec4<f32>,
    pv_max: vec4<f32>,
    // x: light model (0 gouraud, 1 gouraud_light, 2 hotbed), y: emission
    params: vec4<f32>,
    // x: pick id, y: mask bits (1 selected, 2 hovered)
    ids: vec4<u32>,
};

struct Draw {
    offset: vec4<f32>,
    // used instead of the per-instance colour when w >= 0
    color: vec4<f32>,
    // textured quad: x0, y0, x1, y1 (plate-local mm)
    rect: vec4<f32>,
    // x: quad z, y: alpha scale, z: line width scale
    misc: vec4<f32>,
    // visible moves: [x, y) and [z, w]
    vis: vec4<u32>,
    // x: top layer only, y: pick id, z: hidden roles mask
    flags: vec4<u32>,
};

@group(0) @binding(0) var<uniform> g: Globals;
@group(1) @binding(0) var<storage, read> objs: array<Obj>;
@group(2) @binding(0) var<uniform> d: Draw;
@group(3) @binding(0) var tex: texture_2d<f32>;
@group(3) @binding(1) var samp: sampler;

const INTENSITY_CORRECTION: f32 = 0.6;
const LIGHT_TOP_DIR: vec3<f32> = vec3<f32>(-0.4574957, 0.4574957, 0.7624929);
const LIGHT_TOP_DIFFUSE: f32 = 0.48; // 0.8 * INTENSITY_CORRECTION
const LIGHT_TOP_SPECULAR: f32 = 0.075; // 0.125 * INTENSITY_CORRECTION
const LIGHT_TOP_SHININESS: f32 = 20.0;
const LIGHT_FRONT_DIR: vec3<f32> = vec3<f32>(0.6985074, 0.1397015, 0.6985074);
const LIGHT_FRONT_DIFFUSE: f32 = 0.18; // 0.3 * INTENSITY_CORRECTION
const LIGHT_BACK_DIR: vec3<f32> = vec3<f32>(0.1397015, 0.6985074, 0.6985074);
const LIGHT_BACK_DIFFUSE: f32 = 0.18;
const INTENSITY_AMBIENT: f32 = 0.3;
const NEUTRAL_COLOR: vec4<f32> = vec4<f32>(0.25, 0.25, 0.25, 1.0);

// x = diffuse intensity, y = specular, for an eye-space normal and position.
fn lighting(n: vec3<f32>, view_pos: vec3<f32>, back_light: bool) -> vec2<f32> {
    var nl = max(dot(n, LIGHT_TOP_DIR), 0.0);
    var diffuse = INTENSITY_AMBIENT + nl * LIGHT_TOP_DIFFUSE;
    var to_eye = -normalize(view_pos);
    if (g.viewport.w > 0.5) {
        to_eye = vec3<f32>(0.0, 0.0, 1.0);
    }
    let spec = LIGHT_TOP_SPECULAR * pow(max(dot(to_eye, reflect(-LIGHT_TOP_DIR, n)), 0.0), LIGHT_TOP_SHININESS);
    nl = max(dot(n, LIGHT_FRONT_DIR), 0.0);
    diffuse += nl * LIGHT_FRONT_DIFFUSE;
    if (back_light) {
        nl = max(dot(n, LIGHT_BACK_DIR), 0.0);
        diffuse += nl * LIGHT_BACK_DIFFUSE;
    }
    return vec2<f32>(diffuse, spec);
}

// ---------------------------------------------------------------- meshes

struct MeshOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) view_pos: vec3<f32>,
    @location(1) world_pos: vec3<f32>,
    @location(2) @interpolate(flat) idx: u32,
};

@vertex
fn vs_mesh(@location(0) p: vec3<f32>, @builtin(instance_index) i: u32) -> MeshOut {
    let o = objs[i];
    let world = o.model * vec4<f32>(p, 1.0);
    var out: MeshOut;
    let v = g.view * world;
    out.view_pos = v.xyz;
    out.world_pos = world.xyz;
    out.pos = g.proj * v;
    out.idx = i;
    return out;
}

fn flat_normal(view_pos: vec3<f32>) -> vec3<f32> {
    // Framebuffer y grows downwards: cross(dy, dx) faces the camera for front faces.
    let n = cross(dpdy(view_pos), dpdx(view_pos));
    let l = length(n);
    if (l < 1e-20) {
        return vec3<f32>(0.0, 0.0, 1.0);
    }
    return n / l;
}

fn mesh_color(in: MeshOut) -> vec4<f32> {
    let o = objs[in.idx];
    let n = flat_normal(in.view_pos);
    let mode = o.params.x;
    var c = o.color.rgb;
    if (o.pv_min.w > 0.5) {
        let wp = in.world_pos;
        let outside = any(wp < o.pv_min.xyz - vec3<f32>(1e-4)) || any(wp > o.pv_max.xyz + vec3<f32>(1e-4));
        if (outside) {
            if (mode > 1.5) {
                c = mix(c, vec3<f32>(1.0), 0.3333);
            } else {
                c = mix(c, vec3<f32>(0.0), 0.3333);
            }
        }
    }
    let li = lighting(n, in.view_pos, mode < 0.5);
    return vec4<f32>(vec3<f32>(li.y) + c * (li.x + o.params.y), o.color.a);
}

@fragment
fn fs_mesh(in: MeshOut) -> @location(0) vec4<f32> {
    return mesh_color(in);
}

struct PickOut {
    @location(0) id: u32,
    @location(1) pos: vec4<f32>,
    @location(2) normal: vec4<f32>,
};

fn view_to_world_dir(n: vec3<f32>) -> vec3<f32> {
    let r = mat3x3<f32>(g.view[0].xyz, g.view[1].xyz, g.view[2].xyz);
    return transpose(r) * n;
}

@fragment
fn fs_mesh_pick(in: MeshOut) -> PickOut {
    var out: PickOut;
    out.id = objs[in.idx].ids.x;
    out.pos = vec4<f32>(in.world_pos, 1.0);
    out.normal = vec4<f32>(view_to_world_dir(flat_normal(in.view_pos)), 0.0);
    return out;
}

@fragment
fn fs_mesh_mask(in: MeshOut) -> @location(0) vec4<f32> {
    let bits = objs[in.idx].ids.y;
    return vec4<f32>(f32(bits & 1u), f32((bits >> 1u) & 1u), 0.0, 1.0);
}

// ---------------------------------------------------------------- flat triangles (plate background, exclude area)

struct FlatOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) world_pos: vec3<f32>,
};

@vertex
fn vs_flat(@location(0) p: vec3<f32>) -> FlatOut {
    var out: FlatOut;
    out.world_pos = p + d.offset.xyz;
    out.pos = g.view_proj * vec4<f32>(out.world_pos, 1.0);
    return out;
}

@fragment
fn fs_flat(in: FlatOut) -> @location(0) vec4<f32> {
    return d.color;
}

@fragment
fn fs_flat_pick(in: FlatOut) -> PickOut {
    var out: PickOut;
    out.id = d.flags.y;
    out.pos = vec4<f32>(in.world_pos, 1.0);
    out.normal = vec4<f32>(0.0, 0.0, 1.0, 0.0);
    return out;
}

// ---------------------------------------------------------------- screen-space lines and dots

struct LineOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) color: vec4<f32>,
    // dots: position in the quad (-1..1)
    @location(1) quad: vec2<f32>,
};

fn move_visible(m: u32) -> bool {
    return (m >= d.vis.x && m < d.vis.y) || (m >= d.vis.z && m <= d.vis.w);
}

const HIDDEN: vec4<f32> = vec4<f32>(2.0, 2.0, 2.0, 1.0);

@vertex
fn vs_line(
    @builtin(vertex_index) vi: u32,
    @location(0) p0: vec3<f32>,
    @location(1) p1: vec3<f32>,
    @location(2) color: vec4<f32>,
    @location(3) width: f32,
    @location(4) id: u32,
) -> LineOut {
    var out: LineOut;
    out.quad = vec2<f32>(0.0);
    out.color = color;
    if (d.color.w >= 0.0) {
        out.color = d.color;
    }
    if (!move_visible(id)) {
        out.pos = HIDDEN;
        return out;
    }
    var c0 = g.view_proj * vec4<f32>(p0 + d.offset.xyz, 1.0);
    var c1 = g.view_proj * vec4<f32>(p1 + d.offset.xyz, 1.0);
    // Clip against the near plane (w small) so both ends project.
    let eps = 1e-4;
    if (c0.w < eps && c1.w < eps) {
        out.pos = HIDDEN;
        return out;
    }
    if (c0.w < eps) {
        c0 = mix(c0, c1, (eps - c0.w) / (c1.w - c0.w));
    } else if (c1.w < eps) {
        c1 = mix(c1, c0, (eps - c1.w) / (c0.w - c1.w));
    }
    let size = g.viewport.xy;
    let s0 = c0.xy / c0.w * size * 0.5;
    let s1 = c1.xy / c1.w * size * 0.5;
    var dir = s1 - s0;
    let len = length(dir);
    if (len < 1e-6) {
        dir = vec2<f32>(1.0, 0.0);
    } else {
        dir = dir / len;
    }
    let normal = vec2<f32>(-dir.y, dir.x);
    let corner = array<vec2<f32>, 6>(vec2(0.0, -1.0), vec2(1.0, -1.0), vec2(1.0, 1.0), vec2(0.0, -1.0), vec2(1.0, 1.0), vec2(0.0, 1.0));
    let k = corner[vi];
    let w = width * g.viewport.z * d.misc.z;
    var c = c0;
    if (k.x > 0.5) {
        c = c1;
    }
    // Half a pixel of extension along the line closes the joints between segments.
    let ext = (k.x * 2.0 - 1.0) * 0.5 * w;
    let off = (normal * k.y * 0.5 * w + dir * ext) * 2.0 / size;
    out.pos = vec4<f32>(c.xy + off * c.w, c.z, c.w);
    return out;
}

@fragment
fn fs_line(in: LineOut) -> @location(0) vec4<f32> {
    return in.color;
}

@vertex
fn vs_dot(
    @builtin(vertex_index) vi: u32,
    @location(0) p0: vec3<f32>,
    @location(1) p1: vec3<f32>,
    @location(2) color: vec4<f32>,
    @location(3) width: f32,
    @location(4) id: u32,
) -> LineOut {
    var out: LineOut;
    out.color = color;
    let corner = array<vec2<f32>, 6>(vec2(-1.0, -1.0), vec2(1.0, -1.0), vec2(1.0, 1.0), vec2(-1.0, -1.0), vec2(1.0, 1.0), vec2(-1.0, 1.0));
    out.quad = corner[vi];
    if (!move_visible(id)) {
        out.pos = HIDDEN;
        return out;
    }
    let c = g.view_proj * vec4<f32>(p0 + d.offset.xyz, 1.0);
    let r = 0.5 * width * g.viewport.z * d.misc.z;
    out.pos = vec4<f32>(c.xy + out.quad * r * 2.0 / g.viewport.xy * c.w, c.z, c.w);
    return out;
}

@fragment
fn fs_dot(in: LineOut) -> @location(0) vec4<f32> {
    let r2 = dot(in.quad, in.quad);
    if (r2 > 1.0) {
        discard;
    }
    // A small lit sphere.
    let n = vec3<f32>(in.quad.x, -in.quad.y, sqrt(1.0 - r2));
    let li = lighting(n, vec3<f32>(0.0, 0.0, -1.0), false);
    return vec4<f32>(vec3<f32>(li.y) + in.color.rgb * li.x, in.color.a);
}

// ---------------------------------------------------------------- textured quads (plate textures, icons, labels)

struct QuadOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) world_pos: vec3<f32>,
};

@vertex
fn vs_quad(@builtin(vertex_index) vi: u32) -> QuadOut {
    let corner = array<vec2<f32>, 6>(vec2(0.0, 0.0), vec2(1.0, 0.0), vec2(1.0, 1.0), vec2(0.0, 0.0), vec2(1.0, 1.0), vec2(0.0, 1.0));
    let k = corner[vi];
    let p = vec3<f32>(mix(d.rect.xy, d.rect.zw, k), d.misc.x) + d.offset.xyz;
    var out: QuadOut;
    out.world_pos = p;
    out.pos = g.view_proj * vec4<f32>(p, 1.0);
    // The image's top row maps to the rectangle's +Y edge (printbed.fs flips v).
    out.uv = vec2<f32>(k.x, 1.0 - k.y);
    return out;
}

@fragment
fn fs_quad(in: QuadOut) -> @location(0) vec4<f32> {
    // Premultiplied texture, premultiplied blending.
    return textureSample(tex, samp, in.uv) * d.misc.y;
}

@fragment
fn fs_quad_pick(in: QuadOut) -> PickOut {
    let c = textureSample(tex, samp, in.uv);
    if (c.a < 0.05 && d.misc.w < 0.5) {
        discard;
    }
    var out: PickOut;
    out.id = d.flags.y;
    out.pos = vec4<f32>(in.world_pos, 1.0);
    out.normal = vec4<f32>(0.0, 0.0, 1.0, 0.0);
    return out;
}

// ---------------------------------------------------------------- toolpaths (gcode.vs / gcode.fs)

struct PathOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) view_pos: vec3<f32>,
    @location(2) color: vec4<f32>,
};

@vertex
fn vs_path(
    @builtin(vertex_index) vid: u32,
    @location(0) p0: vec3<f32>,
    @location(1) p1: vec3<f32>,
    @location(2) prev: vec3<f32>,
    @location(3) wh: vec2<f32>,
    @location(4) mv: u32,
    @location(5) info: u32,
    @location(6) color: vec4<f32>,
) -> PathOut {
    var out: PathOut;
    let role = info & 0xffu;
    let has_prev = ((info >> 8u) & 1u) == 1u;
    if (!move_visible(mv) || ((d.flags.z >> role) & 1u) == 1u) {
        out.pos = HIDDEN;
        out.normal = vec3<f32>(0.0, 0.0, 1.0);
        out.view_pos = vec3<f32>(0.0);
        out.color = vec4<f32>(0.0);
        return out;
    }
    let off = d.offset.xyz;
    let start = p0 + off;
    let end = p1 + off;
    let line = end - start;
    let line_len = length(line);
    var line_dir = line / max(line_len, 1e-6);
    var right_dir = vec3<f32>(line_dir.y, -line_dir.x, 0.0);
    var up = vec3<f32>(0.0, 0.0, 1.0);
    if (length(right_dir) < 1e-4) {
        up = vec3<f32>(1.0, 0.0, 0.0);
        right_dir = cross(line_dir, up);
    } else {
        right_dir = normalize(right_dir);
        line_dir = normalize(line_dir);
        up = cross(right_dir, line_dir);
    }
    var base = end;
    if (vid < 4u) {
        base = start;
    }
    let half_width = 0.5 * wh.x;
    let half_height = 0.5 * wh.y;
    var position = base - half_height * up;
    var n = up;
    let k = vid % 4u;
    if (vid < 8u) {
        if (k == 0u) {
            position = position + half_height * up;
            n = up;
        } else if (k == 1u) {
            position = position + half_width * right_dir;
            n = right_dir;
        } else if (k == 2u) {
            position = position - half_height * up;
            n = -up;
        } else {
            position = position - half_width * right_dir;
            n = -right_dir;
        }
    } else if (has_prev) {
        var prev_dir = start - (prev + off);
        prev_dir = normalize(prev_dir / max(length(prev_dir), 1e-6));
        let prev_right = normalize(vec3<f32>(prev_dir.y, -prev_dir.x, 0.0));
        let prev_up = cross(prev_right, prev_dir);
        let second = start - half_height * prev_up;
        if (vid == 8u) {
            position = second - half_width * prev_right;
            n = -prev_right;
        } else {
            position = second + half_width * prev_right;
            n = prev_right;
        }
    }
    let v = g.view * vec4<f32>(position, 1.0);
    out.view_pos = v.xyz;
    out.pos = g.proj * v;
    out.normal = (g.view * vec4<f32>(n, 0.0)).xyz;
    out.color = color;
    if (d.flags.x == 1u && mv < d.vis.y) {
        out.color = NEUTRAL_COLOR;
    }
    return out;
}

@fragment
fn fs_path(in: PathOut) -> @location(0) vec4<f32> {
    let li = lighting(normalize(in.normal), in.view_pos, false);
    return vec4<f32>(vec3<f32>(li.y) + in.color.rgb * li.x, 1.0);
}

// ---------------------------------------------------------------- selection silhouette (blur + composite)

struct FsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_fullscreen(@builtin(vertex_index) vi: u32) -> FsOut {
    let p = vec2<f32>(f32((vi << 1u) & 2u), f32(vi & 2u));
    var out: FsOut;
    out.pos = vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
    out.uv = vec2<f32>(p.x, 1.0 - p.y);
    return out;
}

@fragment
fn fs_blur(in: FsOut) -> @location(0) vec4<f32> {
    let px = 1.0 / g.viewport.xy;
    let k = array<f32, 3>(0.077847, 0.123317, 0.195346);
    var acc = vec4<f32>(0.0);
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let w = select(select(k[0], k[1], (x == 0) != (y == 0)), k[2], x == 0 && y == 0);
            acc += w * textureSampleLevel(tex, samp, in.uv + vec2<f32>(f32(x), f32(y)) * px, 0.0);
        }
    }
    return acc;
}

@fragment
fn fs_composite(in: FsOut) -> @location(0) vec4<f32> {
    let alpha = 0.4;
    let effect = 2.0 * max(1.0, g.viewport.z);
    let px = effect / g.viewport.xy;
    var acc = vec2<f32>(0.0);
    var center = vec2<f32>(0.0);
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let s = sign(textureSampleLevel(tex, samp, in.uv + vec2<f32>(f32(x), f32(y)) * px, 0.0).rg);
            if (x == 0 && y == 0) {
                acc += s * alpha * 9.0;
                center = s;
            } else {
                acc -= s * alpha;
            }
        }
    }
    // Selected (red channel), as silhouette_composite.fs: inside, the accumulator is
    // (white * 0.4, 0.4) and blends as a faint wash; on the edge, opaque-ish white.
    var out = vec4<f32>(vec3<f32>(acc.x), acc.x);
    if ((abs(acc.x) - alpha * center.x) * 1e6 > 1.0) {
        out = vec4<f32>(1.0, 1.0, 1.0, abs(acc.x));
    }
    // Hovered (green channel): the edge only, at half strength.
    if ((abs(acc.y) - alpha * center.y) * 1e6 > 1.0) {
        let h = 0.5 * abs(acc.y);
        if (h > out.a) {
            out = vec4<f32>(1.0, 1.0, 1.0, h);
        }
    }
    return clamp(out, vec4<f32>(0.0), vec4<f32>(1.0));
}
