//! 그림판의 붓과 도형을 그린다. 모든 크기는 맵 픽셀이라 확대해도 함께 커진다.
use crate::theme::*;
use eframe::egui::*;
use rt_core::{draw::{Brush, Drawing, Shape as Figure}, table::{Grid, Pt}};

pub const BRUSHES: [(Brush, &str); 5] = [(Brush::Pen, "펜"), (Brush::Marker, "형광펜"), (Brush::Air, "에어브러시"), (Brush::Chalk, "분필"), (Brush::Dashed, "점선")];

#[derive(Clone, Copy, PartialEq)]
pub enum Form { Line, Rect, Circle, Cone }
pub const FORMS: [(Form, &str); 4] = [(Form::Line, "직선"), (Form::Rect, "사각형"), (Form::Circle, "원"), (Form::Cone, "원뿔")];

impl Form {
    pub fn figure(self, a: Pt, b: Pt) -> Figure {
        match self {
            Form::Line => Figure::Line { from: a, to: b },
            Form::Rect => Figure::Rect { from: a, to: b },
            Form::Circle => Figure::Circle { center: a, edge: b },
            Form::Cone => Figure::Cone { from: a, to: b },
        }
    }
    /// 측정 도구가 보여 주는 크기.
    pub fn measure(self, a: Pt, b: Pt, g: &Grid) -> String {
        let (w, h) = ((a[0] - b[0]).abs() / g.cell, (a[1] - b[1]).abs() / g.cell);
        let len = w.hypot(h);
        let area = |cells: f32| format!("{:.0}{}²", cells * g.scale * g.scale, g.unit);
        match self {
            Form::Line => { let n = g.distance(a, b); format!("{} ({}칸)", g.label(n), short(n)) }
            Form::Rect => format!("{} × {}  넓이 {}", g.label(w), g.label(h), area(w * h)),
            Form::Circle => format!("반지름 {}  지름 {}  넓이 {}", g.label(len), g.label(len * 2.0), area(std::f32::consts::PI * len * len)),
            Form::Cone => format!("길이 {}  끝 폭 {}  넓이 {}", g.label(len), g.label(len), area(len * len / 2.0)),
        }
    }
}

fn short(v: f32) -> String { if (v - v.round()).abs() < 0.05 { format!("{v:.0}") } else { format!("{v:.1}") } }

fn noise(i: u32, k: u32) -> f32 {
    let mut x = i.wrapping_mul(0x9e37_79b9) ^ k.wrapping_mul(0x85eb_ca6b);
    x = (x ^ (x >> 15)).wrapping_mul(0x2c1b_3c6d);
    ((x ^ (x >> 12)) & 0xffff) as f32 / 65535.0
}

/// `to`는 맵 좌표를 화면으로 옮긴다. `alpha`는 레이어를 흐리게 할 때 쓴다.
pub fn drawing(p: &Painter, d: &Drawing, zoom: f32, alpha: f32, to: impl Fn(Pt) -> Pos2) {
    let base = Color32::from_rgb(d.color[0], d.color[1], d.color[2]);
    let outline = d.shape.outline();
    let pts: Vec<Pos2> = outline.iter().map(|q| to(*q)).collect();
    let area = Rect::from_points(&pts).expand(d.width * zoom * 2.0 + 2.0);
    if !area.intersects(p.clip_rect()) { return; }
    if d.fill > 0.0 && d.shape.closed() { p.add(Shape::convex_polygon(pts[..pts.len() - 1].to_vec(), base.gamma_multiply(d.fill * alpha), Stroke::NONE)); }
    if !d.line { return; }
    let alpha = alpha * d.opacity;
    if d.fade.is_empty() { return stroke(p, d.brush, d.width, zoom, &outline, &pts, base.gamma_multiply(alpha)); }
    // 옅어진 정도가 같은 구간끼리 묶어 그린다.
    let level = |i: usize| (d.fade[i].min(d.fade[i + 1]) * 16.0).round() as u32;
    let mut i = 0;
    while i + 1 < pts.len() {
        let mut j = i + 1;
        while j + 1 < pts.len() && level(j) == level(i) { j += 1; }
        stroke(p, d.brush, d.width, zoom, &outline[i..=j], &pts[i..=j], base.gamma_multiply(alpha * level(i) as f32 / 16.0));
        i = j;
    }
}

fn stroke(p: &Painter, brush: Brush, width: f32, zoom: f32, map: &[Pt], pts: &[Pos2], c: Color32) {
    let w = (width * zoom).max(0.8);
    let line = |w: f32, c: Color32| { p.add(Shape::line(pts.to_vec(), Stroke::new(w, c))); };
    match brush {
        Brush::Pen => {
            line(w, c);
            // 굵은 선은 끝을 둥글게 마감한다. 비치는 선은 겹친 자리가 짙어지므로 하지 않는다.
            if w > 3.0 && c.a() == 255 { for q in [pts[0], *pts.last().unwrap()] { p.circle_filled(q, w / 2.0, c); } }
        }
        Brush::Marker => line(w * 2.6, c.gamma_multiply(0.36)),
        Brush::Air => for k in 1..=6 { line(w * 0.55 * k as f32, c.gamma_multiply(0.15)); },
        Brush::Dashed => { p.extend(Shape::dashed_line(pts, Stroke::new(w, c), (w * 3.0).max(5.0), (w * 2.2).max(4.0))); }
        Brush::Chalk => {
            let total: f32 = map.windows(2).map(|s| (s[0][0] - s[1][0]).hypot(s[0][1] - s[1][1])).sum();
            // 긴 선도 알갱이 수를 묶어 화면이 느려지지 않게 한다.
            let step = (width * 0.16).max(total / 2500.0).max(0.2);
            let mut m = Mesh::default();
            let (mut i, mut left) = (0u32, 0.0);
            for (s, q) in map.windows(2).zip(pts.windows(2)) {
                let len = (s[0][0] - s[1][0]).hypot(s[0][1] - s[1][1]);
                let side = (q[1] - q[0]).normalized().rot90();
                let mut at = left;
                while at < len {
                    let c0 = q[0].lerp(q[1], at / len) + side * (noise(i, 1) - 0.5) * w;
                    let k = w * (0.10 + 0.16 * noise(i, 2));
                    m.add_colored_rect(Rect::from_center_size(c0, Vec2::splat(k.max(0.8))), c.gamma_multiply(0.35 + 0.65 * noise(i, 3)));
                    i += 1;
                    at += step;
                }
                left = at - len;
            }
            p.add(Shape::mesh(m));
        }
    }
}

/// 재고 있는 도형과 크기.
pub fn measuring(p: &Painter, f: Form, a: Pt, b: Pt, g: &Grid, to: impl Fn(Pt) -> Pos2) {
    let s = f.figure(a, b);
    let pts: Vec<Pos2> = s.outline().iter().map(|q| to(*q)).collect();
    if s.closed() { p.add(Shape::convex_polygon(pts[..pts.len() - 1].to_vec(), Color32::from_white_alpha(28), Stroke::NONE)); }
    p.add(Shape::line(pts.clone(), Stroke::new(5.0_f32, Color32::from_black_alpha(150))));
    p.add(Shape::line(pts, Stroke::new(2.5_f32, Color32::WHITE)));
    let (a2, b2) = (to(a), to(b));
    if f == Form::Circle { p.line_segment([a2, b2], Stroke::new(1.5_f32, Color32::WHITE)); }
    p.circle_filled(a2, 4.0, Color32::WHITE);
    tag(p, b2 + vec2(0.0, 14.0), &f.measure(a, b, g), TEXT);
}

/// 바탕이 깔린 이름표. 아래쪽 끝의 y를 돌려준다.
pub fn tag(p: &Painter, top: Pos2, s: &str, ink: Color32) -> f32 {
    let g = p.layout_no_wrap(s.to_string(), FontId::proportional(13.0), ink);
    let b = Align2::CENTER_TOP.anchor_size(top, g.size());
    p.rect_filled(b.expand2(vec2(6.0, 2.0)), 4.0, Color32::from_black_alpha(180));
    p.galley(b.min, g, ink);
    b.max.y + 2.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measures_every_shape() {
        let g = Grid::default();
        let m = |f: Form, b| f.measure([0.0, 0.0], b, &g);
        assert_eq!(m(Form::Line, [140.0, 0.0]), "10ft (2칸)");
        assert_eq!(m(Form::Rect, [140.0, 210.0]), "10ft × 15ft  넓이 150ft²");
        assert_eq!(m(Form::Circle, [0.0, 70.0]), "반지름 5ft  지름 10ft  넓이 79ft²");
        assert_eq!(m(Form::Cone, [210.0, 0.0]), "길이 15ft  끝 폭 15ft  넓이 112ft²");
    }
}
