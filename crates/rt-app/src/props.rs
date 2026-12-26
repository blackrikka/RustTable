//! 맵 위의 물건: 그림 패널, 주사위, 카드 덱, 타이머, 글, 핀. 그리기와 설정 창.
use crate::{assets::{Assets, Img}, ink::tag, library::Slot, table::Table, text, theme::*};
use eframe::egui::*;
use rt_core::{prop::{Prop, PropAct, PropKind, Shelf, DICE, NO_ASSET}, table::{AssetHash, Layer, Player, Pt}};
use rt_net::proto::ClientMsg;
use std::time::{Duration, Instant};

/// 받은 시각을 함께 두어 타이머를 화면마다 똑같이 흘린다.
#[derive(Clone)]
pub struct Placed { pub prop: Prop, pub since: Instant }

impl Placed {
    pub fn left(&self) -> f32 {
        match self.prop.kind { PropKind::Timer { left, running, .. } => (left - if running { self.since.elapsed().as_secs_f32() } else { 0.0 }).max(0.0), _ => 0.0 }
    }
}

pub fn clock(s: f32) -> String {
    let s = s.max(0.0).ceil() as u32;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{:02}:{:02}", s / 60, s % 60) }
}

fn turn(v: Vec2, deg: f32) -> Vec2 { emath::Rot2::from_angle(deg.to_radians()) * v }

/// 맵 좌표의 점이 물건 안에 있는가.
pub fn inside(x: &Prop, at: Pos2) -> bool {
    let d = turn(at - Pos2::from(x.pos), -x.angle);
    d.x.abs() <= x.size[0] / 2.0 && d.y.abs() <= x.size[1] / 2.0
}
/// 돌려 놓은 물건의 네 꼭짓점.
pub fn corners(x: &Prop) -> [Pos2; 4] {
    let h = Vec2::from(x.size) / 2.0;
    [vec2(-h.x, -h.y), vec2(h.x, -h.y), vec2(h.x, h.y), vec2(-h.x, h.y)].map(|v| Pos2::from(x.pos) + turn(v, x.angle))
}
/// 종류에 맞는 이름.
pub fn title_of(x: &Prop) -> String {
    if !x.name.is_empty() { return x.name.clone(); }
    match &x.kind {
        PropKind::Image { deck: Some(_), .. } => "카드".into(),
        PropKind::Image { .. } if x.page.is_none() => "스크린 패널".into(),
        PropKind::Image { .. } => "마커 패널".into(),
        PropKind::Dice { sides, .. } => format!("d{sides}"),
        PropKind::Deck { .. } => "카드 덱".into(),
        PropKind::Timer { .. } => "타이머".into(),
        PropKind::Text(t) => first_line(&t.text).unwrap_or("글".into()),
        PropKind::Pin { text, .. } => first_line(text).unwrap_or("핀".into()),
    }
}
fn first_line(s: &str) -> Option<String> { s.lines().map(str::trim).find(|l| !l.is_empty()).map(|l| l.chars().take(24).collect()) }
pub fn icon_of(x: &Prop) -> Icon {
    match x.kind {
        PropKind::Image { deck: Some(_), .. } | PropKind::Deck { .. } => Icon::Cards,
        PropKind::Image { .. } => Icon::Image,
        PropKind::Dice { .. } => Icon::DicePlus,
        PropKind::Timer { .. } => Icon::Clock,
        PropKind::Text(_) => Icon::Text,
        PropKind::Pin { .. } => Icon::Pin,
    }
}
/// 장면에 속한 그림과 글은 토큰처럼 시야에 가려진다.
pub fn under_fog(x: &Prop) -> bool { x.layer == Layer::Map || (x.page.is_some() && matches!(x.kind, PropKind::Image { deck: None, .. } | PropKind::Text(_))) }

fn face(p: &Painter, assets: &Assets, h: Option<AssetHash>, c: Pos2, size: Vec2, angle: f32, alpha: f32) {
    let r = Rect::from_center_size(c, size);
    let rot = emath::Rot2::from_angle(angle.to_radians());
    let quad = |m: &mut Mesh| m.rotate(rot, c);
    let plate = |fill: Color32| {
        let mut m = Mesh::default();
        m.add_colored_rect(r, fill.gamma_multiply(alpha));
        quad(&mut m);
        p.add(Shape::mesh(m));
        let v: Vec<Pos2> = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()].map(|q| c + rot * (q - c)).to_vec();
        p.add(Shape::line(v, Stroke::new(1.0_f32, EDGE.gamma_multiply(alpha))));
    };
    match h.filter(|h| *h != NO_ASSET).map(|h| assets.images.get(&h)) {
        Some(Some(Img::Ready(t))) => {
            let mut m = Mesh::with_texture(t.id());
            m.add_rect_with_uv(r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE.gamma_multiply(alpha));
            quad(&mut m);
            p.add(Shape::mesh(m));
        }
        Some(Some(Img::Failed)) => { plate(INK); p.text(c, Align2::CENTER_CENTER, "NO IMAGE", FontId::proportional(12.0), MUTED); }
        Some(_) => { plate(INK); p.text(c, Align2::CENTER_CENTER, "받는 중", FontId::proportional(12.0), MUTED); }
        // 뒷면 그림을 정하지 않은 카드.
        None => { plate(Color32::from_rgb(0x4a, 0x2c, 0x2a)); let k = size.min_elem() * 0.18; p.add(Shape::convex_polygon([vec2(0.0, -k), vec2(k, 0.0), vec2(0.0, k), vec2(-k, 0.0)].map(|v| c + rot * v).to_vec(), AMBER.gamma_multiply(0.75 * alpha), Stroke::NONE)); }
    }
}

/// `c`와 `zoom`은 화면에서의 중심과 배율, `alpha`는 레이어를 구분하는 진하기.
#[allow(clippy::too_many_arguments)]
pub fn paint(p: &Painter, x: &Placed, c: Pos2, zoom: f32, assets: &Assets, near: bool, rolling: bool, alpha: f32) {
    let (q, size) = (&x.prop, Vec2::from(x.prop.size) * zoom);
    if !Rect::from_center_size(c, Vec2::splat(size.length() + 40.0)).intersects(p.clip_rect()) { return; }
    let font = |k: f32| bold(((size.min_elem() * k / 4.0).round() * 4.0).clamp(8.0, 160.0));
    match &q.kind {
        PropKind::Text(t) => return text::paint(p, t, c, zoom, q.angle, alpha),
        PropKind::Pin { color, .. } => {
            let ink = Color32::from_rgb(color[0], color[1], color[2]).gamma_multiply(alpha);
            // 뾰족한 끝이 찍은 자리를 가리킨다.
            let (r, tip) = (size.x * 0.4, c + vec2(0.0, size.y / 2.0));
            let head = pos2(c.x, c.y - size.y / 2.0 + r);
            p.add(Shape::ellipse_filled(tip, vec2(r * 0.55, r * 0.2), Color32::from_black_alpha((90.0 * alpha) as u8)));
            p.add(Shape::convex_polygon(vec![head + vec2(-r * 0.86, r * 0.5), head + vec2(r * 0.86, r * 0.5), tip], ink, Stroke::NONE));
            p.circle(head, r, ink, Stroke::new((r * 0.12).max(1.0), Color32::from_white_alpha((150.0 * alpha) as u8)));
            p.circle_filled(head, r * 0.38, Color32::WHITE.gamma_multiply(alpha));
            if near { tag(p, tip + vec2(0.0, 4.0), &title_of(q), TEXT); }
            return;
        }
        PropKind::Image { front, back, up, .. } => face(p, assets, if *up { Some(*front) } else { *back }, c, size, q.angle, alpha),
        PropKind::Dice { sides, value } => {
            let r = size.min_elem() / 2.0;
            let n = |k: usize, a0: f32| (0..k).map(|i| c + turn(Vec2::angled((a0 + i as f32 * 360.0 / k as f32).to_radians()) * r, q.angle)).collect::<Vec<_>>();
            let v = match sides { 4 => n(3, -90.0), 6 => n(4, 45.0), 8 => n(4, 0.0), 10 => n(6, 0.0), 12 => n(5, -90.0), 20 => n(6, 30.0), _ => n(24, 0.0) };
            let mid = if *sides == 4 { c + turn(vec2(0.0, r * 0.12), q.angle) } else { c };
            p.add(Shape::convex_polygon(v, Color32::from_rgb(0x8d, 0x2b, 0x22).gamma_multiply(alpha), Stroke::new((r * 0.06).max(1.5), AMBER.gamma_multiply(alpha))));
            p.text(mid, Align2::CENTER_CENTER, if rolling && x.since.elapsed() < Duration::from_secs(6) { "?".into() } else { value.to_string() }, font(if *value > 99 { 0.32 } else { 0.42 }), Color32::WHITE);
            tag(p, c + vec2(0.0, r + 4.0), &if q.name.is_empty() { format!("d{sides}") } else { format!("{} (d{sides})", q.name) }, TEXT);
            return;
        }
        PropKind::Deck { cards, back, up } => {
            let depth = cards.len().min(4);
            for i in (1..depth).rev() { face(p, assets, *back, c + turn(vec2(1.0, 1.0) * i as f32 * (2.0 * zoom).clamp(1.5, 5.0), q.angle), size, q.angle, alpha); }
            match cards.last() {
                Some(t) => face(p, assets, if *up { Some(t.front) } else { *back }, c, size, q.angle, alpha),
                None => {
                    let v = corners(q).map(|v| c + (v - Pos2::from(q.pos)) * zoom);
                    p.extend(Shape::dashed_line(&[v[0], v[1], v[2], v[3], v[0]], Stroke::new(2.0_f32, MUTED), 6.0, 5.0));
                    p.text(c, Align2::CENTER_CENTER, "빈 덱", FontId::proportional(13.0), TEXT);
                }
            }
            tag(p, c + vec2(0.0, size.y / 2.0 + 6.0), &format!("{} · {}장", title_of(q), cards.len()), TEXT);
            return;
        }
        PropKind::Timer { total, running, .. } => {
            let left = x.left();
            let r = Rect::from_center_size(c, size);
            let hot = left <= 10.0 && (*running || left <= 0.0);
            p.rect(r, 4.0, INK.gamma_multiply(0.86 * alpha), Stroke::new(2.0_f32, if hot { RED } else if *running { AMBER } else { EDGE }));
            let bar = Rect::from_min_max(pos2(r.min.x + 4.0, r.max.y - (size.y * 0.1).max(4.0) - 2.0), r.max - vec2(4.0, 4.0));
            p.rect_filled(bar, 1.0, RAISED);
            p.rect_filled(Rect::from_min_size(bar.min, vec2(bar.width() * (left / total).clamp(0.0, 1.0), bar.height())), 1.0, if hot { RED } else { AMBER });
            let k = if left >= 3600.0 { 0.42 } else { 0.58 };
            p.text(c - vec2(0.0, size.y * 0.06), Align2::CENTER_CENTER, clock(left), bold(((size.y * k).min(size.x * 0.3) / 2.0).round().clamp(4.0, 80.0) * 2.0), if hot { RED_TEXT } else { TEXT });
            if !q.name.is_empty() { tag(p, c + vec2(0.0, size.y / 2.0 + 5.0), &q.name, TEXT); }
            if *running { p.ctx().request_repaint_after(Duration::from_millis(100)); }
            return;
        }
    }
    if near { tag(p, c + vec2(0.0, corners(q).iter().map(|v| (v.y - q.pos[1]) * zoom).fold(0.0, f32::max) + 6.0), &title_of(q), if q.hidden() { MUTED } else { TEXT }); }
}

/// 지금 할 수 있는 일들. 더블클릭하면 첫 번째 것을 한다.
pub fn actions(x: &Placed) -> Vec<(PropAct, &'static str)> {
    match &x.prop.kind {
        PropKind::Image { back: Some(_), .. } => vec![(PropAct::Flip, "뒤집기")],
        PropKind::Image { .. } => vec![],
        PropKind::Dice { .. } => vec![(PropAct::Roll, "굴리기")],
        PropKind::Deck { .. } => vec![(PropAct::Draw, "뽑기"), (PropAct::Shuffle, "섞기"), (PropAct::Flip, "뒤집기"), (PropAct::Gather, "모으기")],
        PropKind::Timer { running, .. } => vec![if *running { (PropAct::Pause, "멈춤") } else { (PropAct::Start, "시작") }, (PropAct::Reset, "초기화")],
        PropKind::Text(_) | PropKind::Pin { .. } => vec![],
    }
}

impl Table {
    pub fn add_prop(&mut self, kind: PropKind, name: String, size: Pt, open: bool, at: Option<Pt>) {
        // 맵이 크면 함께 키워 화면에서 비슷한 크기로 보이게 한다.
        let k = (self.scene.size[0] / 32.0).clamp(1.0, 4.0);
        let size = size.map(|s| s * k);
        let mid = self.board.middle();
        let mut pos = at.unwrap_or(mid.into());
        // 같은 자리에 겹쳐 놓지 않는다.
        let taken = |p: Pt| self.props.values().any(|x| (0..2).all(|i| (x.prop.pos[i] - p[i]).abs() < (x.prop.size[i] + size[i]) * 0.5));
        if at.is_none() {
            let step = self.scene.unit * k;
            let spots = (0..60).map(|i| [mid.x + (i % 10 + 1) as f32 / 2.0 * step * if i % 2 == 0 { 2.0 } else { -2.0 }, mid.y + (i / 10) as f32 * 2.0 * step]);
            if taken(pos) { pos = spots.into_iter().find(|p| !taken(*p)).unwrap_or([pos[0] + step * 0.5, pos[1] + step * 0.5]); }
        }
        let page = if matches!(kind, PropKind::Image { .. }) && self.library.slot == Slot::Screen { None } else { Some(self.page) };
        let edit = matches!(kind, PropKind::Deck { .. } | PropKind::Dice { .. } | PropKind::Timer { .. });
        self.new_prop(Prop { id: 0, page, name: name.chars().take(60).collect(), pos, size, angle: 0.0, order: 0, locked: false, layer: Layer::Token, owner: String::new(), open, kind }, edit);
    }
    /// 지금 다루는 레이어의 맨 위에 놓는다. `edit`이면 놓자마자 설정 창을 연다.
    pub fn new_prop(&mut self, p: Prop, edit: bool) {
        let layer = self.active_layer();
        self.board.want_prop = Some(edit);
        self.send(ClientMsg::PutProp(Prop { layer, order: self.edge(layer, true), ..p }));
    }

    /// 고친 것을 화면에 먼저 반영하고 보낸다.
    pub fn put_prop(&mut self, p: Prop) {
        self.board.prop_edit = Some((p.id, Instant::now()));
        if let Some(x) = self.props.get_mut(&p.id) { x.prop = p.clone(); }
        self.send(ClientMsg::PutProp(p));
    }

    /// 물건의 설정 창. 고치는 대로 바로 반영된다.
    pub fn prop_window(&mut self, ctx: &Context, me: &Player) {
        let Some(x) = self.prop_win.and_then(|i| self.props.get(&i)).filter(|x| x.prop.mine(me)).cloned() else { self.prop_win = None; return };
        let (old, id) = (x.prop.clone(), x.prop.id);
        let mut p = old.clone();
        let mut open = true;
        let at = self.board.free();
        Window::new("오브젝트 설정").id(Id::new("prop_settings")).open(&mut open).collapsible(false).resizable(false).default_pos(at.right_top() + vec2(-330.0, 16.0)).show(ctx, |ui| {
            ui.set_width(290.0);
            ui.push_id(id, |ui| self.prop_editor(ui, &x, &mut p, me));
        });
        if p != old && self.prop_win.is_some() {
            if let (PropKind::Timer { total, left, running }, PropKind::Timer { total: t, .. }) = (&mut p.kind, &old.kind) { if total != t { (*left, *running) = (*total, false); } }
            self.put_prop(p);
        }
        if !open { self.prop_win = None; }
    }

    fn prop_editor(&mut self, ui: &mut Ui, x: &Placed, p: &mut Prop, me: &Player) {
            let (old, id) = (x.prop.clone(), x.prop.id);
            if !matches!(p.kind, PropKind::Text(_) | PropKind::Pin { .. }) {
                let hint = title_of(&Prop { name: String::new(), ..p.clone() });
                field(ui, "이름", &mut p.name, &hint, false);
                ui.horizontal(|ui| {
                    let u = self.scene.unit;
                    for (v, l) in p.size.iter_mut().zip(["폭 ", "높이 "]) {
                        let mut c = *v / u;
                        if ui.add(DragValue::new(&mut c).range(0.1..=200.0).speed(0.05).max_decimals(2).prefix(l)).changed() { *v = (c * u).clamp(4.0, 20_000.0); }
                    }
                    ui.add(DragValue::new(&mut p.angle).speed(1.0).max_decimals(0).suffix("°").prefix("회전 "));
                });
            }
            if me.gm {
                switch(ui, &mut p.locked, "위치 고정", "끌어도 움직이지 않습니다. 오른쪽 클릭으로 풉니다.");
                if !matches!(p.kind, PropKind::Text(_) | PropKind::Pin { .. }) { switch(ui, &mut p.open, "플레이어도 사용", "플레이어가 옮기고, 굴리고, 뽑고, 뒤집을 수 있습니다"); }
                let mut all = p.page.is_none();
                if switch(ui, &mut all, "모든 페이지에 표시", "") { p.page = (!all).then_some(self.page); }
            }
            match &mut p.kind {
                PropKind::Text(_) => { if ui.button("글 고치기").clicked() { self.board.rewrite(&old, me); } }
                PropKind::Pin { color, text } => {
                    ui.horizontal(|ui| { ui.label(muted("색")); ui.color_edit_button_srgb(color); });
                    ui.label(muted("마우스를 올리면 보이는 글"));
                    ui.add(TextEdit::multiline(text).desired_rows(3).desired_width(f32::INFINITY).char_limit(500));
                }
                PropKind::Image { up, back, .. } => {
                    ui.horizontal(|ui| {
                        if ui.button("앞면 그림").clicked() { self.open_library(if old.page.is_none() { Shelf::Screen } else { Shelf::Marker }, Slot::CardFront(id)); }
                        if ui.button("뒷면 그림").clicked() { self.open_library(Shelf::ScreenBack, Slot::CardBack(id)); }
                        if back.is_some() && ui.button("뒷면 빼기").clicked() { (*back, *up) = (None, true); }
                    });
                }
                PropKind::Dice { sides, value } => {
                    ui.horizontal(|ui| {
                        ui.label(muted("주사위"));
                        ComboBox::from_id_salt("sides").width(70.0).selected_text(format!("d{sides}")).show_ui(ui, |ui| for d in DICE { if ui.selectable_value(sides, d, format!("d{d}")).clicked() { *value = d; } });
                        ui.label(muted("눈금"));
                        ui.add(DragValue::new(value).range(1..=*sides));
                    });
                }
                PropKind::Timer { total, .. } => {
                    let t = *total as u32;
                    let (mut h, mut m, mut s) = (t / 3600, t / 60 % 60, t % 60);
                    ui.horizontal(|ui| {
                        ui.label(muted("시간"));
                        ui.add(DragValue::new(&mut h).range(0..=99).suffix("시간"));
                        ui.add(DragValue::new(&mut m).range(0..=59).suffix("분"));
                        ui.add(DragValue::new(&mut s).range(0..=59).suffix("초"));
                    });
                    let n = (h * 3600 + m * 60 + s).max(1);
                    if n != t { *total = n as f32; }
                }
                PropKind::Deck { cards, back, .. } => {
                    ui.horizontal(|ui| {
                        if ui.button("카드 추가").on_hover_text("라이브러리에서 더블 클릭할 때마다 한 장씩 들어갑니다").clicked() { self.open_library(Shelf::Screen, Slot::Deck(id)); }
                        if ui.button("뒷면 그림").clicked() { self.open_library(Shelf::ScreenBack, Slot::DeckBack(id)); }
                        if back.is_some() && ui.button("뒷면 빼기").clicked() { *back = None; }
                    });
                    if cards.is_empty() { ui.label(muted("아직 카드가 없습니다.")); }
                    let list = cards.clone();
                    ScrollArea::vertical().id_salt("cards").max_height(170.0).show(ui, |ui| for (i, c) in list.iter().enumerate().rev() {
                        ui.horizontal(|ui| {
                            if icon_button(ui, Icon::Close, "덱에서 빼기", false).clicked() { self.send(ClientMsg::ActProp(id, PropAct::Remove(i as u32))); }
                            ui.add(Label::new(format!("{}. {}", list.len() - i, c.name)).truncate());
                        });
                    });
                }
            }
            ui.horizontal_wrapped(|ui| {
                for (a, n) in actions(x) { if ui.button(n).clicked() { self.send(ClientMsg::ActProp(id, a)); } }
                if danger(ui, "삭제").clicked() { self.send(ClientMsg::RemoveProp(id)); self.prop_win = None; }
            });
    }
}
