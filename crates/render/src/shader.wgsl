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
    atmosphere: vec4f,
};

@group(0) @binding(0) var<uniform> g: Globals;
@group(1) @binding(0) var t_color: texture_2d<f32>;
@group(1) @binding(1) var s_color: sampler;

fn fog_factor(world: vec3f) -> f32 {
    if (g.fog_color.w < 0.5) {
        return 0.0;
    }
    let delta = abs(world - g.cam_pos.xyz);
    let d = select(length(delta), max(length(delta.xz), delta.y), g.atmosphere.x > 0.5);
    let span = max(g.fog_params.y - g.fog_params.x, 1e-4);
    return clamp((d - g.fog_params.x) / span, 0.0, 1.0);
}

// ---------- 天空 ----------

// 整数格散列不使用屏幕坐标，相机移动时星点、云层和石纹保持在场景内。
fn noise2(p: vec2i) -> f32 {
    var h = bitcast<u32>(p.x) * 0x7feb352du + bitcast<u32>(p.y) * 0x846ca68bu + 123u;
    h = (h ^ (h >> 16u)) * 0x45d9f3bu;
    h = (h ^ (h >> 16u)) * 0x45d9f3bu;
    return f32(h ^ (h >> 16u)) / 4294967296.;
}

fn cloud(cell: vec2i) -> bool {
    let coarse = vec2i(floor(vec2f(cell) * 0.25));
    return noise2(cell)*0.52 + noise2(coarse) + noise2(vec2i(floor(vec2f(cell)*0.5))) * 0.85 > 1.48;
}

fn sky_world(dir: vec3f) -> vec3f {
    let daylight = g.atmosphere.y;
    let angle = g.atmosphere.w;
    let hue = smoothstep(0.18,0.57,dir.y);
    var sky = mix(g.sky_horizon.rgb, g.sky_zenith.rgb, hue);
    let dusk = (1.-abs(2.*daylight-1.)) * max(0.,dir.x*cos(angle)) * exp(-abs(dir.y)*4.);
    sky = mix(sky,vec3f(1.,0.48,0.17),dusk);
    if (dir.y < 0.) { return sky; }
    let rot = vec3f(dot(dir.xy,vec2f(cos(angle),sin(angle))),dot(dir.xy,vec2f(-sin(angle),cos(angle))),dir.z);
    let stars = vec2f(atan2(rot.x,rot.z),asin(clamp(rot.y,-1.,1.))) * 14.;
    let grid = vec2i(floor(stars));
    let point = abs(fract(stars) - (0.09+0.82*vec2f(noise2(grid+73),noise2(grid-16))));
    let strength = noise2(grid);
    if (strength > 0.72 && max(point.x,point.y)<0.009+0.021*strength) {
        sky += (1.-daylight)*smoothstep(0.,0.04,dir.y)*vec3f(0.21+0.17*(strength-0.6));
    }
    let disc = max(abs(rot.y),abs(rot.z));
    if (rot.x>0.) {
        sky += vec3f(1.,0.9,0.7)*exp(-disc*12.)*0.7;
        if (disc<0.045) { sky=vec3f(1.); }
    } else if (disc < 0.046) {
        sky=vec3f(0.72,0.78,0.88)*(0.83+0.17*noise2(vec2i(floor(rot.yz*86.))));
    }
    // 与高度固定的薄云层求交。上下两个交点沿视线检查云底和边缘。
    let h = g.atmosphere.z-g.cam_pos.y;
    let t = h / max(0.0001,dir.y);
    if (g.atmosphere.x < 1.5 && t>0. && t<1550.) {
        let uv=(g.cam_pos.xz+dir.xz*t)/18.;
        let end=uv+dir.xz*(3.5/18./dir.y);
        let bottom=cloud(vec2i(floor(uv)));
        let side=cloud(vec2i(floor(end))) || cloud(vec2i(floor(mix(uv,end,0.5))));
        if (bottom || side) {
            let lit=select(0.84,0.72,bottom);
            let color=mix(vec3f(0.058,0.065,0.107),vec3f(0.92,0.97,1.),daylight)*lit;
            sky=mix(sky,color,(1.-smoothstep(710.,1550.,t))*0.78);
        }
    }
    return min(sky,vec3f(1.));
}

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
    if (g.atmosphere.x>0.5) { return vec4f(sky_world(dir),1.); }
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
    @location(5) @interpolate(flat) surface: u32,
    @location(6) tile: vec2f,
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
    o.cull = v.params.z & 255u;
    o.surface = v.params.w & 255u;
    let axes = select(select(v.pos.xy,v.pos.zy,face==1u || face==3u),v.pos.xz,face>=4u);
    let shift = (1u+face%3u)*8u + u32(axes.x)*2u + u32(axes.y)*4u;
    let ao = (select(v.params.z,v.params.w,face>=3u) >> shift) & 3u;
    o.color = vec4f(o.color.rgb*(1.-0.16*f32(ao)*(1.-clamp(o.emissive,0.,1.))),o.color.a);
    let size=vec3f(length(v.m0.xyz),length(v.m1.xyz),length(v.m2.xyz));
    o.tile=uv*select(select(size.xy,size.zy,face==1u || face==3u),size.xz,face>=4u);
    return o;
}

// 每格 16×16，错缝、斜切边和两种粒度的石纹。远处按像素足迹衰减花纹，避免摩尔纹。
fn rock(uv: vec2f, brick: bool, footprint: f32) -> f32 {
    let p = vec2i(floor(fract(uv)*16.));
    let n = noise2(p)-0.5;
    let m = noise2(p/2)-0.5;
    var k = 1.+0.16*n+0.17*m;
    if (brick) {
        let x = (p.x + (p.y/8)*8) % 16;
        let y = p.y % 8;
        k = 1.11 + 0.27*n + 0.26*m;
        if (x==15 || y==7) { k=0.52+0.16*n; }
        else if (x==0 || y==0) { k=1.36+0.24*n; }
        else if (x==14 || y==6) { k=0.84+0.26*n; }
        else if (x==13 || y==5) { k-=0.09; }
    }
    return mix(k,1.,smoothstep(0.7,3.2,footprint));
}

// 平面法线由屏幕导数得到，并朝向相机，因此缩放、镜像和零厚度平面都正确。
fn shade_mesh(in: MeshOut) -> vec4f {
    let tile=select(in.uv,fract(in.tile),in.surface==3u);
    let gradient = select(in.uv, in.tile, in.surface==3u);
    var base = textureSampleGrad(t_color, s_color, tile, dpdx(gradient), dpdy(gradient)) * in.color;
    let footprint=16.*max(length(dpdx(in.tile)),length(dpdy(in.tile)));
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
    var light = min(g.ambient.rgb + g.light_color.rgb * diffuse, vec3f(1.0));
    if (in.surface!=0u) {
        let face = dot(n*n,vec3f(0.6,select(0.5,1.,n.y>0.),0.8));
        light = min((g.ambient.rgb+g.light_color.rgb)*face,vec3f(1.));
        if (in.surface<=2u || in.surface==5u) {
            let contrast = select(1.,0.55,in.surface==5u);
            let stone = rock(in.tile,in.surface!=1u,footprint);
            base=vec4f(base.rgb*mix(1.,stone,contrast),base.a);
        }
    }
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
    @location(3) @interpolate(flat) cutoff: f32,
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
    o.cutoff=v.params.y;
    o.world = world;
    o.uv = mix(v.uv.xy, v.uv.zw, k);
    o.color = v.color;
    return o;
}

@fragment
fn fs_particle_alpha(in: PartOut) -> @location(0) vec4f {
    let c = textureSample(t_color, s_color, in.uv) * in.color;
    if (c.a < in.cutoff) {
        discard;
    }
    return vec4f(mix(c.rgb, g.fog_color.rgb, fog_factor(in.world)), c.a);
}

@fragment
fn fs_particle_additive(in: PartOut) -> @location(0) vec4f {
    let c = textureSample(t_color, s_color, in.uv) * in.color;
    return vec4f(c.rgb * (1.0 - fog_factor(in.world)), c.a);
}
