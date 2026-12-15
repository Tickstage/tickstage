// 扩展绘制：逐顶点颜色网格 + 屏幕叠层。Globals 布局必须与 shader.wgsl / GlobalsRaw 一致。
struct Globals {
    view_proj: mat4x4f,
    cam_pos: vec4f,
    cam_right: vec4f,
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

    sun_color: vec4f,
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

struct ExtIn {
    @location(0) pos: vec3f,
    @location(1) uv: vec2f,
    @location(2) color: vec4f,
    @location(3) m0: vec4f,
    @location(4) m1: vec4f,
    @location(5) m2: vec4f,
    @location(6) m3: vec4f,
    @location(7) tint: vec4f,
    // x = emissive，y = 着色方式，z = Alpha 阈值，w = 覆盖率滤波
    @location(8) params: vec4f,
};

struct ExtOut {
    @builtin(position) clip: vec4f,
    @location(0) world: vec3f,
    @location(1) uv: vec2f,
    @location(2) color: vec4f,
    @location(3) @interpolate(flat) params: vec4f,
};

@vertex
fn vs_ext(v: ExtIn) -> ExtOut {
    let model = mat4x4f(v.m0, v.m1, v.m2, v.m3);
    let world = model * vec4f(v.pos, 1.0);
    var o: ExtOut;
    o.clip = g.view_proj * world;
    o.world = world.xyz;
    o.uv = v.uv;
    o.color = select(v.color * v.tint, v.tint, v.params.y > 2.5);
    o.params = v.params;
    return o;
}

// 导数与采样必须处于统一控制流，因此先无条件求光照，再按标志选择。
fn shade_ext(in: ExtOut) -> vec4f {
    let dx = dpdx(in.uv);
    let dy = dpdy(in.uv);
    var texel = textureSample(t_color, s_color, in.uv);
    // MSAA 只对几何边缘取样。半透明物品内部的细线也要按投影像素覆盖率混合，
    // 先预乘再求均值，保留近处像素风格和透明区中的正确颜色。
    let dims = vec2f(textureDimensions(t_color));
    let footprint = max(length(dx*dims), length(dy*dims));
    let coverage = smoothstep(0.25, 0.5, footprint);
    if (in.params.w > 0.5 && coverage > 0.) {
        var sum = vec4f(0.);
        let offsets = array<vec2f, 4>(vec2f(-0.125,-0.375), vec2f(0.375,-0.125),
            vec2f(-0.375,0.125), vec2f(0.125,0.375));
        for(var i=0u; i<4u; i++) {
            // 旋转格覆盖相邻两个像素，减少倾斜表面的细线闪烁。
            let shift = (dx*offsets[i].x + dy*offsets[i].y)*(2.0*coverage);
            let c = textureSampleGrad(t_color, s_color, in.uv+shift, dx, dy);
            sum += vec4f(c.rgb*c.a, c.a);
        }
        texel = vec4f(sum.rgb/max(0.0001,sum.a), sum.a*0.25);
    }
    let base = texel * in.color;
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
    let lit = mix(light, vec3f(1.0), clamp(in.params.x, 0.0, 1.0));
    let a = max(0.,dot(n,normalize(vec3f(0.2,1.,-0.7))));
    let b = max(0.,dot(n,normalize(vec3f(-0.2,1.,0.7))));
    let entity = vec3f(min(1.,0.4+0.6*(a+b)));
    let k = select(select(lit, vec3f(1.0), in.params.y > 0.5),entity,in.params.y>1.5);
    return vec4f(select(base.rgb * k, in.color.rgb, in.params.y > 2.5), base.a);
}

@fragment
fn fs_ext_opaque(in: ExtOut) -> @location(0) vec4f {
    let c = shade_ext(in);
    if (c.a < 0.1) {
        discard;
    }
    return vec4f(mix(c.rgb, g.fog_color.rgb, fog_factor(in.world)), 1.0);
}

@fragment
fn fs_ext_alpha(in: ExtOut) -> @location(0) vec4f {
    let c = shade_ext(in);
    if (c.a < in.params.z) {
        discard;
    }
    return vec4f(mix(c.rgb, g.fog_color.rgb, fog_factor(in.world)), clamp(c.a, 0.0, 1.0));
}

@fragment
fn fs_ext_additive(in: ExtOut) -> @location(0) vec4f {
    let c = shade_ext(in);
    return vec4f(c.rgb * (1.0 - fog_factor(in.world)), clamp(c.a, 0.0, 1.0));
}

// ---------- 屏幕叠层（暗角 + 闪白，预乘后一次混合） ----------

struct Overlay {
    flash: vec4f,     // rgb + alpha
    vignette: vec4f,  // rgb + intensity
    params: vec4f,    // x = radius, y = softness
};

@group(0) @binding(0) var<uniform> ov: Overlay;

struct OverlayOut {
    @builtin(position) clip: vec4f,
    @location(0) ndc: vec2f,
};

@vertex
fn vs_overlay(@builtin(vertex_index) vi: u32) -> OverlayOut {
    let p = vec2f(f32((vi << 1u) & 2u) * 2.0 - 1.0, f32(vi & 2u) * 2.0 - 1.0);
    var o: OverlayOut;
    o.clip = vec4f(p, 0.0, 1.0);
    o.ndc = p;
    return o;
}

// out = (dst·(1−va) + vc·va)·(1−fa) + fc·fa = dst·(1−A) + C
// 其中 C = vc·va·(1−fa) + fc·fa，A = 1 − (1−va)(1−fa)；管线混合为 One / OneMinusSrcAlpha。
@fragment
fn fs_overlay(in: OverlayOut) -> @location(0) vec4f {
    let d = length(in.ndc) / sqrt(2.0);
    let radius = ov.params.x;
    let soft = ov.params.y;
    var t: f32;
    if (soft > 0.0) {
        t = clamp((d - radius) / soft, 0.0, 1.0);
    } else {
        t = select(0.0, 1.0, d >= radius);
    }
    let va = clamp(ov.vignette.w, 0.0, 1.0) * t * t * (3.0 - 2.0 * t);
    let fa = clamp(ov.flash.a, 0.0, 1.0);
    let c = ov.vignette.rgb * va * (1.0 - fa) + ov.flash.rgb * fa;
    let a = 1.0 - (1.0 - va) * (1.0 - fa);
    return vec4f(c, a);
}
