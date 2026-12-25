//! 맵과 토큰을 그리고 마우스 도구로 다루는 판.
use crate::{assets::{Assets, Img}, fog::{Beam, Fog, Frame as FogFrame, Sight}, theme::*, weather};
use eframe::egui::*;
use rt_core::{sight, table::{Drawing, GridKind, ItemId, Layer, Light, Player, Pt, Scene, Shape as Figure, Token, TokenId, Wall, WallKind, MAX_COORD, MAX_STROKE}, tracker::Tracker};
use rt_net::proto::ClientMsg;
use std::{collections::{HashMap, HashSet}, sync::Arc, time::{Duration, Instant}};

/// 드래그 중 위치를 보내는 간격.
const SEND_EVERY: Duration = Duration::from_millis(40);

#[derive(Clone, Copy, PartialEq)]
pub enum Tool { Select, Measure, Ping, Pen, Line, Circle, Cone, Erase, Wall, Door, Window, Light }

const TOOLS: [(Tool, &str, &str); 12] = [
    (Tool::Select, "선택", "토큰을 고르고 끌어 옮깁니다. GM은 고른 레이어의 토큰만 잡고, 문을 눌러 여닫습니다."),
    (Tool::Measure, "측정", "끌어서 거리를 잽니다"),
    (Tool::Ping, "핑", "누른 곳을 모두에게 알립니다"),
    (Tool::Pen, "펜", "끌어서 자유롭게 그립니다"),
    (Tool::Line, "직선", "끌어서 직선 범위를 그립니다"),
    (Tool::Circle, "원", "가운데에서 끌어 원형 범위를 그립니다"),
    (Tool::Cone, "원뿔", "시작점에서 끌어 원뿔 범위를 그립니다"),
    (Tool::Erase, "지우개", "내 그림을 눌러 지웁니다. GM은 벽과 조명도 지웁니다."),
    (Tool::Wall, "벽", "모서리를 차례로 누릅니다. 오른쪽 클릭으로 끝냅니다. Alt를 누르면 격자에 붙지 않습니다."),
    (Tool::Door, "문", "양 끝을 누릅니다"),
    (Tool::Window, "창문", "양 끝을 누릅니다. 보이지만 지나갈 수 없습니다."),
    (Tool::Light, "조명", "누른 곳에 빛을 놓습니다"),
];

/// 숫자 줄의 왼쪽부터 도구 순서대로 붙는 단축키.
const KEYS: [(Key, &str); 12] = [
    (Key::Num1, "1"), (Key::Num2, "2"), (Key::Num3, "3"), (Key::Num4, "4"), (Key::Num5, "5"), (Key::Num6, "6"),
    (Key::Num7, "7"), (Key::Num8, "8"), (Key::Num9, "9"), (Key::Num0, "0"), (Key::Minus, "-"), (Key::Equals, "="),
];

/// GM이 골라 다루는 레이어와 단축키.
pub const LAYERS: [(Layer, &str, &str, &str); 3] = [
    (Layer::Map, "맵", "Q", "플레이어는 보기만 하고 만질 수 없습니다"),
    (Layer::Token, "토큰", "W", "누구나 옮기고 고칠 수 있습니다"),
    (Layer::Gm, "GM", "E", "GM에게만 보입니다"),
];

/// 판에서 눌렀지만 다른 패널이 처리할 일.
pub enum Ask { Edit(TokenId), Fight(TokenId), NewToken(Pt) }

#[derive(Clone, Copy, PartialEq)]
enum Held { Token(TokenId), Light(ItemId) }

struct Drag { what: Held, grab: Vec2, pos: Pt, last_sent: Pt, sent: Instant }

pub struct Board {
    /// 화면 중앙에 보이는 맵 좌표.
    pub center: Pos2,
    zoom: f32,
    pub tool: Tool,
    drag: Option<Drag>,
    /// 측정과 그림에서 끌고 있는 점들.
    stroke: Vec<Pos2>,
    wall_from: Option<Pos2>,
    /// 다른 사람이 옮긴 토큰을 부드럽게 따라가게 하는 표시 위치.
    shown: HashMap<TokenId, Pos2>,
    pub selected: Option<TokenId>,
    pub light: Option<ItemId>,
    pub color: [u8; 3],
    /// GM이 지금 다루는 레이어. 다른 레이어의 토큰은 눌러도 잡히지 않는다.
    pub layer: Layer,
    /// GM 화면에서 잠시 감춘 레이어.
    pub hidden: HashSet<Layer>,
    gm: bool,
    /// GM이 플레이어가 보는 모습을 확인하는 중인가.
    pub preview: bool,
    fit_wanted: bool,
    pings: Vec<(String, Pos2, Instant)>,
    fog: Fog,
    scene_no: u64,
    rev: u64,
    sight: Option<(u64, bool, Option<TokenId>, Arc<Sight>, Arc<HashSet<TokenId>>)>,
    pub effects: bool,
    pub ask: Option<Ask>,
    /// 오른쪽 메뉴를 연 자리와 그 아래의 토큰.
    menu: (Pos2, Option<TokenId>),
}

impl Default for Board {
    fn default() -> Self {
        Board {
            center: Pos2::ZERO, zoom: 1.0, tool: Tool::Select, drag: None, stroke: vec![], wall_from: None, shown: HashMap::new(), selected: None, light: None,
            color: [201, 74, 48], layer: Layer::Token, hidden: HashSet::new(), gm: false, preview: false, fit_wanted: true, pings: vec![], fog: Fog::default(), scene_no: 0, rev: 0, sight: None, effects: true, ask: None, menu: (Pos2::ZERO, None),
        }
    }
}

const FULL_UV: Rect = Rect { min: pos2(0.0, 0.0), max: pos2(1.0, 1.0) };
fn radius(t: &Token, s: &Scene) -> f32 { t.cells * s.grid.cell * 0.5 }
fn color(c: [u8; 3]) -> Color32 { Color32::from_rgb(c[0], c[1], c[2]) }
fn clamp(p: Pos2) -> Pt { [p.x.clamp(-MAX_COORD, MAX_COORD), p.y.clamp(-MAX_COORD, MAX_COORD)] }

impl Board {
    pub fn fit(&mut self) { self.fit_wanted = true; }
    /// 시야에 영향을 주는 것이 바뀌었음을 알린다.
    pub fn touch(&mut self) { self.rev += 1; }
    /// 다른 장면으로 바뀌었다.
    pub fn new_scene(&mut self) {
        self.scene_no += 1;
        self.touch();
        self.fit();
        self.shown.clear();
        (self.drag, self.selected, self.light, self.wall_from) = (None, None, None, None);
    }
    pub fn use_layer(&mut self, l: Layer) {
        if self.layer != l { (self.layer, self.selected, self.drag) = (l, None, None); }
        self.hidden.remove(&l);
    }
    pub fn ping(&mut self, by: String, at: Pt) { self.pings.push((by, at.into(), Instant::now())); }

    pub fn show(&mut self, ui: &mut Ui, scene: &Scene, assets: &Assets, tracker: &Tracker, me: &Player) -> Vec<ClientMsg> {
        let (rect, resp) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        self.gm = me.gm;
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, FIELD);

        let map_size = scene.map.as_ref().map(|m| vec2(m.size[0] as f32, m.size[1] as f32));
        if std::mem::take(&mut self.fit_wanted) {
            if let Some(s) = map_size {
                self.center = (s * 0.5).to_pos2();
                self.zoom = (rect.width() / s.x).min(rect.height() / s.y).clamp(0.02, 8.0) * 0.96;
            }
        }
        let mut out = vec![];
        self.navigate(ui, &resp, rect);
        self.use_tool(ui, &resp, rect, scene, me, &mut out);

        let map_rect = map_size.map(|s| Rect::from_min_max(self.to_screen(rect, Pos2::ZERO), self.to_screen(rect, s.to_pos2())));
        if let (Some(m), Some(r)) = (&scene.map, map_rect) {
            match assets.images.get(&m.asset) {
                Some(Img::Ready(t)) => { painter.image(t.id(), r, FULL_UV, Color32::WHITE); }
                state => {
                    painter.rect_filled(r, 0.0, INK);
                    let text = match state {
                        Some(Img::Failed) => "맵 이미지를 읽을 수 없습니다".to_string(),
                        Some(Img::Loading(p)) => format!("맵 받는 중 {:.0}%", p * 100.0),
                        _ => "맵 받는 중".to_string(),
                    };
                    painter.text(r.intersect(rect).center(), Align2::CENTER_CENTER, text, bold(16.0), TEXT);
                }
            }
        }
        // 빈 판에서는 안내 문구만 보인다.
        if scene.grid.show && (scene.map.is_some() || !scene.tokens.is_empty()) { self.grid(&painter, rect, map_rect, scene); }

        self.look(scene, me);
        let (sight, seen) = self.sight.as_ref().map(|s| (s.3.clone(), s.4.clone())).unwrap();
        for (_, d) in &scene.drawings { self.drawing(&painter, rect, scene, d); }
        let seen = sight.masked.then_some(&*seen);
        self.tokens(ui, &painter, rect, scene, assets, tracker, me, seen, resp.hover_pos(), false);
        for w in scene.walls.values() {
            if let WallKind::Door { open } = w.kind { self.door(&painter, rect, w, open); }
        }
        if sight.masked || !sight.daylight {
            let o = self.to_map(rect, rect.min);
            self.fog.paint(&painter, rect, sight, FogFrame { scene: self.scene_no, rev: self.rev, origin: o.into(), zoom: self.zoom, map: map_size.map(|s| s.into()) });
        }
        self.tokens(ui, &painter, rect, scene, assets, tracker, me, seen, resp.hover_pos(), true);
        if self.effects {
            weather::paint(&painter, map_rect.map_or(rect, |m| m.intersect(rect)), scene.weather, ui.input(|i| i.time) as f32);
            if scene.weather != rt_core::table::Weather::Clear { ui.ctx().request_repaint_after(Duration::from_millis(30)); }
        }
        if me.gm && !self.preview { self.gm_marks(&painter, rect, scene); }
        self.preview_tool(ui, &painter, rect, scene, resp.hover_pos());
        self.show_pings(&painter, rect);
        if self.tool == Tool::Select { resp.context_menu(|ui| self.menu(ui, scene, me, &mut out)); }
        self.zoom_buttons(ui, rect);
        if me.gm { self.layer_buttons(ui, rect, scene); }
        out
    }

    /// 토큰을 오른쪽 클릭하면 서랍을 열지 않고도 자주 하는 일을 할 수 있다.
    fn menu(&mut self, ui: &mut Ui, scene: &Scene, me: &Player, out: &mut Vec<ClientMsg>) {
        ui.set_min_width(170.0);
        let (at, id) = self.menu;
        let mut done = false;
        let mut item = |ui: &mut Ui, s: RichText| { let c = ui.add_sized([ui.available_width(), 30.0], Button::new(s)).clicked(); done |= c; c };
        if let Some(t) = id.and_then(|id| scene.tokens.get(&id)).filter(|_| me.gm) {
            ui.label(heading(&t.name));
            if item(ui, "속성 고치기".into()) { self.ask = Some(Ask::Edit(t.id)); }
            if item(ui, "전투에 넣기".into()) { self.ask = Some(Ask::Fight(t.id)); }
            for (l, name, ..) in LAYERS.iter().filter(|l| l.0 != t.layer) {
                let tail = if *l == Layer::Gm { " (숨기기)" } else { "" };
                if item(ui, format!("{name} 레이어로 옮기기{tail}").into()) { out.push(ClientMsg::PutToken(Token { layer: *l, ..t.clone() })); self.selected = None; }
            }
            if item(ui, "똑같이 하나 더".into()) { out.push(ClientMsg::PutToken(Token { id: 0, pos: [t.pos[0] + t.cells.max(1.0) * scene.grid.cell, t.pos[1]], ..t.clone() })); }
            if item(ui, RichText::new("삭제").color(RED_TEXT)) { out.push(ClientMsg::RemoveToken(t.id)); }
        } else {
            if let Some(t) = id.and_then(|id| scene.tokens.get(&id)).filter(|t| !me.gm && t.movable_by(me)) { if item(ui, format!("{} 고치기", t.name).into()) { self.ask = Some(Ask::Edit(t.id)); } }
            if me.gm && item(ui, "여기에 새 토큰".into()) { self.ask = Some(Ask::NewToken(clamp(at))); }
            if item(ui, "여기를 알리기 (핑)".into()) { out.push(ClientMsg::MapPing(clamp(at))); }
            if item(ui, "맵 전체 보기".into()) { self.fit(); }
        }
        if done { ui.close_menu(); }
    }

    /// 판 왼쪽 위에서 다룰 레이어를 바로 바꾼다.
    fn layer_buttons(&mut self, ui: &mut Ui, rect: Rect, scene: &Scene) {
        let area = Rect::from_min_size(rect.left_top() + vec2(10.0, 10.0), vec2(330.0, 44.0));
        ui.allocate_new_ui(UiBuilder::new().max_rect(area).layout(Layout::left_to_right(Align::Center)), |ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            for (l, name, key, tip) in LAYERS {
                let n = scene.tokens.values().filter(|t| t.layer == l).count();
                let r = tile(ui, vec2(96.0, 42.0), &format!("{name} {n}"), "", self.layer == l);
                ui.painter().text(r.rect.left_top() + vec2(7.0, 3.0), Align2::LEFT_TOP, key, FontId::proportional(10.0), if self.layer == l { INK } else { MUTED });
                if r.on_hover_text(format!("{name} 레이어 다루기 ({key})\n{tip}")).clicked() { self.use_layer(l); }
            }
        });
    }

    fn zoom_buttons(&mut self, ui: &mut Ui, rect: Rect) {
        let area = Rect::from_min_size(rect.right_bottom() - vec2(150.0, 48.0), vec2(142.0, 40.0));
        ui.allocate_new_ui(UiBuilder::new().max_rect(area).layout(Layout::left_to_right(Align::Center)), |ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            for (name, f) in [("−", 1.0 / 1.25), ("+", 1.25)] {
                if tile(ui, vec2(38.0, 38.0), name, "", false).clicked() { self.zoom = (self.zoom * f).clamp(0.02, 8.0); }
            }
            if tile(ui, vec2(58.0, 38.0), "전체", "", false).on_hover_text("맵 전체 보기 (F)").clicked() { self.fit(); }
        });
    }

    /// 글자를 치고 있지 않을 때의 단축키.
    pub fn keys(&mut self, i: &InputState, scene: &Scene, me: &Player) -> Vec<ClientMsg> {
        for ((key, _), (tool, ..)) in KEYS.iter().zip(TOOLS).take(if me.gm { 12 } else { 8 }) {
            if i.key_pressed(*key) { (self.tool, self.wall_from) = (tool, None); }
        }
        if me.gm { for (k, l) in [Key::Q, Key::W, Key::E].iter().zip(LAYERS) { if i.key_pressed(*k) { self.use_layer(l.0); } } }
        if i.key_pressed(Key::F) { self.fit(); }
        let g = scene.grid.cell;
        let step = [(Key::ArrowLeft, -g, 0.0), (Key::ArrowRight, g, 0.0), (Key::ArrowUp, 0.0, -g), (Key::ArrowDown, 0.0, g)]
            .into_iter().filter(|(k, ..)| i.key_pressed(*k)).fold(Vec2::ZERO, |v, (_, x, y)| v + vec2(x, y));
        // 고른 토큰이 없으면 내 토큰이 하나뿐일 때 그것을 움직인다.
        let mut mine = scene.tokens.values().filter(|t| !me.gm && t.movable_by(me) && t.owned_by(me));
        let only = match (mine.next(), mine.next()) { (Some(t), None) => Some(t.id), _ => None };
        let Some(t) = self.selected.or(only).and_then(|id| scene.tokens.get(&id)).filter(|t| step != Vec2::ZERO && self.drag.is_none() && t.movable_by(me)) else { return vec![] };
        self.selected = Some(t.id);
        let to = clamp(Pos2::from(t.pos) + step);
        if !me.gm && scene.move_blocked(t.pos, to) { return vec![]; }
        vec![ClientMsg::MoveToken { id: t.id, pos: to, done: true }]
    }

    fn to_screen(&self, rect: Rect, p: Pos2) -> Pos2 { rect.center() + (p - self.center) * self.zoom }
    fn to_map(&self, rect: Rect, p: Pos2) -> Pos2 { self.center + (p - rect.center()) / self.zoom }

    fn navigate(&mut self, ui: &Ui, resp: &Response, rect: Rect) {
        let hand = !matches!(self.tool, Tool::Measure | Tool::Pen | Tool::Line | Tool::Circle | Tool::Cone);
        let pan = resp.dragged_by(PointerButton::Middle) || resp.dragged_by(PointerButton::Secondary)
            || (hand && resp.dragged_by(PointerButton::Primary) && self.drag.is_none() && !resp.drag_started());
        if pan { self.center -= resp.drag_delta() / self.zoom; }
        if let Some(p) = resp.hover_pos() {
            let f = ui.input(|i| i.zoom_delta() * (i.smooth_scroll_delta.y * 0.0035).exp());
            if f != 1.0 {
                // 마우스가 가리키는 지점을 고정한 채 확대한다.
                let before = self.to_map(rect, p);
                self.zoom = (self.zoom * f).clamp(0.02, 8.0);
                self.center += before - self.to_map(rect, p);
            }
        }
    }

    /// 지금 만질 수 있는 토큰인가. GM은 고른 레이어만, 플레이어는 토큰 레이어만 만진다.
    fn reachable(&self, t: &Token) -> bool { t.layer == if self.gm { self.layer } else { Layer::Token } }

    /// 위에 그려진 토큰부터 찾는다.
    fn hit(&self, scene: &Scene, at: Pos2, want: impl Fn(&Token) -> bool) -> Option<TokenId> {
        let hidden = self.sight.as_ref().filter(|s| s.3.masked).map(|s| s.4.clone());
        scene.tokens.values()
            .filter(|t| want(t) && !(self.gm && self.hidden.contains(&t.layer)) && hidden.as_ref().map_or(true, |s| s.contains(&t.id)))
            .filter(|t| at.distance(t.pos.into()) <= radius(t, scene).max(8.0 / self.zoom))
            .max_by_key(|t| (t.layer, t.id)).map(|t| t.id)
    }

    fn use_tool(&mut self, ui: &Ui, resp: &Response, rect: Rect, scene: &Scene, me: &Player, out: &mut Vec<ClientMsg>) {
        if ui.ctx().memory(|m| m.focused().is_none()) && ui.input(|i| i.key_pressed(Key::Escape)) {
            if self.wall_from.take().is_none() { self.tool = Tool::Select; }
        }
        let click = resp.clicked().then(|| resp.interact_pointer_pos()).flatten().map(|p| self.to_map(rect, p));
        if self.tool == Tool::Select {
            if let Some(p) = resp.interact_pointer_pos().map(|p| self.to_map(rect, p)) {
                let id = self.hit(scene, p, |t| self.reachable(t));
                if resp.secondary_clicked() {
                    self.menu = (p, id);
                    if id.is_some() { self.selected = id; }
                }
                if let (Some(id), true) = (id, resp.double_clicked()) { self.ask = Some(Ask::Edit(id)); }
            }
        }
        match self.tool {
            Tool::Select => {
                if let Some(at) = click { self.click(scene, at, me, out); }
                self.move_things(ui, resp, rect, scene, me, out);
            }
            Tool::Ping => if let Some(at) = click { out.push(ClientMsg::MapPing(clamp(at))); },
            Tool::Erase => if let Some(at) = click { self.erase(scene, at, me, out); },
            Tool::Light => if let Some(at) = click { out.push(ClientMsg::PutLight(0, Light { pos: clamp(at), radius: 6.0, color: [255, 214, 150] })); },
            Tool::Wall | Tool::Door | Tool::Window => {
                if resp.secondary_clicked() { self.wall_from = None; }
                let Some(at) = click.map(|p| self.wall_point(ui, scene, p)) else { return };
                let Some(from) = self.wall_from else { self.wall_from = Some(at); return };
                if from == at { self.wall_from = None; return; }
                let kind = match self.tool { Tool::Wall => WallKind::Wall, Tool::Door => WallKind::Door { open: false }, _ => WallKind::Window };
                out.push(ClientMsg::PutWall(0, Wall { a: clamp(from), b: clamp(at), kind }));
                // 벽은 이어서 그리고, 문과 창문은 하나씩 놓는다.
                self.wall_from = (self.tool == Tool::Wall).then_some(at);
            }
            Tool::Measure | Tool::Pen | Tool::Line | Tool::Circle | Tool::Cone => self.draw_tool(ui, resp, rect, out),
        }
    }

    fn draw_tool(&mut self, ui: &Ui, resp: &Response, rect: Rect, out: &mut Vec<ClientMsg>) {
        if resp.drag_started_by(PointerButton::Primary) {
            self.stroke = ui.input(|i| i.pointer.press_origin()).map(|p| self.to_map(rect, p)).into_iter().collect();
        }
        if self.stroke.is_empty() { return; }
        if let Some(p) = ui.input(|i| i.pointer.latest_pos()).map(|p| self.to_map(rect, p)) {
            if self.tool == Tool::Pen {
                if self.stroke.last().unwrap().distance(p) * self.zoom > 3.0 { self.stroke.push(p); }
            } else {
                self.stroke.truncate(1);
                self.stroke.push(p);
            }
        }
        if resp.dragged_by(PointerButton::Primary) { return; }
        let s = std::mem::take(&mut self.stroke);
        if s.len() < 2 { return; }
        let (a, b) = (clamp(s[0]), clamp(*s.last().unwrap()));
        let shape = match self.tool {
            Tool::Pen => {
                // 긴 선은 점을 고르게 솎아 보낸다.
                let step = s.len().div_ceil(MAX_STROKE - 1);
                let mut v: Vec<Pt> = s.iter().step_by(step).map(|p| clamp(*p)).collect();
                if v.last() != Some(&b) { v.push(b); }
                Figure::Free(v)
            }
            Tool::Line => Figure::Line { from: a, to: b },
            Tool::Circle => Figure::Circle { center: a, edge: b },
            Tool::Cone => Figure::Cone { from: a, to: b },
            _ => return,
        };
        out.push(ClientMsg::Draw { color: self.color, shape });
    }

    /// 격자 모서리 가까이에서는 거기에 붙는다.
    fn wall_point(&self, ui: &Ui, scene: &Scene, p: Pos2) -> Pos2 {
        // 이미 있는 벽의 끝에 먼저 맞춰 틈이 생기지 않게 한다.
        let near = scene.walls.values().flat_map(|w| [w.a, w.b]).map(Pos2::from).filter(|e| e.distance(p) * self.zoom < 9.0).min_by(|a, b| a.distance(p).total_cmp(&b.distance(p)));
        if let Some(e) = near { return e; }
        let g = &scene.grid;
        if g.kind != GridKind::Square || !g.snap || ui.input(|i| i.modifiers.alt) { return p; }
        let half = g.cell / 2.0;
        let f = |v: f32, o: f32| ((v - o) / half).round() * half + o;
        pos2(f(p.x, g.offset[0]), f(p.y, g.offset[1]))
    }

    fn click(&mut self, scene: &Scene, at: Pos2, me: &Player, out: &mut Vec<ClientMsg>) {
        let pick = 8.0 / self.zoom;
        self.selected = self.hit(scene, at, |t| self.reachable(t));
        self.light = None;
        if self.selected.is_some() || !me.gm { return; }
        self.light = scene.lights.iter().find(|(_, l)| at.distance(l.pos.into()) < pick * 1.5).map(|(i, _)| *i);
        if self.light.is_some() { return; }
        if let Some((id, w)) = scene.walls.iter().find(|(_, w)| matches!(w.kind, WallKind::Door { .. }) && sight::near_segment(at.into(), w.a, w.b, pick)) {
            if let WallKind::Door { open } = w.kind { out.push(ClientMsg::PutWall(*id, Wall { kind: WallKind::Door { open: !open }, ..*w })); }
        }
    }

    fn erase(&self, scene: &Scene, at: Pos2, me: &Player, out: &mut Vec<ClientMsg>) {
        let (p, d) = (Pt::from(at), 9.0 / self.zoom);
        let touches = |s: &Figure| match s {
            Figure::Free(v) => v.windows(2).any(|w| sight::near_segment(p, w[0], w[1], d)),
            Figure::Line { from, to } => sight::near_segment(p, *from, *to, d),
            Figure::Circle { center, edge } => at.distance((*center).into()) <= Pos2::from(*center).distance((*edge).into()) + d,
            Figure::Cone { from, to } => {
                let c = Figure::cone(*from, *to);
                let side = |a: Pt, b: Pt| (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]);
                let s = [side(c[0], c[1]), side(c[1], c[2]), side(c[2], c[0])];
                s.iter().all(|v| *v >= 0.0) || s.iter().all(|v| *v <= 0.0)
            }
        };
        if let Some((id, _)) = scene.drawings.iter().rev().find(|(_, x)| (me.gm || x.owner == me.name) && touches(&x.shape)) { return out.push(ClientMsg::Erase(Some(*id))); }
        if !me.gm { return; }
        if let Some((id, _)) = scene.lights.iter().find(|(_, l)| at.distance(l.pos.into()) < d * 1.5) { return out.push(ClientMsg::RemoveLight(*id)); }
        if let Some((id, _)) = scene.walls.iter().find(|(_, w)| sight::near_segment(p, w.a, w.b, d)) { out.push(ClientMsg::RemoveWall(*id)); }
    }

    fn move_things(&mut self, ui: &Ui, resp: &Response, rect: Rect, scene: &Scene, me: &Player, out: &mut Vec<ClientMsg>) {
        if resp.drag_started_by(PointerButton::Primary) {
            if let Some(at) = ui.input(|i| i.pointer.press_origin()).map(|o| self.to_map(rect, o)) {
                let token = self.hit(scene, at, |t| self.reachable(t)).map(|id| (Held::Token(id), scene.tokens[&id].pos));
                let light = || scene.lights.iter().find(|(_, l)| me.gm && at.distance(l.pos.into()) < 12.0 / self.zoom).map(|(i, l)| (Held::Light(*i), l.pos));
                if let Some((what, pos)) = token.or_else(light) {
                    match what { Held::Token(id) => self.selected = Some(id), Held::Light(id) => (self.selected, self.light) = (None, Some(id)) }
                    self.drag = Some(Drag { what, grab: Pos2::from(pos) - at, pos, last_sent: pos, sent: Instant::now() });
                }
            }
        }
        // 드래그하는 사이 GM이 지웠거나 권한을 거뒀으면 놓는다.
        let alive = |d: &Drag| match d.what { Held::Token(id) => scene.tokens.get(&id).is_some_and(|t| t.movable_by(me)), Held::Light(id) => scene.lights.contains_key(&id) };
        if self.drag.as_ref().is_some_and(|d| !alive(d)) { self.drag = None; }
        let pointer = ui.input(|i| i.pointer.latest_pos()).map(|p| self.to_map(rect, p));
        let Some(d) = &mut self.drag else { return };
        let mut send = |d: &Drag, done| out.push(match d.what {
            Held::Token(id) => ClientMsg::MoveToken { id, pos: d.pos, done },
            Held::Light(id) => ClientMsg::PutLight(id, Light { pos: d.pos, ..scene.lights[&id] }),
        });
        if let Some(p) = pointer {
            let to = clamp(p + d.grab);
            let blocked = |a, b| !me.gm && matches!(d.what, Held::Token(_)) && scene.move_blocked(a, b);
            // 벽에 닿으면 그 앞에서 멈춘다.
            if to != d.pos && !blocked(d.pos, to) {
                // 모퉁이를 돌 때 중간 위치를 빼먹으면 호스트가 벽을 뚫었다고 본다.
                if blocked(d.last_sent, to) { send(d, false); d.last_sent = d.pos; }
                d.pos = to;
            }
        }
        if !resp.dragged_by(PointerButton::Primary) {
            send(d, true);
            self.drag = None;
        } else if d.sent.elapsed() < SEND_EVERY {
            ui.ctx().request_repaint_after(SEND_EVERY);
        } else if d.pos != d.last_sent {
            send(d, false);
            (d.sent, d.last_sent) = (Instant::now(), d.pos);
        }
    }

    /// 이 토큰의 눈으로 보고 있는가. GM은 미리보기에서 고른 토큰이나 플레이어의 토큰으로 본다.
    fn is_eye(&self, t: &Token, me: &Player) -> bool {
        if me.gm { self.selected.map_or(t.control != rt_core::table::Control::GmOnly, |p| p == t.id) } else { t.owned_by(me) }
    }
    /// 다루고 있는 토큰은 벽에 붙거나 어두운 곳에 있어도 가려지지 않는다.
    fn above_fog(&self, t: &Token, me: &Player) -> bool { t.layer != Layer::Map && ((me.gm && !self.preview) || self.is_eye(t, me)) }
    /// 시야에 가려져 있으면 이름도 알려 주지 않는다.
    pub fn visible(&self, id: TokenId) -> bool { self.sight.as_ref().map_or(true, |s| !s.3.masked || s.4.contains(&id)) }

    /// 지금 화면에 적용할 시야를 구한다. 바뀐 것이 없으면 지난 결과를 쓴다.
    fn look(&mut self, scene: &Scene, me: &Player) {
        let picked = self.selected.filter(|_| me.gm);
        if self.sight.as_ref().is_some_and(|s| (s.0, s.1, s.2) == (self.rev, self.preview, picked)) { return; }
        let masked = scene.fog && (!me.gm || self.preview);
        let cell = scene.grid.cell;
        let mut s = Sight { masked, daylight: scene.daylight, strength: if me.gm && !self.preview { 0.55 } else { 1.0 }, ..Default::default() };
        let mut seen = HashSet::new();
        if masked || !scene.daylight {
            let walls = sight::sight_walls(scene);
            let far = scene.map.as_ref().map_or(8000.0, |m| (m.size[0] as f32).hypot(m.size[1] as f32));
            let mine = |t: &Token| self.is_eye(t, me);
            let eyes: Vec<&Token> = scene.tokens.values().filter(|t| t.sees && t.layer != Layer::Map && mine(t)).collect();
            s.eyes = eyes.iter().map(|t| Beam { center: t.pos, area: sight::visible_area(t.pos, far, &walls), radius: t.darkvision * cell, color: [1.0; 3] }).collect();
            if !scene.daylight {
                let carried = scene.tokens.values().filter(|t| t.light > 0.0).map(|t| (t.pos, t.light, [255, 206, 140]));
                s.lights = scene.lights.values().map(|l| (l.pos, l.radius, l.color)).chain(carried)
                    .map(|(center, r, c)| Beam { center, area: sight::visible_area(center, r * cell, &walls), radius: r * cell, color: c.map(|v| v as f32 / 255.0) }).collect();
            }
            if masked {
                seen = scene.tokens.values().filter(|t| t.layer == Layer::Map || mine(t) || eyes.iter().any(|e| sight::can_see(scene, &walls, e, t.pos))).map(|t| t.id).collect();
            }
        }
        self.sight = Some((self.rev, self.preview, picked, Arc::new(s), Arc::new(seen)));
    }

    fn grid(&self, painter: &Painter, rect: Rect, map: Option<Rect>, scene: &Scene) {
        let g = &scene.grid;
        // 너무 촘촘하면 선이 맵을 덮으므로 그리지 않는다.
        if g.cell * self.zoom < 6.0 || g.kind == GridKind::None { return; }
        let area = map.map_or(rect, |m| m.intersect(rect));
        if !area.is_positive() { return; }
        let (a, b) = (self.to_map(rect, area.min), self.to_map(rect, area.max));
        // 밝은 맵과 어두운 맵에서 모두 보이도록 두 색을 겹친다.
        let inks = [(Stroke::new(1.0_f32, Color32::from_black_alpha(90)), 0.0), (Stroke::new(1.0_f32, Color32::from_white_alpha(9)), 1.0)];
        if g.kind == GridKind::Hex {
            let p = painter.with_clip_rect(area);
            let (h, side) = (g.cell / 3f32.sqrt() * 1.5, g.cell / 3f32.sqrt());
            for r in ((a.y - g.offset[1]) / h).floor() as i32 - 1..=((b.y - g.offset[1]) / h).ceil() as i32 + 1 {
                let shift = r as f32 / 2.0;
                for q in ((a.x - g.offset[0]) / g.cell - shift).floor() as i32 - 1..=((b.x - g.offset[0]) / g.cell - shift).ceil() as i32 + 1 {
                    let c = Pos2::from(g.hex_center((q, r)));
                    // 이웃과 겹치지 않게 육각형마다 세 변만 그린다.
                    let pts: Vec<Pos2> = (0..4).map(|i| self.to_screen(rect, c + Vec2::angled((i as f32 * 60.0 - 90.0).to_radians()) * side)).collect();
                    for (s, d) in inks { p.add(Shape::line(pts.iter().map(|p| *p + vec2(d, d)).collect(), s)); }
                }
            }
            return;
        }
        let lines = |lo: f32, hi: f32, off: f32| {
            (((lo - off) / g.cell).ceil() as i32..=((hi - off) / g.cell).floor() as i32).map(move |i| i as f32 * g.cell + off)
        };
        for (s, shift) in inks {
            for x in lines(a.x, b.x, g.offset[0]) { painter.vline(self.to_screen(rect, pos2(x, 0.0)).x + shift, area.y_range(), s); }
            for y in lines(a.y, b.y, g.offset[1]) { painter.hline(area.x_range(), self.to_screen(rect, pos2(0.0, y)).y + shift, s); }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn tokens(&mut self, ui: &Ui, painter: &Painter, rect: Rect, scene: &Scene, assets: &Assets, tracker: &Tracker, me: &Player, seen: Option<&HashSet<TokenId>>, hover: Option<Pos2>, above: bool) {
        self.shown.retain(|id, _| scene.tokens.contains_key(id));
        let ease = 1.0 - (-ui.input(|i| i.stable_dt).min(0.1) * 18.0).exp();
        let hovered = hover.and_then(|p| self.hit(scene, self.to_map(rect, p), |_| true));
        let turn = tracker.current().and_then(|e| e.token);
        let mut order: Vec<&Token> = scene.tokens.values().filter(|t| self.above_fog(t, me) == above && seen.map_or(true, |s| s.contains(&t.id)) && !(self.preview && t.layer == Layer::Gm) && !(self.gm && self.hidden.contains(&t.layer))).collect();
        order.sort_by_key(|t| (t.layer, t.id));
        for t in order {
            let held = self.drag.as_ref().filter(|d| d.what == Held::Token(t.id)).map(|d| Pos2::from(d.pos));
            let target = held.unwrap_or(t.pos.into());
            let shown = self.shown.entry(t.id).or_insert(target);
            if held.is_some() || shown.distance(target) * self.zoom < 0.5 { *shown = target; } else {
                *shown += (target - *shown) * ease;
                ui.ctx().request_repaint();
            }
            let c = self.to_screen(rect, self.shown[&t.id]);
            let r = radius(t, scene) * self.zoom;
            if !rect.expand(r + 40.0).contains(c) { continue; }
            // 플레이어에게 보이지 않는 토큰은 반투명하게 그려 구분한다.
            // 맵 레이어를 다룰 때는 위에 있는 토큰을 흐리게 해 아래가 보이게 한다.
            let a = if t.layer == Layer::Gm { 0.5 } else if self.gm && !self.preview && self.layer == Layer::Map && t.layer == Layer::Token { 0.45 } else { 1.0 };
            let col = color(t.color).gamma_multiply(a);
            let object = t.layer == Layer::Map;
            if !object { painter.circle_filled(c + vec2(0.0, r * 0.08), r, Color32::from_black_alpha((100.0 * a) as u8)); }
            if turn == Some(t.id) {
                let pulse = (ui.input(|i| i.time) as f32 * 4.0).sin() * 0.5 + 0.5;
                painter.circle_stroke(c, r + 5.0 + pulse * 3.0, Stroke::new(3.0_f32, Color32::from_rgb(255, 214, 120)));
                ui.ctx().request_repaint_after(Duration::from_millis(40));
            }
            match t.image.and_then(|h| assets.images.get(&h)) {
                Some(Img::Ready(tex)) if object => {
                    // 가구는 원으로 자르지 않고 그림 모양 그대로 놓는다.
                    let s = tex.size_vec2();
                    painter.image(tex.id(), Rect::from_center_size(c, s * (2.0 * r / s.max_elem())), FULL_UV, Color32::WHITE);
                }
                Some(Img::Ready(tex)) => { painter.add(disc(tex, c, r * 0.94, a)); }
                _ => {
                    painter.circle_filled(c, r * 0.94, col);
                    let initial: String = t.name.chars().take(if t.name.is_ascii() { 2 } else { 1 }).collect();
                    let lum = 0.299 * t.color[0] as f32 + 0.587 * t.color[1] as f32 + 0.114 * t.color[2] as f32;
                    let ink = if lum > 140.0 { INK } else { Color32::WHITE };
                    // 글자 크기를 단계로 묶어 확대하는 동안 글꼴 텍스처가 계속 늘지 않게 한다.
                    let size = ((r * 0.9 / 4.0).round() * 4.0).clamp(8.0, 96.0);
                    painter.text(c, Align2::CENTER_CENTER, initial, bold(size), ink);
                }
            }
            if !object { painter.circle_stroke(c, r * 0.94, Stroke::new((r * 0.09).clamp(1.5, 6.0), col)); }
            if self.selected == Some(t.id) { painter.circle_stroke(c, r + 3.0, Stroke::new(2.0_f32, Color32::WHITE)); }
            let near = hovered == Some(t.id) || self.selected == Some(t.id);
            if near || (r > 14.0 && !object) {
                let other = near && self.gm && t.layer != self.layer;
                let name = if other { format!("{} · {} 레이어", t.name, LAYERS.iter().find(|l| l.0 == t.layer).unwrap().1) } else { t.name.clone() };
                let y = self.tag(painter, c + vec2(0.0, r + 6.0), &name, if other { MUTED } else { TEXT });
                let marks: Vec<String> = tracker.entries.iter().filter(|e| e.token == Some(t.id)).flat_map(|e| &e.conditions).map(|c| match c.turns { Some(n) => format!("{} {n}", c.name), None => c.name.clone() }).collect();
                if !marks.is_empty() { self.tag(painter, pos2(c.x, y + 4.0), &marks.join(" · "), RED_TEXT); }
            }
        }
        if self.tool != Tool::Select { if hover.is_some() { ui.ctx().set_cursor_icon(CursorIcon::Crosshair); } }
        else if self.drag.is_some() { ui.ctx().set_cursor_icon(CursorIcon::Grabbing); }
        else if hovered.is_some_and(|id| self.reachable(&scene.tokens[&id])) { ui.ctx().set_cursor_icon(CursorIcon::Grab); }
    }

    /// 바탕이 깔린 이름표. 아래쪽 끝의 y를 돌려준다.
    fn tag(&self, p: &Painter, top: Pos2, s: &str, ink: Color32) -> f32 {
        let g = p.layout_no_wrap(s.to_string(), FontId::proportional(13.0), ink);
        let b = Align2::CENTER_TOP.anchor_size(top, g.size());
        p.rect_filled(b.expand2(vec2(6.0, 2.0)), 4.0, Color32::from_black_alpha(180));
        p.galley(b.min, g, ink);
        b.max.y + 2.0
    }

    fn drawing(&self, p: &Painter, rect: Rect, scene: &Scene, d: &Drawing) { self.figure(p, rect, scene, &d.shape, color(d.color)); }

    fn figure(&self, p: &Painter, rect: Rect, scene: &Scene, s: &Figure, c: Color32) {
        let at = |p: Pt| self.to_screen(rect, p.into());
        let (line, fill) = (Stroke::new(3.0_f32, c), c.gamma_multiply(0.28));
        match s {
            Figure::Free(v) => { p.add(Shape::line(v.iter().map(|q| at(*q)).collect(), line)); }
            Figure::Line { from, to } => { p.line_segment([at(*from), at(*to)], line); }
            Figure::Circle { center, edge } => { p.circle(at(*center), at(*center).distance(at(*edge)), fill, line); }
            Figure::Cone { from, to } => { p.add(Shape::convex_polygon(Figure::cone(*from, *to).map(at).to_vec(), fill, line)); }
        }
        if let Figure::Line { from, to } | Figure::Circle { center: from, edge: to } | Figure::Cone { from, to } = s {
            // 범위의 크기는 칸을 세지 않고 실제 길이로 적는다.
            let len = Pos2::from(*from).distance((*to).into()) / scene.grid.cell;
            self.tag(p, at(*from).lerp(at(*to), 0.5), &scene.grid.label(len), TEXT);
        }
    }

    fn door(&self, p: &Painter, rect: Rect, w: &Wall, open: bool) {
        let (a, b) = (self.to_screen(rect, w.a.into()), self.to_screen(rect, w.b.into()));
        let c = Color32::from_rgb(176, 120, 66);
        if open {
            for (x, y) in [(a, b), (b, a)] { p.line_segment([x, x.lerp(y, 0.16)], Stroke::new(5.0_f32, c)); }
        } else {
            p.line_segment([a, b], Stroke::new(6.0_f32, INK));
            p.line_segment([a, b], Stroke::new(3.5_f32, c));
        }
    }

    fn gm_marks(&self, p: &Painter, rect: Rect, scene: &Scene) {
        for w in scene.walls.values() {
            let c = match w.kind { WallKind::Wall => Color32::from_rgb(255, 196, 84), WallKind::Window => Color32::from_rgb(120, 200, 255), WallKind::Door { .. } => continue };
            let (a, b) = (self.to_screen(rect, w.a.into()), self.to_screen(rect, w.b.into()));
            p.line_segment([a, b], Stroke::new(2.5_f32, c));
            p.circle_filled(a, 3.0, c);
            p.circle_filled(b, 3.0, c);
        }
        for (id, l) in &scene.lights {
            let c = self.to_screen(rect, l.pos.into());
            p.circle(c, 7.0, color(l.color), Stroke::new(2.0_f32, INK));
            if self.light == Some(*id) {
                p.circle_stroke(c, 10.0, Stroke::new(2.0_f32, Color32::WHITE));
                p.circle_stroke(c, l.radius * scene.grid.cell * self.zoom, Stroke::new(1.0_f32, color(l.color)));
            }
        }
    }

    fn preview_tool(&self, ui: &Ui, p: &Painter, rect: Rect, scene: &Scene, hover: Option<Pos2>) {
        if let (Some(from), Some(h)) = (self.wall_from, hover) {
            let to = self.wall_point(ui, scene, self.to_map(rect, h));
            p.line_segment([self.to_screen(rect, from), self.to_screen(rect, to)], Stroke::new(2.5_f32, Color32::WHITE));
        } else if let (Tool::Wall | Tool::Door | Tool::Window, Some(h)) = (self.tool, hover) {
            p.circle_stroke(self.to_screen(rect, self.wall_point(ui, scene, self.to_map(rect, h))), 5.0, Stroke::new(2.0_f32, Color32::WHITE));
        }
        let [a, .., b] = self.stroke[..] else { return };
        let (pa, pb): (Pt, Pt) = (a.into(), b.into());
        let c = color(self.color);
        match self.tool {
            Tool::Pen => self.figure(p, rect, scene, &Figure::Free(self.stroke.iter().map(|p| (*p).into()).collect()), c),
            Tool::Line => self.figure(p, rect, scene, &Figure::Line { from: pa, to: pb }, c),
            Tool::Circle => self.figure(p, rect, scene, &Figure::Circle { center: pa, edge: pb }, c),
            Tool::Cone => self.figure(p, rect, scene, &Figure::Cone { from: pa, to: pb }, c),
            Tool::Measure => {
                let (sa, sb) = (self.to_screen(rect, a), self.to_screen(rect, b));
                p.line_segment([sa, sb], Stroke::new(5.0_f32, Color32::from_black_alpha(150)));
                p.line_segment([sa, sb], Stroke::new(2.5_f32, Color32::WHITE));
                p.circle_filled(sa, 4.0, Color32::WHITE);
                let n = scene.grid.distance(pa, pb);
                let cells = if scene.grid.kind == GridKind::None { String::new() } else { format!(" ({n:.0}칸)") };
                self.tag(p, sb + vec2(0.0, 14.0), &format!("{}{cells}", scene.grid.label(n)), TEXT);
            }
            _ => {}
        }
    }

    fn show_pings(&mut self, p: &Painter, rect: Rect) {
        const LIFE: f32 = 2.4;
        self.pings.retain(|x| x.2.elapsed().as_secs_f32() < LIFE);
        for (by, at, t) in &self.pings {
            let t = t.elapsed().as_secs_f32();
            // 화면 밖의 핑은 가장자리에 붙여 방향을 알린다.
            let c = rect.shrink(26.0).clamp(self.to_screen(rect, *at));
            for k in 0..3 {
                let q = (t * 1.3 - k as f32 * 0.25).rem_euclid(1.0);
                p.circle_stroke(c, 6.0 + q * 34.0, Stroke::new(3.0_f32, Color32::from_rgb(255, 214, 120).gamma_multiply((1.0 - q) * (LIFE - t).min(1.0))));
            }
            p.circle_filled(c, 5.0, Color32::from_rgb(255, 214, 120));
            self.tag(p, c + vec2(0.0, 12.0), by, TEXT);
            p.ctx().request_repaint();
        }
    }

    /// 아래쪽 명령 막대에 놓는 도구들.
    pub fn toolbar(&mut self, ui: &mut Ui, me: &Player, scene: &Scene) -> Vec<ClientMsg> {
        let mut out = vec![];
        ui.spacing_mut().item_spacing.x = 3.0;
        for (i, (t, name, tip)) in TOOLS.iter().enumerate().take(if me.gm { 12 } else { 8 }) {
            // 기본, 그리기, 맵 편집을 떨어뜨려 놓아 눈으로 바로 찾게 한다.
            if i == 3 || i == 8 { ui.add_space(9.0); }
            let on = self.tool == *t;
            let r = tile(ui, vec2(if name.chars().count() > 2 { 60.0 } else { 50.0 }, 50.0), name, "", on);
            ui.painter().text(r.rect.left_top() + vec2(7.0, 3.0), Align2::LEFT_TOP, KEYS[i].1, FontId::proportional(10.0), if on { INK } else { MUTED });
            if r.on_hover_text(*tip).clicked() { (self.tool, self.wall_from) = (*t, None); }
        }
        ui.add_space(8.0);
        if matches!(self.tool, Tool::Pen | Tool::Line | Tool::Circle | Tool::Cone) { ui.color_edit_button_srgb(&mut self.color); }
        if me.gm && self.tool == Tool::Erase && !scene.drawings.is_empty() && ui.button("그림 모두 지우기").clicked() { out.push(ClientMsg::Erase(None)); }
        if me.gm && (scene.fog || !scene.daylight) { ui.checkbox(&mut self.preview, "플레이어 시야로 보기"); } else { self.preview = false; }
        out
    }
}

/// 이미지를 가운데 기준으로 잘라 원 안에 채운다.
fn disc(tex: &TextureHandle, c: Pos2, r: f32, alpha: f32) -> Shape {
    const N: u32 = 48;
    let s = tex.size_vec2();
    let uv = vec2(s.min_elem() / s.x, s.min_elem() / s.y) * 0.5;
    let ink = Color32::WHITE.gamma_multiply(alpha);
    let mut m = Mesh::with_texture(tex.id());
    let mut push = |d: Vec2| m.vertices.push(epaint::Vertex { pos: c + d * r, uv: pos2(0.5, 0.5) + d * uv, color: ink });
    push(Vec2::ZERO);
    for i in 0..N { push(Vec2::angled(i as f32 / N as f32 * std::f32::consts::TAU)); }
    for i in 0..N { m.add_triangle(0, 1 + i, 1 + (i + 1) % N); }
    Shape::mesh(m)
}
