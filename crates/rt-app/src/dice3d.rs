//! 3D 주사위. 결과는 호스트가 이미 정했다. 같은 씨앗으로 물리 시뮬레이션을 끝까지 돌려 본 다음,
//! 위를 향해 멈춘 면에 결과가 오도록 숫자를 배치해서 재생한다.
use crate::theme::bold;
use eframe::egui::{Shape, *};
use rand::{rngs::StdRng, Rng, SeedableRng};
use rapier3d::prelude::{*, Vector as V3};
use rt_core::dice::Die;
use std::{sync::Arc, time::Instant};

const FPS: f32 = 60.0;
const MAX_FRAMES: usize = 60 * 6;
/// 이보다 많이 굴리면 3D 없이 결과만 보여 준다. 백면체는 주사위 두 개로 보이지만 하나로 센다.
const MAX_DICE: usize = 10;
/// 주사위가 구르는 바닥의 반 크기 (주사위 반지름이 약 1).
const FLOOR: [f32; 2] = [11.0, 6.5];
const EYE: f32 = 34.0;

struct Solid { verts: Vec<V3>, faces: Vec<Face>, sides: u32 }
struct Face { idx: Vec<usize>, center: V3, normal: V3 }

/// 볼록 다면체의 면을 꼭짓점만으로 찾는다.
fn solid(sides: u32) -> Option<Solid> {
    let phi = (1.0 + 5f32.sqrt()) / 2.0;
    let mut v: Vec<[f32; 3]> = vec![];
    let signs = [-1.0, 1.0];
    match sides {
        4 => v.extend([[1.0, 1.0, 1.0], [1.0, -1.0, -1.0], [-1.0, 1.0, -1.0], [-1.0, -1.0, 1.0]]),
        6 => for x in signs { for y in signs { for z in signs { v.push([x, y, z]); } } },
        8 => for s in signs { v.extend([[s, 0.0, 0.0], [0.0, s, 0.0], [0.0, 0.0, s]]); },
        10 => {
            let c = (std::f32::consts::PI / 5.0).cos();
            let h = (1.0 - c) / (1.0 + c);
            for k in 0..10 { let a = k as f32 * std::f32::consts::PI / 5.0; v.push([a.cos(), a.sin(), if k % 2 == 0 { h } else { -h }]); }
            v.extend([[0.0, 0.0, 1.0], [0.0, 0.0, -1.0]]);
        }
        12 => {
            for x in signs { for y in signs { for z in signs { v.push([x, y, z]); } } }
            for a in signs { for b in signs { v.extend([[0.0, a / phi, b * phi], [a / phi, b * phi, 0.0], [a * phi, 0.0, b / phi]]); } }
        }
        20 => for a in signs { for b in signs { v.extend([[0.0, a, b * phi], [a, b * phi, 0.0], [a * phi, 0.0, b]]); } },
        _ => return None,
    }
    let scale = match sides { 4 => 1.25, 6 => 1.15, 10 => 1.15, _ => 1.1 };
    let verts: Vec<V3> = v.iter().map(|p| { let p = V3::new(p[0], p[1], p[2]); if sides == 10 { p * scale } else { p.normalize() * scale } }).collect();
    let mut faces: Vec<Face> = vec![];
    let n = verts.len();
    for i in 0..n { for j in i + 1..n { for k in j + 1..n {
        let mut normal = (verts[j] - verts[i]).cross(verts[k] - verts[i]);
        if normal.length() < 1e-4 { continue; }
        normal = normal.normalize();
        if normal.dot(verts[i]) < 0.0 { normal = -normal; }
        let d = normal.dot(verts[i]);
        if verts.iter().any(|p| normal.dot(*p) > d + 1e-3) || faces.iter().any(|f| f.normal.dot(normal) > 0.9999) { continue; }
        let mut idx: Vec<usize> = (0..n).filter(|m| normal.dot(verts[*m]) > d - 1e-3).collect();
        let center = idx.iter().fold(V3::ZERO, |a, m| a + verts[*m]) / idx.len() as f32;
        let x = (verts[idx[0]] - center).normalize();
        let y = normal.cross(x);
        idx.sort_by(|a, b| { let t = |m: usize| { let p = verts[m] - center; p.dot(y).atan2(p.dot(x)) }; t(*a).total_cmp(&t(*b)) });
        faces.push(Face { idx, center, normal });
    } } }
    Some(Solid { verts, faces, sides })
}

struct Body { shape: usize, poses: Vec<Pose>, /** 면(d4는 꼭짓점)마다 적힐 글자 */ labels: Vec<String>, kept: bool }

pub struct Throw { solids: Vec<Solid>, bodies: Vec<Body>, frames: usize, start: Instant, color: Color32, /** 부딪히고 구르고 멈추는 때에 맞춰 만든 소리 */ pub sound: Arc<Vec<f32>> }

/// 화면에 굴릴 주사위 목록: (면 수, 위로 올 글자, 나머지 글자들, 남긴 눈인가)
fn cast(dice: &[Die]) -> Option<Vec<(u32, String, Vec<String>, bool)>> {
    if dice.len() > MAX_DICE { return None; }
    let mut out = vec![];
    let name = |v: u32, sides: u32| if sides > 8 && (v == 6 || v == 9) { format!("{v}.") } else { v.to_string() };
    for d in dice {
        let all = |f: &dyn Fn(u32) -> String, n: u32, top: u32| { let t = f(top); ((0..n).map(f).filter(|x| *x != t).collect::<Vec<_>>(), t) };
        match d.sides {
            4 | 6 | 8 | 12 | 20 => { let s = d.sides; let (rest, top) = all(&|i| name(i + 1, s), s, d.value - 1); out.push((s, top, rest, d.kept)); }
            10 => { let (rest, top) = all(&|i| (i % 10).to_string(), 10, d.value % 10); out.push((10, top, rest, d.kept)); }
            // 백면체는 십의 자리와 일의 자리 두 개로 굴린다.
            100 => {
                let (rest, top) = all(&|i| format!("{i}0"), 10, d.value / 10 % 10);
                out.push((10, top, rest, d.kept));
                let (rest, top) = all(&|i| i.to_string(), 10, d.value % 10);
                out.push((10, top, rest, d.kept));
            }
            _ => return None,
        }
    }
    (!out.is_empty()).then_some(out)
}

/// 천천히 도는 이십면체 선화. 시작 화면을 장식한다.
pub fn emblem(p: &Painter, center: Pos2, radius: f32, t: f32) {
    let s = solid(20).unwrap();
    let turn = Rotation::from_rotation_y(t * 0.25) * Rotation::from_rotation_x(0.45 + (t * 0.13).sin() * 0.2);
    for front in [false, true] {
        for f in &s.faces {
            let n = turn * f.normal;
            if (n.z > 0.0) != front { continue; }
            let pts: Vec<Pos2> = f.idx.iter().map(|i| { let v = turn * s.verts[*i]; center + vec2(v.x, -v.y) * radius / 1.1 }).collect();
            let light = n.dot(V3::new(-0.35, 0.45, 0.82)).max(0.0);
            let (fill, line) = if front { (Color32::from_rgba_unmultiplied(251, 180, 23, (6.0 + light * 46.0) as u8), crate::theme::AMBER.gamma_multiply(0.85)) } else { (Color32::TRANSPARENT, crate::theme::AMBER.gamma_multiply(0.18)) };
            // 가느다란 삼각형의 꼭짓점에서 선이 뾰족하게 튀지 않도록 변을 따로 긋는다.
            for i in 0..pts.len() { p.line_segment([pts[i], pts[(i + 1) % pts.len()]], Stroke::new(if front { 1.8_f32 } else { 1.0 }, line)); }
            p.add(Shape::convex_polygon(pts, fill, Stroke::NONE));
        }
    }
}

impl Throw {
    /// 3D로 굴릴 수 없는 주사위(d3, d7 등)가 있거나 너무 많으면 `None`.
    pub fn new(dice: &[Die], seed: u64, color: Color32) -> Option<Throw> {
        let list = cast(dice)?;
        let mut solids: Vec<Solid> = vec![];
        let shapes: Vec<usize> = list.iter().map(|(s, ..)| solids.iter().position(|x| x.sides == *s).unwrap_or_else(|| { solids.push(solid(*s).expect("지원하는 면 수")); solids.len() - 1 })).collect();
        let (poses, noise) = simulate(&solids, &shapes, seed)?;
        let mut rng = StdRng::seed_from_u64(seed ^ 1);
        let bodies = list.into_iter().zip(shapes).zip(poses).map(|(((_, top, mut rest, kept), shape), poses)| {
            let up = top_index(&solids[shape], poses.last().unwrap());
            for i in (1..rest.len()).rev() { rest.swap(i, rng.gen_range(0..=i)); }
            rest.insert(up, top);
            Body { shape, poses, labels: rest, kept }
        }).collect::<Vec<_>>();
        let frames = bodies[0].poses.len();
        Some(Throw { solids, bodies, frames, start: Instant::now(), color, sound: Arc::new(noise.mix(seed)) })
    }

    pub fn settled(&self) -> bool { self.start.elapsed().as_secs_f32() * FPS >= self.frames as f32 }
    pub fn over(&self) -> bool { self.start.elapsed().as_secs_f32() > self.frames as f32 / FPS + 2.2 }

    pub fn paint(&self, p: &Painter, area: Rect) {
        let t = self.start.elapsed().as_secs_f32();
        let end = self.frames as f32 / FPS;
        let fade = (1.0 - (t - end - 1.7) / 0.5).clamp(0.0, 1.0);
        // 화면 주사율이 계산 간격과 달라도 끊겨 보이지 않게 두 자세 사이를 잇는다.
        let (f, part) = { let x = (t * FPS).min((self.frames - 1) as f32); (x as usize, x.fract()) };
        let pose = |b: &Body| {
            let (a, z) = (b.poses[f], b.poses[(f + 1).min(self.frames - 1)]);
            Pose::from_parts(a.translation.lerp(z.translation, part), a.rotation.slerp(z.rotation, part))
        };
        let k = (area.width() / FLOOR[0]).min(area.height() / FLOOR[1]) * 0.48;
        let project = |v: V3| { let s = k * EYE / (EYE - v.z); area.center() + vec2(v.x, -v.y) * s };
        let eye = V3::new(0.0, 0.0, EYE);
        let mut order: Vec<(&Body, Pose)> = self.bodies.iter().map(|b| (b, pose(b))).collect();
        order.sort_by(|a, b| (eye - b.1.translation).length().total_cmp(&(eye - a.1.translation).length()));
        for (_, q) in &order {
            let c = q.translation;
            p.circle_filled(project(V3::new(c.x + c.z * 0.15, c.y - c.z * 0.15, 0.0)), k * 1.05, Color32::from_black_alpha((70.0 * fade) as u8));
        }
        for (b, pose) in &order {
            let s = &self.solids[b.shape];
            // 버린 눈은 멈춘 뒤 어둡게 가라앉힌다.
            let dim = if b.kept { 1.0 } else { 1.0 - 0.6 * ((t - end) * 4.0).clamp(0.0, 1.0) };
            for (i, face) in s.faces.iter().enumerate() {
                let n = pose.rotation * face.normal;
                let c = pose.rotation * face.center + pose.translation;
                if n.dot(eye - c) <= 0.0 { continue; }
                let l = (0.38 + 0.62 * n.dot(V3::new(-0.35, 0.45, 0.82)).max(0.0)) * dim;
                let shade = |c: Color32| Color32::from_rgb((c.r() as f32 * l) as u8, (c.g() as f32 * l) as u8, (c.b() as f32 * l) as u8).gamma_multiply(fade);
                let pts: Vec<Pos2> = face.idx.iter().map(|i| project(pose.rotation * s.verts[*i] + pose.translation)).collect();
                // 옆으로 누운 면은 화면에서 바늘처럼 가늘어진다. 테두리를 두른 다각형으로 그리면
                // 뾰족한 모서리가 길게 튀어나오므로, 면은 삼각형으로 채우고 변은 따로 긋는다.
                let mut m = Mesh::default();
                for q in &pts { m.colored_vertex(*q, shade(self.color)); }
                for j in 1..pts.len() as u32 - 1 { m.add_triangle(0, j, j + 1); }
                p.add(Shape::mesh(m));
                let line = Stroke::new(1.2_f32, shade(Color32::from_rgb(255, 225, 205)));
                for j in 0..pts.len() { p.line_segment([pts[j], pts[(j + 1) % pts.len()]], line); }
                let ink = Color32::from_rgb(255, 248, 238).gamma_multiply(fade * (0.45 + 0.55 * l.min(1.0)) * dim);
                let text = |s_: &str, at: V3, up: V3, size: f32| {
                    let g = p.layout_no_wrap(s_.to_string(), bold(44.0), ink);
                    let right = up.cross(face.normal);
                    let to = |q: Pos2, o: Pos2| { let d = (q - o) * (size / 44.0); project(pose.rotation * (at + right * d.x - up * d.y + face.normal * 0.01) + pose.translation) };
                    p.add(on_face(&g, to));
                };
                if s.sides == 4 {
                    // 사면체는 위로 솟은 꼭짓점의 숫자를 읽는다.
                    for v in &face.idx { let d = s.verts[*v] - face.center; text(&b.labels[*v], face.center + d * 0.5, d.normalize(), 0.62); }
                } else {
                    // d10은 뾰족한 끝이 아래로 가게, 나머지는 첫 꼭짓점을 위로 둔다.
                    let far = face.idx.iter().max_by(|a, b| (s.verts[**a] - face.center).length().total_cmp(&(s.verts[**b] - face.center).length())).unwrap();
                    let mut up = (s.verts[*far] - face.center).normalize();
                    if s.sides == 6 { let e = (s.verts[face.idx[0]] + s.verts[face.idx[1]]) * 0.5 - face.center; up = e.normalize(); }
                    text(&b.labels[i], face.center, up, match s.sides { 6 => 1.0, 8 => 0.72, 10 => 0.62, 12 => 0.62, _ => 0.46 });
                }
            }
        }
        p.ctx().request_repaint();
    }
}

/// 글자를 면 위로 옮긴다. `to`는 (글자의 점, 글자의 가운데)를 화면의 점으로 바꾼다.
///
/// 글자 그림이 모인 텍스처는 새 글자가 나올 때마다 커진다. 여기서 텍스처 크기를 읽어 좌표를 미리 계산하면
/// 같은 프레임의 뒤쪽에서 텍스처가 커졌을 때 숫자가 엉뚱한 자리의 그림으로 깨진다.
/// 그래서 글자 모양 그대로 넘기고, 좌표는 프레임이 끝날 때의 크기로 egui가 계산하게 한다.
fn on_face(g: &Arc<Galley>, to: impl Fn(Pos2, Pos2) -> Pos2) -> Shape {
    let mut g = (**g).clone();
    let o = g.rect.center();
    let mut all = Rect::NOTHING;
    for row in &mut g.rows {
        for v in &mut row.visuals.mesh.vertices { v.pos = to(v.pos, o); all.extend_with(v.pos); }
        row.visuals.mesh_bounds = row.visuals.mesh.calc_bounds();
        row.rect = row.visuals.mesh_bounds;
    }
    (g.rect, g.mesh_bounds) = (all, all);
    epaint::TextShape::new(Pos2::ZERO, Arc::new(g), Color32::WHITE).into()
}

/// 물리 계산에서 얻은 소리의 재료.
#[derive(Default)]
struct Noise { /** (초, 세기) */ hits: Vec<(f32, f32)>, stops: Vec<f32>, /** 프레임마다 바닥을 구르는 빠르기 */ roll: Vec<f32> }

pub const RATE: u32 = 32_000;

impl Noise {
    /// 던지고, 부딪히고, 구르고, 멈추는 소리를 한 덩어리로 섞는다.
    fn mix(&self, seed: u64) -> Vec<f32> {
        let mut rng = StdRng::seed_from_u64(seed ^ 2);
        let rate = RATE as f32;
        let mut out = vec![0f32; ((self.roll.len() as f32 / FPS + 0.35) * rate) as usize];
        // 손에서 떠나는 바람 소리.
        let n = (0.2 * rate) as usize;
        let mut low = 0.0;
        for (i, o) in out.iter_mut().take(n).enumerate() {
            let k = i as f32 / n as f32;
            low += (rng.gen_range(-1.0..1.0f32) - low) * (0.12 + 0.2 * k);
            *o += low * (k * std::f32::consts::PI).sin() * 0.35;
        }
        // 구르는 소리는 빠르기를 따라 커지고 작아진다.
        let (mut low, mut high, mut level) = (0.0f32, 0.0f32, 0.0f32);
        for (i, o) in out.iter_mut().enumerate() {
            let want = self.roll.get((i as f32 / rate * FPS) as usize).copied().unwrap_or(0.0);
            level += (want - level) * 0.002;
            low += (rng.gen_range(-1.0..1.0f32) - low) * 0.16;
            high += (low - high) * 0.02;
            *o += (low - high) * level * 0.3;
        }
        let mut knock = |at: f32, power: f32, tone: f32| {
            let start = (at * rate) as usize;
            let (a, b) = (tone * rng.gen_range(0.85..1.2), tone * rng.gen_range(1.5..1.9));
            for i in 0..(0.09 * rate) as usize {
                let Some(o) = out.get_mut(start + i) else { break };
                let t = i as f32 / rate;
                let w = |f: f32| (t * f * std::f32::consts::TAU).sin();
                *o += power * (rng.gen_range(-1.0..1.0f32) * (-t * 420.0).exp() * 0.5 + w(a) * (-t * 130.0).exp() * 0.4 + w(b) * (-t * 190.0).exp() * 0.2 + w(170.0) * (-t * 55.0).exp() * 0.3);
            }
        };
        // 여럿이 한꺼번에 부딪히면 가장 센 것만 남겨 소리가 뭉치지 않게 한다.
        let mut hits: Vec<(f32, f32)> = vec![];
        for h in &self.hits {
            match hits.last_mut() { Some(l) if h.0 - l.0 < 0.03 => l.1 = l.1.max(h.1), _ => hits.push(*h) }
        }
        for (at, power) in hits { knock(at, power, 1700.0); }
        for at in &self.stops { knock(*at, 0.16, 1050.0); }
        for o in &mut out { *o = (*o * 0.9).tanh(); }
        out
    }
}

/// 멈춘 주사위에서 읽을 면(d4는 꼭짓점)의 번호.
fn top_index(s: &Solid, pose: &Pose) -> usize {
    let best = |it: &mut dyn Iterator<Item = V3>| it.map(|v| (pose.rotation * v).z).enumerate().max_by(|a, b| a.1.total_cmp(&b.1)).unwrap().0;
    if s.sides == 4 { best(&mut s.verts.iter().copied()) } else { best(&mut s.faces.iter().map(|f| f.normal)) }
}

fn simulate(solids: &[Solid], shapes: &[usize], seed: u64) -> Option<(Vec<Vec<Pose>>, Noise)> {
    let mut rng = StdRng::seed_from_u64(seed);
    let (mut bodies, mut colliders) = (RigidBodySet::new(), ColliderSet::new());
    for (pos, half) in [
        ([0.0, 0.0, -1.0], [40.0, 40.0, 1.0]), ([FLOOR[0] + 1.0, 0.0, 20.0], [1.0, 40.0, 40.0]), ([-FLOOR[0] - 1.0, 0.0, 20.0], [1.0, 40.0, 40.0]),
        ([0.0, FLOOR[1] + 1.0, 20.0], [40.0, 1.0, 40.0]), ([0.0, -FLOOR[1] - 1.0, 20.0], [40.0, 1.0, 40.0]),
    ] {
        colliders.insert(ColliderBuilder::cuboid(half[0], half[1], half[2]).translation(V3::new(pos[0], pos[1], pos[2])).friction(0.6).restitution(0.35).build());
    }
    let mut handles = vec![];
    for (i, s) in shapes.iter().enumerate() {
        // 서로 겹치지 않게 격자로 띄워 놓고 한쪽에서 던진다.
        let (row, col) = (i % 4, i / 4);
        let pos = V3::new(-FLOOR[0] + 2.0 + (col % 3) as f32 * 2.8, (row as f32 - 1.5) * 2.8, 4.0 + (col / 3) as f32 * 3.0);
        let mut r = |a: f32, b: f32| rng.gen_range(a..b);
        let body = RigidBodyBuilder::dynamic().translation(pos).rotation(V3::new(r(-3.0, 3.0), r(-3.0, 3.0), r(-3.0, 3.0)))
            .linvel(V3::new(r(14.0, 24.0), r(-7.0, 7.0), r(-4.0, 2.0))).angvel(V3::new(r(-18.0, 18.0), r(-18.0, 18.0), r(-18.0, 18.0))).ccd_enabled(true).build();
        let h = bodies.insert(body);
        colliders.insert_with_parent(ColliderBuilder::convex_hull(&solids[*s].verts)?.friction(0.6).restitution(0.35).density(1.0).build(), h, &mut bodies);
        handles.push(h);
    }
    let params = IntegrationParameters { dt: 1.0 / FPS, ..Default::default() };
    let (mut pipeline, mut islands, mut broad, mut narrow) = (PhysicsPipeline::new(), IslandManager::new(), BroadPhaseBvh::new(), NarrowPhase::new());
    let (mut joints, mut multi, mut soft, mut ccd) = (ImpulseJointSet::new(), MultibodyJointSet::new(), SoftBodySet::new(), CCDSolver::new());
    let mut out: Vec<Vec<Pose>> = vec![vec![]; handles.len()];
    let mut still = 0;
    let gravity = V3::new(0.0, 0.0, -55.0);
    let mut noise = Noise::default();
    // 주사위마다 마지막으로 움직인 프레임.
    let mut moved = vec![0; handles.len()];
    for frame in 0..MAX_FRAMES {
        let before: Vec<V3> = handles.iter().map(|h| bodies[*h].linvel()).collect();
        pipeline.step(gravity, &params, &mut islands, &mut broad, &mut narrow, &mut bodies, &mut colliders, &mut joints, &mut multi, &mut soft, &mut ccd, &(), &());
        let mut moving = false;
        let (mut hit, mut roll) = (0f32, 0f32);
        for (i, (h, o)) in handles.iter().zip(&mut out).enumerate() {
            let b = &bodies[*h];
            o.push(*b.position());
            let go = b.linvel().length() > 0.08 || b.angvel().length() > 0.12;
            moving |= go;
            if go { moved[i] = frame; }
            // 중력 말고 속도를 바꾼 것은 바닥, 벽, 다른 주사위와의 충돌뿐이다.
            hit = hit.max((b.linvel() - before[i] - gravity / FPS).length());
            if b.translation().z < 1.35 { roll = roll.max((b.linvel().length() + b.angvel().length()) / 30.0); }
        }
        if hit > 2.5 { noise.hits.push((frame as f32 / FPS, (hit / 26.0).clamp(0.08, 1.0))); }
        noise.roll.push(roll.min(1.0));
        still = if moving { 0 } else { still + 1 };
        if still > 6 { break; }
    }
    moved.sort();
    for m in moved { let at = m as f32 / FPS; if noise.stops.last().map_or(true, |l| at - l > 0.06) { noise.stops.push(at); } }
    Some((out, noise))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn solids_have_the_right_faces() {
        for (n, corners) in [(4, 3), (6, 4), (8, 3), (10, 4), (12, 5), (20, 3)] {
            let s = solid(n).unwrap();
            assert_eq!(s.faces.len(), n as usize, "d{n}");
            assert!(s.faces.iter().all(|f| f.idx.len() == corners), "d{n}");
        }
        assert!(solid(7).is_none());
    }

    /// 어떤 씨앗이든 멈춘 뒤 위에 보이는 숫자가 호스트가 정한 값이어야 한다.
    #[test]
    fn dice_land_on_the_rolled_value() {
        for seed in 0..12u64 {
            let dice: Vec<Die> = [4, 6, 8, 10, 12, 20, 100].iter().map(|s| Die { sides: *s, value: (seed as u32 * 7 + 5) % s + 1, kept: true }).collect();
            let t = Throw::new(&dice, seed, Color32::RED).unwrap();
            let read: Vec<String> = t.bodies.iter().map(|b| b.labels[top_index(&t.solids[b.shape], b.poses.last().unwrap())].replace('.', "")).collect();
            for (d, r) in dice.iter().zip(&read).take(6) { assert_eq!(if d.sides == 10 { d.value % 10 } else { d.value }.to_string(), *r); }
            assert_eq!(format!("{}{}", &read[6][..1], read[7]).parse::<u32>().unwrap(), dice[6].value % 100);
            for b in &t.bodies {
                let mut l = b.labels.clone();
                l.sort();
                l.dedup();
                assert_eq!(l.len(), t.solids[b.shape].sides as usize);
                let (s, last) = (&t.solids[b.shape], b.poses.last().unwrap());
                let p = last.translation;
                assert!(p.x.abs() < FLOOR[0] + 0.5 && p.y.abs() < FLOOR[1] + 0.5 && (0.0..6.0).contains(&p.z), "바닥을 벗어남 {p:?}");
                let _ = s;
            }
            // 같은 씨앗이면 어느 화면에서나 똑같이 구른다.
            let u = Throw::new(&dice, seed, Color32::RED).unwrap();
            assert_eq!(t.frames, u.frames);
            assert!(t.frames < MAX_FRAMES, "멈추지 않음");
        }
        let d6 = |n| vec![Die { sides: 6, value: 3, kept: true }; n];
        assert!(Throw::new(&d6(10), 1, Color32::RED).is_some() && Throw::new(&d6(11), 1, Color32::RED).is_none());
        assert!(Throw::new(&[Die { sides: 7, value: 1, kept: true }], 1, Color32::RED).is_none());
    }

    /// 주사위를 그린 뒤 같은 프레임에서 글자 텍스처가 커져도 숫자가 깨지지 않는다.
    #[test]
    fn digits_survive_a_growing_font_atlas() {
        let ctx = Context::default();
        crate::theme::install(&ctx);
        let t = Throw::new(&[Die { sides: 6, value: 3, kept: true }], 5, Color32::RED).unwrap();
        let (mut early, mut late, mut want) = ([0; 2], [0; 2], vec![]);
        let out = ctx.run(RawInput::default(), |ctx| {
            let p = ctx.layer_painter(LayerId::background());
            t.paint(&p, Rect::from_min_size(Pos2::ZERO, vec2(900.0, 600.0)));
            early = ctx.fonts(|f| f.font_image_size());
            for d in 1..=6 { want.extend(p.layout_no_wrap(d.to_string(), bold(44.0), Color32::WHITE).rows.iter().flat_map(|r| r.visuals.mesh.vertices.iter().map(|v| v.uv)).collect::<Vec<_>>()); }
            // 한글 글꼴이 없는 컴퓨터에서도 커지도록 글자 크기를 바꿔 가며 채운다.
            for size in 40..60 { p.layout_no_wrap(('A'..='Z').collect(), bold(size as f32), Color32::WHITE); }
            late = ctx.fonts(|f| f.font_image_size());
        });
        assert_ne!(early, late, "이 시험은 텍스처가 커져야 뜻이 있다");
        let mut seen = 0;
        for c in ctx.tessellate(out.shapes, 1.0) {
            let epaint::Primitive::Mesh(m) = c.primitive else { continue };
            for v in m.vertices {
                let uv = pos2(v.uv.x * late[0] as f32, v.uv.y * late[1] as f32);
                if want.iter().any(|w| w.distance(uv) < 0.01) { seen += 1; }
            }
        }
        assert!(seen >= 4, "숫자의 좌표가 어긋났다: {seen}");
    }

    #[test]
    fn dice_sound_follows_the_throw() {
        let t = Throw::new(&[Die { sides: 20, value: 7, kept: true }, Die { sides: 6, value: 2, kept: true }], 9, Color32::RED).unwrap();
        let s = &t.sound;
        assert!(s.iter().all(|v| v.abs() <= 1.0) && s.iter().any(|v| v.abs() > 0.2));
        // 소리는 주사위가 멈추고 잠시 뒤 끝난다.
        let secs = s.len() as f32 / RATE as f32 - t.frames as f32 / FPS;
        assert!((0.3..0.4).contains(&secs), "{secs}");
        assert!(s[s.len() - 800..].iter().all(|v| v.abs() < 0.02));
    }
}
