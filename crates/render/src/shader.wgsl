struct Globals {
    view_proj: mat4x4f,
    cam_pos: vec4f,      // w = tan(fov_y / 2)
    cam_right: vec4f,    // w = aspect
    cam_up: vec4f,
    cam_fwd: vec4f,
    light_dir: vec4f,
    light_color: vec4f,
    ambient: vec4f,
    fog_color: vec4f,    // w = 1 启用雾
    fog_params: vec4f,   // x = start, y = end
    sky_zenith: vec4f,
    sky_horizon: vec4f,
    sky_ground: vec4f,
    sun_color: vec4f,    // w = 太阳半角的 tan，0 表示不画
};

@group(0) @binding(0) var<uniform> g: Globals;
@group(1) @binding(0) var t_color: texture_2d<f32>;
@group(1) @binding(1) var s_color: sampler;

fn fog_factor(world: vec3f) -> f32 {
    if (g.fog_color.w < 0.5) {
        return 0.0;
    }
    let d = length(world - g.cam_pos.xyz);
    let span = max(g.fog_params.y - g.fog_params.x, 1e-4);
    return clamp((d - g.fog_params.x) / span, 0.0, 1.0);
}

// ---------- 天空 ----------

struct SkyOut {
    @builtin(position) clip: vec4f,
    @location(0) ndc: vec2f,
};

@vertex
fn vs_sky(@builtin(vertex_index) vi: u32) -> SkyOut {
    let p = vec2f(f32((vi << 1u) & 2u) * 2.0 - 1.0, f32(vi & 2u) * 2.0 - 1.0);
    var o: SkyOut;
    o.clip = vec4f(p, 0.0, 1.0);
    o.ndc = p;
    return o;
}

@fragment
fn fs_sky(in: SkyOut) -> @location(0) vec4f {
    let t = g.cam_pos.w;
    let dir = normalize(g.cam_fwd.xyz + g.cam_right.xyz * (in.ndc.x * t * g.cam_right.w) + g.cam_up.xyz * (in.ndc.y * t));
    var col: vec3f;
    if (dir.y >= 0.0) {
        col = mix(g.sky_horizon.rgb, g.sky_zenith.rgb, pow(clamp(dir.y, 0.0, 1.0), 0.6));
    } else {
        col = mix(g.sky_horizon.rgb, g.sky_ground.rgb, clamp(-dir.y * 4.0, 0.0, 1.0));
    }
    let half_tan = g.sun_color.w;
    if (half_tan > 0.0) {
        let sd = normalize(g.light_dir.xyz);
        var ref_up = vec3f(0.0, 1.0, 0.0);
        if (abs(sd.y) > 0.99) {
            ref_up = vec3f(0.0, 0.0, 1.0);
        }
        let sr = normalize(cross(sd, ref_up));
        let su = cross(sr, sd);
        let along = dot(dir, sd);
        if (along > 0.0) {
            let a = abs(dot(dir, sr) / along);
            let b = abs(dot(dir, su) / along);
            let m = max(a, b);
            let glow = exp(-max(m - half_tan, 0.0) / (half_tan * 3.0)) * 0.35;
            col = col + g.sun_color.rgb * glow;
            if (m < half_tan) {
                col = g.sun_color.rgb;
            }
        }
    }
    return vec4f(min(col, vec3f(1.0)), 1.0);
}

// ---------- 网格（方块与自定义网格，实例化） ----------

struct MeshIn {
    @location(0) pos: vec3f,
    @location(1) uv: vec2f,
    @location(2) face: u32,
    @location(3) m0: vec4f,
    @location(4) m1: vec4f,
    @location(5) m2: vec4f,
    @location(6) m3: vec4f,
    @location(7) color: vec4f,
    @location(8) r0: vec4f,
    @location(9) r1: vec4f,
    @location(10) r2: vec4f,
    @location(11) r3: vec4f,
    @location(12) r4: vec4f,
    @location(13) r5: vec4f,
    // x: 位 0..5 面可见，位 8+2i 面 i 的 uv 旋转（×90° 顺时针）；y: emissive 的 f32 位
    // z: 0 双面，1 剔除背面，2 剔除正面（镜像变换下的扁平实例）
    @location(14) params: vec4u,
};

struct MeshOut {
    @builtin(position) clip: vec4f,
    @location(0) world: vec3f,
    @location(1) uv: vec2f,
    @location(2) color: vec4f,
    @location(3) emissive: f32,
    @location(4) @interpolate(flat) cull: u32,
};

@vertex
fn vs_mesh(v: MeshIn) -> MeshOut {
    var o: MeshOut;
    let face = min(v.face, 5u);
    let mask = v.params.x;
    if ((mask & (1u << face)) == 0u) {
        o.clip = vec4f(2.0, 2.0, 2.0, 1.0);
        return o;
    }
    var rects = array<vec4f, 6>(v.r0, v.r1, v.r2, v.r3, v.r4, v.r5);
    let rect = rects[face];
    let rot = (mask >> (8u + 2u * face)) & 3u;
    var uv = v.uv;
    for (var i = 0u; i < rot; i = i + 1u) {
        uv = vec2f(uv.y, 1.0 - uv.x);
    }
    let model = mat4x4f(v.m0, v.m1, v.m2, v.m3);
    let world = model * vec4f(v.pos, 1.0);
    o.clip = g.view_proj * world;
    o.world = world.xyz;
    o.uv = mix(rect.xy, rect.zw, uv);
    o.color = v.color;
    o.emissive = bitcast<f32>(v.params.y);
    o.cull = v.params.z;
    return o;
}

// 平面法线由屏幕导数得到，并朝向相机，因此缩放、镜像和零厚度平面都正确。
fn shade_mesh(in: MeshOut) -> vec4f {
    let base = textureSample(t_color, s_color, in.uv) * in.color;
    let c = cross(dpdx(in.world), dpdy(in.world));
    let len = length(c);
    var n = vec3f(0.0, 1.0, 0.0);
    if (len > 0.0) {
        n = c / len;
    }
    if (dot(n, g.cam_pos.xyz - in.world) < 0.0) {
        n = -n;
    }
    let diffuse = max(dot(n, normalize(g.light_dir.xyz)), 0.0);
    let light = min(g.ambient.rgb + g.light_color.rgb * diffuse, vec3f(1.0));
    let lit = mix(light, vec3f(1.0), clamp(in.emissive, 0.0, 1.0));
    return vec4f(base.rgb * lit, base.a);
}

fn culled(cull: u32, front: bool) -> bool {
    return (cull == 1u && !front) || (cull == 2u && front);
}

@fragment
fn fs_mesh_opaque(in: MeshOut, @builtin(front_facing) front: bool) -> @location(0) vec4f {
    let c = shade_mesh(in);
    if (c.a < 0.1 || culled(in.cull, front)) {
        discard;
    }
    return vec4f(mix(c.rgb, g.fog_color.rgb, fog_factor(in.world)), 1.0);
}

@fragment
fn fs_mesh_alpha(in: MeshOut, @builtin(front_facing) front: bool) -> @location(0) vec4f {
    let c = shade_mesh(in);
    if (c.a < 0.002 || culled(in.cull, front)) {
        discard;
    }
    return vec4f(mix(c.rgb, g.fog_color.rgb, fog_factor(in.world)), c.a);
}

@fragment
fn fs_mesh_additive(in: MeshOut, @builtin(front_facing) front: bool) -> @location(0) vec4f {
    let c = shade_mesh(in);
    if (culled(in.cull, front)) {
        discard;
    }
    return vec4f(c.rgb * (1.0 - fog_factor(in.world)), c.a);
}

// ---------- 粒子（相机朝向 billboard，实例化） ----------

struct PartIn {
    @builtin(vertex_index) vi: u32,
    @location(0) pos_size: vec4f,
    @location(1) color: vec4f,
    @location(2) uv: vec4f,
    @location(3) params: vec4f, // x = 滚转弧度
};

struct PartOut {
    @builtin(position) clip: vec4f,
    @location(0) world: vec3f,
    @location(1) uv: vec2f,
    @location(2) color: vec4f,
};

@vertex
fn vs_particle(v: PartIn) -> PartOut {
    var corners = array<vec2f, 6>(
        vec2f(0.0, 0.0), vec2f(0.0, 1.0), vec2f(1.0, 1.0),
        vec2f(0.0, 0.0), vec2f(1.0, 1.0), vec2f(1.0, 0.0),
    );
    let k = corners[v.vi % 6u];
    let local = vec2f(k.x - 0.5, 0.5 - k.y) * v.pos_size.w;
    let s = sin(v.params.x);
    let c = cos(v.params.x);
    let r = vec2f(local.x * c - local.y * s, local.x * s + local.y * c);
    let world = v.pos_size.xyz + g.cam_right.xyz * r.x + g.cam_up.xyz * r.y;
    var o: PartOut;
    o.clip = g.view_proj * vec4f(world, 1.0);
    o.world = world;
    o.uv = mix(v.uv.xy, v.uv.zw, k);
    o.color = v.color;
    return o;
}

@fragment
fn fs_particle_alpha(in: PartOut) -> @location(0) vec4f {
    let c = textureSample(t_color, s_color, in.uv) * in.color;
    if (c.a < 0.002) {
        discard;
    }
    return vec4f(mix(c.rgb, g.fog_color.rgb, fog_factor(in.world)), c.a);
}

@fragment
fn fs_particle_additive(in: PartOut) -> @location(0) vec4f {
    let c = textureSample(t_color, s_color, in.uv) * in.color;
    return vec4f(c.rgb * (1.0 - fog_factor(in.world)), c.a);
}
