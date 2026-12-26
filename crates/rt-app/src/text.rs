//! 맵 위의 글을 재고 그린다. 크기는 맵 픽셀이라 확대해도 함께 커진다.
use eframe::egui::{text::{LayoutJob, TextFormat}, *};
use rt_core::prop::{Align as Side, Face, Text};
use std::sync::Arc;

/// 글자 텍스처가 확대할 때마다 늘지 않도록 크기를 몇 단계로만 만들고 나머지는 늘이고 줄여 맞춘다.
const STEPS: [f32; 16] = [8.0, 10.0, 12.0, 14.0, 17.0, 20.0, 24.0, 28.0, 34.0, 40.0, 48.0, 58.0, 70.0, 84.0, 108.0, 140.0];

pub fn font(t: &Text, px: f32) -> FontId {
    FontId::new(px, match (t.face, t.bold) {
        (Face::Gothic, true) => FontFamily::Name("bold".into()),
        (Face::Gothic, false) => FontFamily::Proportional,
        (Face::Serif, _) => FontFamily::Name("serif".into()),
        (Face::Mono, _) => FontFamily::Name("mono".into()),
    })
}
pub fn side(t: &Text) -> Align { match t.align { Side::Left => Align::Min, Side::Center => Align::Center, Side::Right => Align::Max } }

fn galley(ctx: &Context, t: &Text, px: f32, ink: Color32) -> Arc<Galley> {
    let line = if t.underline { Stroke::new(px * 0.06, ink) } else { Stroke::NONE };
    let mut job = LayoutJob::single_section(t.text.clone(), TextFormat { font_id: font(t, px), color: ink, italics: t.italic, underline: line, ..Default::default() });
    job.halign = side(t);
    ctx.fonts(|f| f.layout_job(job))
}

/// 맵에서 차지하는 폭과 높이.
pub fn measure(ctx: &Context, t: &Text) -> [f32; 2] {
    let s = galley(ctx, t, 40.0, Color32::WHITE).size() * (t.size / 40.0);
    [s.x.clamp(4.0, 20_000.0), s.y.clamp(4.0, 20_000.0)]
}

/// `c`는 화면에서의 가운데.
pub fn paint(p: &Painter, t: &Text, c: Pos2, zoom: f32, angle: f32, alpha: f32) {
    let want = t.size * zoom;
    if want < 1.5 { return; }
    let px = STEPS.iter().copied().find(|s| *s >= want * 0.92).unwrap_or(STEPS[STEPS.len() - 1]);
    let k = want / px;
    let ink = Color32::from_rgb(t.color[0], t.color[1], t.color[2]).gamma_multiply(t.opacity * alpha);
    let g = galley(p.ctx(), t, px, ink);
    let mid = g.rect.center().to_vec2() * k;
    let a = angle.to_radians();
    let put = |off: Vec2| {
        let mut s = Shape::galley(Pos2::ZERO, g.clone(), ink);
        s.transform(emath::TSTransform::from_scaling(k));
        if let Shape::Text(s) = &mut s { (s.pos, s.angle) = (c + emath::Rot2::from_angle(a) * (off - mid), a); }
        p.add(s);
    };
    put(Vec2::ZERO);
    // 굵은 글꼴이 따로 없는 명조와 고정폭은 조금 어긋나게 겹쳐 굵게 보이게 한다.
    if t.bold && t.face != Face::Gothic { put(vec2(want * 0.03, 0.0)); }
}
