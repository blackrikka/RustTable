//! 비, 눈, 안개. 시각만으로 위치를 계산하므로 저장할 상태가 없다.
use eframe::egui::*;
use rt_core::table::Weather;

fn hash(i: u32, k: u32) -> f32 {
    let mut x = i.wrapping_mul(0x9e37_79b9) ^ k.wrapping_mul(0x85eb_ca6b);
    x = (x ^ (x >> 15)).wrapping_mul(0x2c1b_3c6d);
    ((x ^ (x >> 12)) & 0xffff) as f32 / 65535.0
}

pub fn paint(p: &Painter, area: Rect, w: Weather, t: f32) {
    if w == Weather::Clear || !area.is_positive() { return; }
    let p = p.with_clip_rect(area);
    let (size, amount) = (area.size(), (area.area() / 700_000.0).clamp(0.2, 2.0));
    let at = |x: f32, y: f32| area.min + vec2(x.rem_euclid(1.0) * size.x, y.rem_euclid(1.0) * (size.y + 60.0) - 30.0);
    match w {
        Weather::Rain => for i in 0..(280.0 * amount) as u32 {
            let depth = 0.5 + hash(i, 2) * 0.5;
            let y = hash(i, 1) + t * 1300.0 * depth / size.y;
            let a = at(hash(i, 0) - t * 0.03 + y.floor() * 0.37, y);
            p.line_segment([a, a + vec2(-3.0, 22.0) * depth], Stroke::new(1.3 * depth, Color32::from_rgba_unmultiplied(190, 214, 235, (120.0 * depth) as u8)));
        },
        Weather::Snow => for i in 0..(220.0 * amount) as u32 {
            let depth = 0.4 + hash(i, 2) * 0.6;
            let y = hash(i, 1) + t * 70.0 * depth / size.y;
            let sway = (t * (0.6 + hash(i, 3)) + i as f32).sin() * 14.0;
            p.circle_filled(at(hash(i, 0) + y.floor() * 0.37, y) + vec2(sway, 0.0), 2.6 * depth, Color32::from_white_alpha((190.0 * depth) as u8));
        },
        Weather::Fog => for i in 0..16 {
            let r = size.max_elem() * (0.18 + hash(i, 2) * 0.16);
            let c = area.min + vec2((hash(i, 0) + t * 0.008 * (0.5 + hash(i, 3))).rem_euclid(1.0) * (size.x + 2.0 * r) - r, hash(i, 1) * size.y);
            p.add(soft_disc(c, r, Color32::from_rgba_unmultiplied(205, 212, 214, 46)));
        },
        Weather::Clear => {}
    }
}

fn soft_disc(c: Pos2, r: f32, color: Color32) -> Shape {
    let mut m = Mesh::default();
    m.colored_vertex(c, color);
    for (k, a) in [(0.55, 0.62), (1.0, 0.0)] {
        for i in 0..32 { m.colored_vertex(c + Vec2::angled(i as f32 / 32.0 * std::f32::consts::TAU) * r * k, color.gamma_multiply(a)); }
    }
    for i in 0..32 {
        let j = (i + 1) % 32;
        m.add_triangle(0, 1 + i, 1 + j);
        m.add_triangle(1 + i, 33 + i, 33 + j);
        m.add_triangle(1 + i, 33 + j, 1 + j);
    }
    Shape::mesh(m)
}
