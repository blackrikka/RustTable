//! 시야와 조명을 GPU로 합성한다.
//!
//! 벽에 잘린 시야 다각형은 [`rt_core::sight`]가 구하고, 여기서는 그것을 반 해상도 텍스처 두 장
//! (빛의 색, 시야와 암시야)에 그린 뒤 맵 위에 어둠으로 덮는다. 한 번 본 곳은 맵 좌표의 텍스처에
//! 쌓아 두고 흐리게 보여 준다.
use eframe::{egui::*, egui_glow::CallbackFn, glow::{self, HasContext}};
use rt_core::table::Pt;
use std::sync::{Arc, Mutex};

#[derive(Clone)]
pub struct Beam { pub center: Pt, pub area: Vec<Pt>, pub radius: f32, pub color: [f32; 3] }

#[derive(Clone, Default)]
pub struct Sight {
    /// 눈마다 벽에 가리지 않는 영역. `radius`는 암시야 거리.
    pub eyes: Vec<Beam>,
    pub lights: Vec<Beam>,
    /// 시야로 가리는가. 끄면 조명만 적용한다.
    pub masked: bool,
    pub daylight: bool,
    /// 어둠을 얼마나 짙게 덮을지. GM은 어두운 곳도 볼 수 있어야 한다.
    pub strength: f32,
}

#[derive(Clone, Default)]
pub struct Fog { gpu: Arc<Mutex<Option<Result<Gpu, ()>>>> }

struct Target { fbo: glow::Framebuffer, tex: glow::Texture, size: [i32; 2] }

struct Gpu {
    shape: glow::Program,
    explore: glow::Program,
    compose: glow::Program,
    vao: glow::VertexArray,
    vbo: glow::Buffer,
    light: Target,
    eye: Target,
    /// 지금까지 본 곳. (장면 번호, 텍스처)
    seen: Option<(u64, Target)>,
    drawn: Option<(u64, u64)>,
}

/// `scene`이 바뀌면 탐험 기록을 새로 시작하고, `rev`가 바뀔 때만 기록을 갱신한다.
pub struct Frame { pub scene: u64, pub rev: u64, pub origin: Pt, pub zoom: f32, pub map: Option<[f32; 2]> }

impl Fog {
    pub fn paint(&self, painter: &Painter, rect: Rect, sight: Arc<Sight>, f: Frame) {
        let gpu = self.gpu.clone();
        let callback = CallbackFn::new(move |info, p| {
            let mut g = gpu.lock().unwrap();
            let gl = p.gl();
            let g = g.get_or_insert_with(|| unsafe { Gpu::new(gl) }.map_err(|e| eprintln!("조명 셰이더 오류: {e}")));
            if let Ok(g) = g { unsafe { g.render(gl, &info, &sight, &f) } }
        });
        painter.add(PaintCallback { rect, callback: Arc::new(callback) });
    }
}

const SHAPE_VS: &str = "in vec2 p; out vec2 m; uniform vec4 view; void main(){ m=p; gl_Position=vec4((p-view.xy)*view.zw,0.,1.); }";
const SHAPE_FS: &str = "in vec2 m; out vec4 o; uniform vec2 c; uniform float r; uniform vec3 color; uniform int eye;
void main(){ float d=distance(m,c)/max(r,.001); float f=1.-smoothstep(.55,1.,d);
 if(eye==1) o=vec4(1.,r>0.?1.-smoothstep(.85,1.,d):0.,0.,1.); else o=vec4(color*f,1.); }";
const QUAD_VS: &str = "in vec2 p; out vec2 uv; void main(){ uv=p*.5+.5; gl_Position=vec4(p,0.,1.); }";
/// 마스크의 v=0은 맵 위쪽인데 화면의 v=0은 아래쪽이라, 화면에 덮을 때는 세로를 뒤집어 읽는다.
const FLIP_VS: &str = "in vec2 p; out vec2 uv; void main(){ uv=vec2(p.x*.5+.5,.5-p.y*.5); gl_Position=vec4(p,0.,1.); }";
/// 빛의 세기 L과 보이는 정도 V.
const COMMON: &str = "in vec2 uv; out vec4 o; uniform sampler2D light; uniform sampler2D eye; uniform bool masked; uniform bool day;
float lit(vec3 c, vec2 e){ return day?1.:max(clamp(max(c.r,max(c.g,c.b))*1.15,0.,1.), e.g*.6); }";
const EXPLORE_FS: &str = "void main(){ vec2 e=texture(eye,uv).rg; o=vec4(e.r*smoothstep(.02,.3,lit(texture(light,uv).rgb,e))); }";
const COMPOSE_FS: &str = "uniform sampler2D seen; uniform vec4 to_map; uniform float strength; uniform bool has_seen;
void main(){ vec2 e=texture(eye,uv).rg; vec3 c=texture(light,uv).rgb; float v=masked?e.r:1.; float d=1.-v*lit(c,e);
 vec2 q=uv*to_map.zw+to_map.xy; bool on=all(greaterThanEqual(q,vec2(0.)))&&all(lessThanEqual(q,vec2(1.)));
 if(masked&&has_seen&&on) d=min(d,1.-.32*texture(seen,q).r);
 d*=strength; o=vec4(vec3(.035,.04,.05)*d+(day?vec3(0.):c*.10*v),d); }";

unsafe fn program(gl: &glow::Context, vs: &str, fs: &str) -> Result<glow::Program, String> {
    let head = if gl.version().is_embedded { "#version 300 es\nprecision highp float;\n" } else { "#version 330\n" };
    let p = gl.create_program()?;
    for (kind, src) in [(glow::VERTEX_SHADER, vs), (glow::FRAGMENT_SHADER, fs)] {
        let s = gl.create_shader(kind)?;
        gl.shader_source(s, &format!("{head}{src}"));
        gl.compile_shader(s);
        if !gl.get_shader_compile_status(s) { return Err(gl.get_shader_info_log(s)); }
        gl.attach_shader(p, s);
        gl.delete_shader(s);
    }
    gl.bind_attrib_location(p, 0, "p");
    gl.link_program(p);
    if gl.get_program_link_status(p) { Ok(p) } else { Err(gl.get_program_info_log(p)) }
}

unsafe fn target(gl: &glow::Context, size: [i32; 2]) -> Result<Target, String> {
    let tex = gl.create_texture()?;
    gl.bind_texture(glow::TEXTURE_2D, Some(tex));
    gl.tex_image_2d(glow::TEXTURE_2D, 0, glow::RGBA8 as i32, size[0], size[1], 0, glow::RGBA, glow::UNSIGNED_BYTE, None);
    for (k, v) in [(glow::TEXTURE_MIN_FILTER, glow::LINEAR), (glow::TEXTURE_MAG_FILTER, glow::LINEAR), (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE), (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE)] {
        gl.tex_parameter_i32(glow::TEXTURE_2D, k, v as i32);
    }
    let fbo = gl.create_framebuffer()?;
    gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
    gl.framebuffer_texture_2d(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, Some(tex), 0);
    if gl.check_framebuffer_status(glow::FRAMEBUFFER) != glow::FRAMEBUFFER_COMPLETE { return Err("프레임버퍼를 만들 수 없음".into()); }
    gl.clear_color(0.0, 0.0, 0.0, 0.0);
    gl.clear(glow::COLOR_BUFFER_BIT);
    Ok(Target { fbo, tex, size })
}

unsafe fn resize(gl: &glow::Context, t: &mut Target, size: [i32; 2]) {
    if t.size == size { return; }
    if let Ok(n) = target(gl, size) {
        gl.delete_framebuffer(t.fbo);
        gl.delete_texture(t.tex);
        *t = n;
    }
}

impl Gpu {
    unsafe fn new(gl: &glow::Context) -> Result<Gpu, String> {
        let old = gl.get_parameter_framebuffer(glow::DRAW_FRAMEBUFFER_BINDING);
        let g = (|| Ok(Gpu {
            shape: program(gl, SHAPE_VS, SHAPE_FS)?,
            explore: program(gl, QUAD_VS, &format!("{COMMON}{EXPLORE_FS}"))?,
            compose: program(gl, FLIP_VS, &format!("{COMMON}{COMPOSE_FS}"))?,
            vao: gl.create_vertex_array()?,
            vbo: gl.create_buffer()?,
            light: target(gl, [1, 1])?,
            eye: target(gl, [1, 1])?,
            seen: None,
            drawn: None,
        }))();
        gl.bind_framebuffer(glow::FRAMEBUFFER, old);
        g
    }

    unsafe fn fan(&self, gl: &glow::Context, b: &Beam) {
        let Some(first) = b.area.first() else { return };
        let v: Vec<f32> = b.center.iter().chain(b.area.iter().flatten()).chain(first).copied().collect();
        self.draw(gl, &v, glow::TRIANGLE_FAN);
    }
    unsafe fn draw(&self, gl: &glow::Context, v: &[f32], mode: u32) {
        let bytes: Vec<u8> = v.iter().flat_map(|f| f.to_ne_bytes()).collect();
        gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, &bytes, glow::STREAM_DRAW);
        gl.draw_arrays(mode, 0, v.len() as i32 / 2);
    }
    unsafe fn quad(&self, gl: &glow::Context) { self.draw(gl, &[-1.0, -1.0, 1.0, -1.0, -1.0, 1.0, 1.0, 1.0], glow::TRIANGLE_STRIP) }

    /// `view`(왼쪽 위 맵 좌표, 맵 크기)를 채우도록 빛과 시야를 그린다. 텍스처의 v=0이 맵 위쪽이다.
    unsafe fn masks(&self, gl: &glow::Context, s: &Sight, view: [f32; 4]) {
        gl.use_program(Some(self.shape));
        let u = |n: &str| gl.get_uniform_location(self.shape, n);
        gl.uniform_4_f32(u("view").as_ref(), view[0] + view[2] / 2.0, view[1] + view[3] / 2.0, 2.0 / view[2], 2.0 / view[3]);
        gl.enable(glow::BLEND);
        gl.blend_equation(glow::MAX);
        for (t, beams, eye) in [(&self.light, &s.lights, 0), (&self.eye, &s.eyes, 1)] {
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(t.fbo));
            gl.viewport(0, 0, t.size[0], t.size[1]);
            gl.clear_color(0.0, 0.0, 0.0, 0.0);
            gl.clear(glow::COLOR_BUFFER_BIT);
            gl.uniform_1_i32(u("eye").as_ref(), eye);
            for b in beams {
                gl.uniform_2_f32(u("c").as_ref(), b.center[0], b.center[1]);
                gl.uniform_1_f32(u("r").as_ref(), b.radius);
                gl.uniform_3_f32(u("color").as_ref(), b.color[0], b.color[1], b.color[2]);
                self.fan(gl, b);
            }
        }
    }

    unsafe fn bind(&self, gl: &glow::Context, p: glow::Program, s: &Sight) {
        gl.use_program(Some(p));
        for (i, (n, t)) in [("light", Some(self.light.tex)), ("eye", Some(self.eye.tex)), ("seen", self.seen.as_ref().map(|s| s.1.tex))].into_iter().enumerate() {
            gl.active_texture(glow::TEXTURE0 + i as u32);
            gl.bind_texture(glow::TEXTURE_2D, t);
            gl.uniform_1_i32(gl.get_uniform_location(p, n).as_ref(), i as i32);
        }
        gl.active_texture(glow::TEXTURE0);
        gl.uniform_1_i32(gl.get_uniform_location(p, "masked").as_ref(), s.masked as i32);
        gl.uniform_1_i32(gl.get_uniform_location(p, "day").as_ref(), s.daylight as i32);
    }

    unsafe fn render(&mut self, gl: &glow::Context, info: &PaintCallbackInfo, s: &Sight, f: &Frame) {
        let screen = gl.get_parameter_framebuffer(glow::DRAW_FRAMEBUFFER_BINDING);
        gl.disable(glow::SCISSOR_TEST);
        gl.disable(glow::CULL_FACE);
        gl.bind_vertex_array(Some(self.vao));
        gl.bind_buffer(glow::ARRAY_BUFFER, Some(self.vbo));
        gl.enable_vertex_attrib_array(0);
        gl.vertex_attrib_pointer_f32(0, 2, glow::FLOAT, false, 0, 0);

        // 본 곳 기록: 맵 전체를 작은 텍스처에 그려 최댓값으로 쌓는다.
        if self.seen.as_ref().is_some_and(|x| x.0 != f.scene || f.map.is_none()) {
            if let Some((_, t)) = self.seen.take() { gl.delete_framebuffer(t.fbo); gl.delete_texture(t.tex); }
        }
        if let (Some(m), true) = (f.map, s.masked) {
            let k = (1024.0 / m[0].max(m[1])).min(1.0);
            let size = [(m[0] * k).max(1.0) as i32, (m[1] * k).max(1.0) as i32];
            if self.seen.is_none() { self.seen = target(gl, size).ok().map(|t| (f.scene, t)); self.drawn = None; }
            if self.drawn != Some((f.scene, f.rev)) {
                self.drawn = Some((f.scene, f.rev));
                resize(gl, &mut self.light, size);
                resize(gl, &mut self.eye, size);
                self.masks(gl, s, [0.0, 0.0, m[0], m[1]]);
                if let Some((_, t)) = &self.seen {
                    gl.bind_framebuffer(glow::FRAMEBUFFER, Some(t.fbo));
                    self.bind(gl, self.explore, s);
                    // 그리는 대상을 동시에 읽지 않도록 풀어 둔다.
                    gl.active_texture(glow::TEXTURE2);
                    gl.bind_texture(glow::TEXTURE_2D, None);
                    gl.active_texture(glow::TEXTURE0);
                    self.quad(gl);
                }
            }
        }

        let vp = info.viewport_in_pixels();
        // 반 해상도로 그려 늘리면 경계가 부드러워진다.
        let half = [(vp.width_px / 2).max(1), (vp.height_px / 2).max(1)];
        resize(gl, &mut self.light, half);
        resize(gl, &mut self.eye, half);
        let size = [info.viewport.width() / f.zoom, info.viewport.height() / f.zoom];
        self.masks(gl, s, [f.origin[0], f.origin[1], size[0], size[1]]);

        gl.bind_framebuffer(glow::FRAMEBUFFER, screen);
        gl.viewport(vp.left_px, vp.from_bottom_px, vp.width_px, vp.height_px);
        gl.blend_equation(glow::FUNC_ADD);
        gl.blend_func(glow::ONE, glow::ONE_MINUS_SRC_ALPHA);
        self.bind(gl, self.compose, s);
        let u = |n: &str| gl.get_uniform_location(self.compose, n);
        let m = f.map.unwrap_or([1.0, 1.0]);
        gl.uniform_4_f32(u("to_map").as_ref(), f.origin[0] / m[0], f.origin[1] / m[1], size[0] / m[0], size[1] / m[1]);
        gl.uniform_1_f32(u("strength").as_ref(), s.strength);
        gl.uniform_1_i32(u("has_seen").as_ref(), self.seen.is_some() as i32);
        self.quad(gl);
        gl.bind_vertex_array(None);
    }
}
