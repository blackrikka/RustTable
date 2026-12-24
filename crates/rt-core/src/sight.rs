//! 시야 계산: 한 점에서 벽에 가려지지 않는 영역을 다각형으로 구한다.
use crate::table::{Pt, Scene, Token};

fn cross(a: Pt, b: Pt) -> f32 { a[0] * b[1] - a[1] * b[0] }
fn sub(a: Pt, b: Pt) -> Pt { [a[0] - b[0], a[1] - b[1]] }
fn dist(a: Pt, b: Pt) -> f32 { (a[0] - b[0]).hypot(a[1] - b[1]) }

/// 선분 `a-b`와 `c-d`가 만나는가. 벽 끝에 닿기만 해도 만난 것으로 본다.
pub fn crosses(a: Pt, b: Pt, c: Pt, d: Pt) -> bool {
    let (r, s) = (sub(b, a), sub(d, c));
    let den = cross(r, s);
    if den.abs() < 1e-6 { return false; }
    let t = cross(sub(c, a), s) / den;
    let u = cross(sub(c, a), r) / den;
    (0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&u)
}

fn segment_distance(p: Pt, a: Pt, b: Pt) -> f32 {
    let ab = sub(b, a);
    let len = ab[0] * ab[0] + ab[1] * ab[1];
    let t = if len == 0.0 { 0.0 } else { (((p[0] - a[0]) * ab[0] + (p[1] - a[1]) * ab[1]) / len).clamp(0.0, 1.0) };
    dist(p, [a[0] + ab[0] * t, a[1] + ab[1] * t])
}
pub fn near_segment(p: Pt, a: Pt, b: Pt, d: f32) -> bool { segment_distance(p, a, b) <= d }

/// `o`를 중심으로 각도순으로 늘어선 경계점. `o`와 이웃한 두 점이 이루는 삼각형들이 보이는 영역이다.
pub fn visible_area(o: Pt, radius: f32, walls: &[(Pt, Pt)]) -> Vec<Pt> {
    let near: Vec<(Pt, Pt)> = walls.iter().copied().filter(|(a, b)| segment_distance(o, *a, *b) < radius).collect();
    let mut angles: Vec<f32> = (0..64).map(|i| (i as f32 / 64.0 - 0.5) * std::f32::consts::TAU).collect();
    for p in near.iter().flat_map(|(a, b)| [a, b]) {
        // 모서리 바로 옆을 함께 쏘아 모서리 너머까지 보이게 한다.
        let t = (p[1] - o[1]).atan2(p[0] - o[0]);
        angles.extend([t - 2e-4, t, t + 2e-4]);
    }
    angles.sort_by(f32::total_cmp);
    angles.dedup();
    angles.iter().map(|t| {
        let dir = [t.cos(), t.sin()];
        let mut best = radius;
        for (a, b) in &near {
            let (s, w) = (sub(*b, *a), sub(*a, o));
            let den = cross(dir, s);
            if den.abs() < 1e-6 { continue; }
            let (d, u) = (cross(w, s) / den, cross(w, dir) / den);
            if d >= 0.0 && (-1e-4..=1.0001).contains(&u) { best = best.min(d); }
        }
        [o[0] + dir[0] * best, o[1] + dir[1] * best]
    }).collect()
}

pub fn sight_walls(s: &Scene) -> Vec<(Pt, Pt)> {
    s.walls.values().filter(|w| w.blocks_sight()).map(|w| (w.a, w.b)).collect()
}

/// `eye` 토큰이 `at` 지점을 볼 수 있는가: 벽에 가리지 않고, 밝거나 암시야가 닿아야 한다.
pub fn can_see(s: &Scene, walls: &[(Pt, Pt)], eye: &Token, at: Pt) -> bool {
    let clear = |a: Pt| !walls.iter().any(|(c, d)| crosses(a, at, *c, *d));
    if !clear(eye.pos) { return false; }
    let cell = s.grid.cell;
    s.daylight || dist(eye.pos, at) <= eye.darkvision * cell
        || s.lights.values().any(|l| dist(l.pos, at) <= l.radius * cell && clear(l.pos))
        || s.tokens.values().any(|t| t.light > 0.0 && dist(t.pos, at) <= t.light * cell && clear(t.pos))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::table::*;

    fn inside(o: Pt, poly: &[Pt], p: Pt) -> bool {
        let n = poly.len();
        (0..n).any(|i| {
            let (a, b) = (poly[i], poly[(i + 1) % n]);
            let s = [cross(sub(a, o), sub(p, o)), cross(sub(b, a), sub(p, a)), cross(sub(o, b), sub(p, b))];
            s.iter().all(|v| *v >= -1e-2) || s.iter().all(|v| *v <= 1e-2)
        })
    }

    /// 다각형과, 직접 선을 그어 본 결과가 어디서나 같아야 한다.
    #[test]
    fn polygon_agrees_with_line_test() {
        let walls = vec![([20.0, -30.0], [20.0, 30.0]), ([-40.0, 10.0], [10.0, 40.0]), ([-10.0, -20.0], [-50.0, -25.0]), ([20.0, 30.0], [60.0, 30.0])];
        for o in [[0.0, 0.0], [35.0, 5.0], [-33.0, 31.0]] {
            let poly = visible_area(o, 100.0, &walls);
            for i in 0..3000 {
                let p = [(i * 7919 % 1601) as f32 / 10.0 - 80.0, (i * 104729 % 1607) as f32 / 10.0 - 80.0];
                let edge = walls.iter().any(|(a, b)| segment_distance(p, *a, *b) < 0.5 || segment_distance(*a, o, p) < 0.5 || segment_distance(*b, o, p) < 0.5);
                if edge || dist(o, p) > 98.0 { continue; }
                let clear = !walls.iter().any(|(a, b)| crosses(o, p, *a, *b));
                assert_eq!(inside(o, &poly, p), clear, "{o:?} -> {p:?}");
            }
        }
    }

    #[test]
    fn darkness_light_and_darkvision() {
        let mut s = Scene::named("동굴");
        s.daylight = false;
        s.grid.cell = 10.0;
        let mut eye = Token { pos: [0.0, 0.0], ..Default::default() };
        let see = |s: &Scene, e: &Token| can_see(s, &sight_walls(s), e, [50.0, 0.0]);
        assert!(!see(&s, &eye));
        eye.darkvision = 6.0;
        assert!(see(&s, &eye));
        eye.darkvision = 0.0;
        s.lights.insert(1, Light { pos: [60.0, 0.0], radius: 3.0, color: [255; 3] });
        assert!(see(&s, &eye));
        // 벽이 빛을 가리면 다시 어둡다.
        s.walls.insert(1, Wall { a: [55.0, -5.0], b: [55.0, 5.0], kind: WallKind::Wall });
        assert!(!see(&s, &eye));
        s.walls.get_mut(&1).unwrap().kind = WallKind::Window;
        assert!(see(&s, &eye));
    }
}
