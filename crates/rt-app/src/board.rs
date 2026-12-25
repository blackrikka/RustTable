//! 맵과 토큰을 그리고 마우스 도구로 다루는 판.
use crate::{assets::{Assets, Img}, fog::{Beam, Fog, Frame as FogFrame, Sight}, ink::{self, tag, Form, BRUSHES, FORMS}, props::{self, Placed}, theme::*, weather};
use eframe::egui::*;
use rt_core::{draw::{Drawing, Shape as Figure, MAX_STROKE}, prop::{Prop, PropAct, PropKind}, sight, table::{GridKind, ItemId, Layer, Light, MapImage, Player, Pt, Scene, Token, TokenId, Wall, WallKind, MAX_COORD}, tracker::Tracker};
use rt_net::proto::ClientMsg;
use std::{collections::{BTreeMap, HashMap, HashSet}, sync::Arc, time::{Duration, Instant}};

/// 드래그 중 위치를 보내는 간격.
const SEND_EVERY: Duration = Duration::from_millis(40);

#[derive(Clone, Copy, PartialEq)]
pub enum Tool { Select, Measure, Ping, Pen, Shape, Erase, Wall, Door, Window, Light, Cut }

type ToolRow = (Tool, &'static str, &'static str);
const SELECT: ToolRow = (Tool::Select, "선택", "고르고 끌어 옮깁니다. 고른 레이어의 것만 잡힙니다. 문은 눌러서 여닫습니다.");
const MEASURE: ToolRow = (Tool::Measure, "측정", "끌어서 거리와 도형의 크기를 잽니다. 나만 보입니다.");
const PEN: ToolRow = (Tool::Pen, "붓", "끌어서 자유롭게 그립니다");
const SHAPE: ToolRow = (Tool::Shape, "도형", "끌어서 도형을 그립니다");

/// 레이어마다 다른 도구. 플레이어는 토큰 레이어의 도구를 쓴다.
fn tools(l: Layer) -> &'static [ToolRow] {
    match l {
        Layer::Map => &[
            SELECT, MEASURE, PEN, SHAPE,
            (Tool::Erase, "지우개", "맵 레이어의 그림만 문질러 지웁니다"),
            (Tool::Wall, "벽", "모서리를 차례로 누릅니다. 오른쪽 클릭으로 끝냅니다. Alt를 누르면 격자에 붙지 않습니다."),
            (Tool::Door, "문", "양 끝을 누릅니다"),
            (Tool::Window, "창문", "양 끝을 누릅니다. 보이지만 지나갈 수 없습니다."),
            (Tool::Light, "조명", "누른 곳에 빛을 놓습니다"),
            (Tool::Cut, "철거", "벽, 문, 창문, 조명을 눌러 지웁니다"),
        ],
        Layer::Token => &[SELECT, MEASURE, (Tool::Ping, "핑", "누른 곳을 모두에게 알립니다"), PEN, SHAPE, (Tool::Erase, "지우개", "토큰 레이어의 그림을 문질러 지웁니다. 플레이어는 자기 그림만 지웁니다.")],
        Layer::Gm => &[SELECT, MEASURE, PEN, SHAPE, (Tool::Erase, "지우개", "GM 레이어의 그림만 문질러 지웁니다")],
    }
}

/// 숫자 줄의 왼쪽부터 도구 순서대로 붙는 단축키.
const KEYS: [(Key, &str); 10] = [
    (Key::Num1, "1"), (Key::Num2, "2"), (Key::Num3, "3"), (Key::Num4, "4"), (Key::Num5, "5"),
    (Key::Num6, "6"), (Key::Num7, "7"), (Key::Num8, "8"), (Key::Num9, "9"), (Key::Num0, "0"),
];

/// GM이 골라 다루는 레이어와 단축키.
pub const LAYERS: [(Layer, &str, &str, &str); 3] = [
    (Layer::Map, "맵", "Z", "플레이어는 보기만 하고 만질 수 없습니다"),
    (Layer::Token, "토큰", "X", "누구나 옮기고 고칠 수 있습니다"),
    (Layer::Gm, "GM", "C", "GM에게만 보입니다"),
];

/// 판에서 눌렀지만 다른 패널이 처리할 일.
pub enum Ask { Edit(TokenId), Fight(TokenId), NewToken(Pt), EditProp(ItemId), CopyProp(ItemId), Reorder(ItemId, Option<i32>), Put(Prop), NextTurn, Undo, Redo }

#[derive(Clone, Copy, PartialEq)]
enum Held { Token(TokenId), Light(ItemId), Prop(ItemId), /** 물건의 크기를 바꾼다 */ Size(ItemId), /** 물건을 돌린다 */ Turn(ItemId), Drawing(ItemId) }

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
    /// 붓과 도형에 쓰는 설정.
    pen: Drawing,
    filled: bool,
    form: Form,
    measure: Form,
    /// 지우개의 반지름(맵 픽셀)과 세기.
    rubber: (f32, f32),
    /// 마지막으로 잰 자리. 다른 일을 할 때까지 남겨 둔다.
    measured: Option<(Pt, Pt)>,
    pub prop: Option<ItemId>,
    drawing: Option<ItemId>,
    /// 방금 고친 물건. 늦게 온 응답이 고치는 중인 값을 되돌리지 않게 한다.
    pub prop_edit: Option<(ItemId, Instant)>,
    /// 새로 놓는 물건을 받으면 바로 고른다.
    pub want_prop: bool,
    /// 패널에 가려지지 않은 화면. 지난 프레임의 것이다.
    free: Rect,
    /// 키로 화면을 밀고 있는가.
    pub moving: bool,
    /// 3D 주사위가 아직 구르고 있어 결과를 숨긴다.
    pub rolling: bool,
    /// Ctrl과 함께 누른 키를 뗄 때까지 밀지 않는다.
    pub pan_lock: bool,
    rect: Rect,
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
    menu: (Pos2, Option<Held>),
}

impl Default for Board {
    fn default() -> Self {
        Board {
            center: Pos2::ZERO, zoom: 1.0, tool: Tool::Select, drag: None, stroke: vec![], wall_from: None, shown: HashMap::new(), selected: None, light: None,
            pen: Drawing { width: 6.0, ..Drawing::new(Figure::Free(vec![]), [230, 84, 52]) }, filled: true, form: Form::Circle, measure: Form::Line, rubber: (24.0, 1.0), measured: None,
            prop: None, drawing: None, prop_edit: None, want_prop: false, free: Rect::NOTHING, moving: false, rolling: false, pan_lock: false, rect: Rect::NOTHING, layer: Layer::Token, hidden: HashSet::new(), gm: false, preview: false, fit_wanted: true, pings: vec![], fog: Fog::default(), scene_no: 0, rev: 0, sight: None, effects: true, ask: None, menu: (Pos2::ZERO, None),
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
        (self.drag, self.wall_from, self.measured) = (None, None, None);
        self.unpick();
    }
    pub fn unpick(&mut self) { (self.selected, self.light, self.prop, self.drawing) = (None, None, None, None); }
    pub fn pick_prop(&mut self, id: ItemId) { self.unpick(); self.prop = Some(id); }
    pub fn pick_token(&mut self, id: TokenId) { self.unpick(); self.selected = Some(id); }
    pub fn picked_drawing(&self) -> Option<ItemId> { self.drawing }
    pub fn set_free(&mut self, r: Rect) { self.free = r; }
    pub fn free(&self) -> Rect { if self.free.is_positive() { self.free } else { self.rect } }
    /// 가려지지 않은 화면의 가운데에 오는 맵 좌표.
    pub fn middle(&self) -> Pos2 { if self.rect.is_positive() { self.to_map(self.rect, self.free().center()) } else { self.center } }
    pub fn map_at(&self, p: Pos2) -> Pt { clamp(self.to_map(self.rect, p)) }
    /// 이 자리가 보이는 화면의 가운데에 오게 한다.
    pub fn look_at(&mut self, p: Pt) { self.center = Pos2::from(p) - (self.free().center() - self.rect.center()) / self.zoom; }
    /// ESC로 하던 일을 하나 그만둔다. 그만둘 것이 없으면 거짓.
    pub fn cancel(&mut self) -> bool {
        if self.wall_from.take().is_some() || self.measured.take().is_some() || !std::mem::take(&mut self.stroke).is_empty() { return true; }
        if self.tool != Tool::Select { self.tool = Tool::Select; return true; }
        let any = self.selected.is_some() || self.light.is_some() || self.prop.is_some() || self.drawing.is_some();
        self.unpick();
        any
    }
    pub fn use_layer(&mut self, l: Layer) {
        if self.layer != l {
            (self.layer, self.drag) = (l, None);
            self.unpick();
            // 이 레이어에 없는 도구를 쥐고 있으면 내려놓는다.
            if !tools(l).iter().any(|t| t.0 == self.tool) { (self.tool, self.wall_from) = (Tool::Select, None); }
        }
        self.hidden.remove(&l);
    }
    pub fn ping(&mut self, by: String, at: Pt) { self.pings.push((by, at.into(), Instant::now())); }

    pub fn show(&mut self, ui: &mut Ui, scene: &Scene, props: &BTreeMap<ItemId, Placed>, assets: &Assets, tracker: &Tracker, me: &Player) -> Vec<ClientMsg> {
        let (rect, resp) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        self.gm = me.gm;
        self.rect = rect;
        let free = self.free();
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, FIELD);

        let size = Vec2::from(scene.extent());
        if self.fit_wanted && self.free.is_positive() {
            self.fit_wanted = false;
            self.zoom = ((free.width() - 24.0) / size.x).min((free.height() - 72.0) / size.y).clamp(0.02, 8.0);
            self.look_at((size * 0.5).to_pos2().into());
        }
        let mut out = vec![];
        self.navigate(ui, &resp, rect);
        self.use_tool(ui, &resp, rect, scene, props, me, &mut out);

        let map = Rect::from_min_max(self.to_screen(rect, Pos2::ZERO), self.to_screen(rect, size.to_pos2()));
        if let Some(b) = &scene.background { picture(&painter, assets, b, rect, true); }
        match &scene.map {
            Some(m) => picture(&painter, assets, m, map, scene.trim),
            // 전경이 없으면 맵의 자리만 옅게 보여 준다.
            None => { painter.rect(map, 0.0, Color32::from_black_alpha(if scene.background.is_some() { 60 } else { 90 }), Stroke::new(1.5_f32, EDGE)); }
        }
        let (gm, preview, layer, hidden, zoom) = (self.gm, self.preview, self.layer, self.hidden.clone(), self.zoom);
        let center = self.center;
        let screen = move |p: Pos2| rect.center() + (p - center) * zoom;
        let dragged = self.drag.as_ref().map(|x| (x.what, x.pos));
        let faded = |l: Layer| if gm && !preview && layer != l && l != Layer::Gm { 0.55 } else { 1.0 };
        let ghost = self.rubbed(scene, me);
        let sketch = |l: Layer| for (id, d) in scene.drawings.iter().filter(|(_, d)| d.layer == l && !(gm && hidden.contains(&l))) {
            let a = if l == Layer::Gm { 0.75 } else { faded(l) };
            match ghost.get(id) {
                // 문지르는 동안에는 지워질 모습을 미리 보여 준다.
                Some(rest) => for d in rest { ink::drawing(&painter, d, zoom, a, |p| screen(p.into())); },
                None => {
                    let moved = dragged.as_ref().filter(|x| x.0 == Held::Drawing(*id)).map(|x| Drawing { shape: d.shape.shifted(x.1), ..d.clone() });
                    ink::drawing(&painter, moved.as_ref().unwrap_or(d), zoom, a, |p| screen(p.into()));
                }
            }
        };
        sketch(Layer::Map);
        if scene.grid.show { self.grid(&painter, rect, Some(map), scene); }

        self.look(scene, me);
        let (sight, seen) = self.sight.as_ref().map(|s| (s.3.clone(), s.4.clone())).unwrap();
        sketch(Layer::Token);
        let seen = sight.masked.then_some(&*seen);
        let hover = resp.hover_pos();
        self.props(&painter, rect, props, assets, hover, |x| x.order < 0);
        self.tokens(ui, &painter, rect, scene, assets, tracker, me, seen, hover, false);
        for w in scene.walls.values() {
            if let WallKind::Door { open } = w.kind { self.door(&painter, rect, w, open); }
        }
        self.props(&painter, rect, props, assets, hover, |x| x.order >= 0 && props::under_fog(x));
        if sight.masked || !sight.daylight {
            // 배경 그림은 맵 밖의 화면이라 어둠으로 덮지 않는다.
            let area = if scene.background.is_some() { map.intersect(rect) } else { rect };
            if area.is_positive() {
                let o = self.to_map(rect, area.min);
                self.fog.paint(&painter, area, sight, FogFrame { scene: self.scene_no, rev: self.rev, origin: o.into(), zoom: self.zoom, map: Some(size.into()) });
            }
        }
        self.tokens(ui, &painter, rect, scene, assets, tracker, me, seen, hover, true);
        if self.effects {
            weather::paint(&painter, map.intersect(rect), scene.weather, ui.input(|i| i.time) as f32);
            if scene.weather != rt_core::table::Weather::Clear { ui.ctx().request_repaint_after(Duration::from_millis(30)); }
        }
        if me.gm && !self.preview { sketch(Layer::Gm); }
        self.props(&painter, rect, props, assets, hover, |x| x.order >= 0 && !props::under_fog(x));
        if me.gm && !self.preview { self.gm_marks(&painter, rect, scene); }
        self.preview_tool(ui, &painter, rect, scene, hover);
        self.show_pings(&painter, free);
        if self.tool == Tool::Select { resp.context_menu(|ui| self.menu(ui, scene, props, me, &mut out)); }
        self.handles(ui, rect, scene, props, me, &mut out);
        self.bars(ui, free, scene, tracker, me, &mut out);
        out
    }

    fn props(&self, p: &Painter, rect: Rect, props: &BTreeMap<ItemId, Placed>, assets: &Assets, hover: Option<Pos2>, want: impl Fn(&Prop) -> bool) {
        let at = hover.map(|h| self.to_map(rect, h));
        let mut list: Vec<&Placed> = props.values().filter(|x| want(&x.prop) && !(self.preview && x.prop.hidden)).collect();
        list.sort_by_key(|x| (x.prop.order, x.prop.id));
        for x in list {
            let near = self.prop == Some(x.prop.id) || at.is_some_and(|a| props::inside(&x.prop, a));
            props::paint(p, x, self.to_screen(rect, x.prop.pos.into()), self.zoom, assets, near, self.rolling);
        }
    }

    /// 고른 물건의 테두리, 크기와 회전 손잡이, 바로 쓰는 버튼.
    fn handles(&mut self, ui: &mut Ui, rect: Rect, scene: &Scene, props: &BTreeMap<ItemId, Placed>, me: &Player, out: &mut Vec<ClientMsg>) {
        let p = ui.painter_at(rect);
        if let Some(d) = self.drawing.and_then(|i| scene.drawings.get(&i)) {
            let off = self.drag.as_ref().filter(|x| matches!(x.what, Held::Drawing(_))).map_or([0.0, 0.0], |x| x.pos);
            let pts: Vec<Pos2> = d.shape.outline().iter().map(|q| self.to_screen(rect, Pos2::from(*q) + Vec2::from(off))).collect();
            let r = Rect::from_points(&pts).expand(d.width * self.zoom + 5.0);
            p.extend(Shape::dashed_line(&[r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()], Stroke::new(1.5_f32, Color32::WHITE), 6.0, 4.0));
        }
        let Some(x) = self.prop.and_then(|i| props.get(&i)) else { return };
        let c = props::corners(&x.prop).map(|q| self.to_screen(rect, q));
        p.add(Shape::closed_line(c.to_vec(), Stroke::new(1.5_f32, if x.prop.locked { MUTED } else { AMBER })));
        if me.gm && !x.prop.locked {
            let top = c[0].lerp(c[1], 0.5);
            let knob = self.knob(x, rect);
            p.line_segment([top, knob], Stroke::new(1.5_f32, AMBER));
            p.circle(knob, 6.0, INK, Stroke::new(2.0_f32, AMBER));
            p.rect(Rect::from_center_size(c[2], Vec2::splat(11.0)), 1.0, INK, Stroke::new(2.0_f32, AMBER));
        }
        if self.drag.is_some() || !(me.gm || x.prop.open) { return; }
        let low = c.iter().fold(c[0], |a, b| if b.y > a.y { *b } else { a }).y;
        let acts = props::actions(x);
        if acts.is_empty() { return; }
        let w = acts.len() as f32 * 58.0;
        let at = pos2((self.to_screen(rect, x.prop.pos.into()).x - w / 2.0).clamp(rect.min.x, (rect.max.x - w).max(rect.min.x)), (low + 30.0).min(rect.max.y - 34.0));
        let mut ui = ui.new_child(UiBuilder::new().id_salt("prop_acts").max_rect(Rect::from_min_size(at, vec2(w + 60.0, 30.0))).layout(Layout::left_to_right(Align::Center)));
        ui.spacing_mut().item_spacing.x = 3.0;
        for (a, n) in acts { if tile(&mut ui, vec2(55.0, 30.0), n, "", false).clicked() { out.push(ClientMsg::ActProp(x.prop.id, a)); } }
    }

    /// 회전 손잡이의 화면 위치.
    fn knob(&self, x: &Placed, rect: Rect) -> Pos2 {
        let c = props::corners(&x.prop).map(|q| self.to_screen(rect, q));
        let top = c[0].lerp(c[1], 0.5);
        top + (top - self.to_screen(rect, x.prop.pos.into())).normalized() * 24.0
    }

    /// 문지르고 있는 자리에서 지워질 그림들의 모습.
    fn rubbed(&self, scene: &Scene, me: &Player) -> HashMap<ItemId, Vec<Drawing>> {
        if self.tool != Tool::Erase || self.stroke.is_empty() { return HashMap::new(); }
        let path = thin(&self.stroke);
        let l = self.active(me);
        scene.drawings.iter().filter(|(_, d)| d.layer == l && (me.gm || d.owner == me.name)).filter_map(|(id, d)| Some((*id, d.rub(&path, self.rubber.0, self.rubber.1)?))).collect()
    }
    fn active(&self, me: &Player) -> Layer { if me.gm { self.layer } else { Layer::Token } }

    /// 오른쪽 클릭하면 서랍을 열지 않고도 자주 하는 일을 할 수 있다.
    fn menu(&mut self, ui: &mut Ui, scene: &Scene, props: &BTreeMap<ItemId, Placed>, me: &Player, out: &mut Vec<ClientMsg>) {
        ui.set_min_width(170.0);
        let (at, held) = self.menu;
        let mut done = false;
        let mut item = |ui: &mut Ui, s: RichText| { let c = ui.add_sized([ui.available_width(), 30.0], Button::new(s)).clicked(); done |= c; c };
        let red = |s: &str| RichText::new(s).color(RED_TEXT);
        match held {
            Some(Held::Token(id)) if scene.tokens.contains_key(&id) => {
                let t = &scene.tokens[&id];
                if !me.gm { if item(ui, format!("{} 고치기", t.name).into()) { self.ask = Some(Ask::Edit(t.id)); } } else {
                    ui.label(heading(&t.name));
                    if item(ui, "속성 고치기".into()) { self.ask = Some(Ask::Edit(t.id)); }
                    if item(ui, "전투에 넣기".into()) { self.ask = Some(Ask::Fight(t.id)); }
                    for (l, name, ..) in LAYERS.iter().filter(|l| l.0 != t.layer) {
                        let tail = if *l == Layer::Gm { " (숨기기)" } else { "" };
                        if item(ui, format!("{name} 레이어로 옮기기{tail}").into()) { out.push(ClientMsg::PutToken(Token { layer: *l, ..t.clone() })); self.selected = None; }
                    }
                    if item(ui, "똑같이 하나 더".into()) { out.push(ClientMsg::PutToken(Token { id: 0, pos: [t.pos[0] + t.cells.max(1.0) * scene.grid.cell, t.pos[1]], ..t.clone() })); }
                    if item(ui, red("삭제")) { out.push(ClientMsg::RemoveToken(t.id)); }
                }
            }
            Some(Held::Prop(id)) if props.contains_key(&id) => {
                let x = &props[&id];
                let p = &x.prop;
                ui.label(heading(props::title_of(p)));
                for (a, n) in props::actions(x) { if item(ui, n.into()) { out.push(ClientMsg::ActProp(id, a)); } }
                if let PropKind::Image { deck: Some(d), .. } = p.kind { if props.contains_key(&d) && item(ui, "덱에 넣기".into()) { out.push(ClientMsg::ActProp(d, PropAct::Put(id))); } }
                if me.gm {
                    if item(ui, "편집".into()) { self.ask = Some(Ask::EditProp(id)); }
                    if item(ui, "복제".into()) { self.ask = Some(Ask::CopyProp(id)); }
                    if item(ui, if p.locked { "잠금 풀기" } else { "잠금" }.into()) { self.ask = Some(Ask::Put(Prop { locked: !p.locked, ..p.clone() })); }
                    if item(ui, if p.hidden { "플레이어에게 보이기" } else { "숨기기" }.into()) { self.ask = Some(Ask::Put(Prop { hidden: !p.hidden, ..p.clone() })); }
                    if item(ui, "맨 앞으로".into()) { self.ask = Some(Ask::Reorder(id, Some(i32::MAX))); }
                    if item(ui, "토큰 아래로".into()) { self.ask = Some(Ask::Reorder(id, None)); }
                    if item(ui, red("삭제")) { out.push(ClientMsg::RemoveProp(id)); }
                }
            }
            Some(Held::Drawing(id)) if scene.drawings.contains_key(&id) => {
                let d = &scene.drawings[&id];
                ui.label(heading("그림"));
                if me.gm { for (l, name, ..) in LAYERS.iter().filter(|l| l.0 != d.layer) { if item(ui, format!("{name} 레이어로 옮기기").into()) { out.push(ClientMsg::Draw(id, Drawing { layer: *l, ..d.clone() })); self.drawing = None; } } }
                if item(ui, "복제".into()) { let g = scene.unit * 0.5; out.push(ClientMsg::Draw(0, Drawing { shape: d.shape.shifted([g, g]), ..d.clone() })); }
                if item(ui, red("삭제")) { out.push(ClientMsg::Erase(id)); self.drawing = None; }
            }
            _ => {
                if me.gm && item(ui, "여기에 새 토큰".into()) { self.ask = Some(Ask::NewToken(clamp(at))); }
                if item(ui, "여기를 알리기 (핑)".into()) { out.push(ClientMsg::MapPing(clamp(at))); }
                if item(ui, "맵 전체 보기".into()) { self.fit(); }
            }
        }
        if done { ui.close_menu(); }
    }

    /// 판 아래쪽에 떠 있는 버튼들. 왼쪽은 화면과 진행, 오른쪽은 레이어와 그 레이어의 도구.
    fn bars(&mut self, ui: &mut Ui, free: Rect, scene: &Scene, tracker: &Tracker, me: &Player, out: &mut Vec<ClientMsg>) {
        let (left, right) = (free.left_bottom() + vec2(12.0, -10.0), free.right_bottom() - vec2(12.0, 10.0));
        corner(ui, "zoom", left, false, 38.0, false, |ui| {
            for (name, f) in [("−", 1.0 / 1.25), ("+", 1.25)] {
                if tile(ui, vec2(36.0, 36.0), name, "", false).clicked() { let m = self.middle(); self.zoom = (self.zoom * f).clamp(0.02, 8.0); self.look_at(m.into()); }
            }
            if tile(ui, vec2(50.0, 36.0), "전체", "", false).on_hover_text("맵 전체 보기 (F)").clicked() { self.fit(); }
            if me.gm {
                if icon_button_sized(ui, Icon::Undo, "되돌리기 (Ctrl+Z)", false, 36.0).clicked() { self.ask = Some(Ask::Undo); }
                if icon_button_sized(ui, Icon::Redo, "다시 하기 (Ctrl+D)", false, 36.0).clicked() { self.ask = Some(Ask::Redo); }
            }
        });
        if !tracker.entries.is_empty() && (me.gm || tracker.round > 0) {
            corner(ui, "turn", left - vec2(0.0, 44.0), false, 46.0, false, |ui| {
                if me.gm {
                    let (name, en) = if tracker.round == 0 { ("전투 시작", "N  START") } else { ("다음 차례", "N  NEXT TURN") };
                    if tile(ui, vec2(128.0, 44.0), name, en, true).clicked() { self.ask = Some(Ask::NextTurn); }
                }
                if let (Some(e), true) = (tracker.current(), tracker.round > 0) { cell(ui, "차례", &e.name); }
            });
        }
        let list = tools(self.active(me));
        // 좁은 창에서도 한 줄에 다 들어가게 줄인다.
        let w = ((free.width() - 40.0) / list.len() as f32 - 4.0).clamp(34.0, 52.0);
        corner(ui, "tools", right, true, 46.0, false, |ui| for (i, (t, name, tip)) in list.iter().enumerate() {
            let on = self.tool == *t;
            let r = tile(ui, vec2(w, 46.0), name, "", on);
            ui.painter().text(r.rect.left_top() + vec2(6.0, 2.0), Align2::LEFT_TOP, KEYS[i].1, FontId::proportional(10.0), if on { INK } else { MUTED });
            if r.on_hover_text(*tip).clicked() { self.hold(*t); }
        });
        let mut y = right - vec2(0.0, 52.0);
        if me.gm {
            corner(ui, "layers", y, true, 32.0, false, |ui| {
                if scene.fog || !scene.daylight { if tile(ui, vec2(104.0, 32.0), "플레이어 시야", "", self.preview).on_hover_text("플레이어에게 보이는 모습을 확인합니다").clicked() { self.preview = !self.preview; } } else { self.preview = false; }
                for (l, name, key, tip) in LAYERS {
                    let on = self.layer == l;
                    let r = tile(ui, vec2(74.0, 32.0), name, "", on);
                    ui.painter().text(r.rect.left_top() + vec2(6.0, 2.0), Align2::LEFT_TOP, key, FontId::proportional(10.0), if on { INK } else { MUTED });
                    if r.on_hover_text(format!("{name} 레이어 다루기 ({key})\n{tip}")).clicked() { self.use_layer(l); }
                }
            });
            y.y -= 42.0;
        }
        self.options(ui, y, scene, me, out);
    }

    fn hold(&mut self, t: Tool) { (self.tool, self.wall_from, self.measured) = (t, None, None); if t != Tool::Select { self.unpick(); } }

    /// 고른 도구의 설정. 그림을 골랐으면 그 그림을 고친다.
    fn options(&mut self, ui: &mut Ui, at: Pos2, scene: &Scene, me: &Player, out: &mut Vec<ClientMsg>) {
        let forms = |ui: &mut Ui, f: &mut Form| for (v, n) in FORMS { ui.selectable_value(f, v, n); };
        let slide = |ui: &mut Ui, name: &str, v: &mut f32, r: std::ops::RangeInclusive<f32>, log: bool, show: String| {
            ui.label(muted(name));
            ui.spacing_mut().slider_width = 74.0;
            ui.add(Slider::new(v, r).logarithmic(log).show_value(false)).on_hover_text(show);
        };
        match self.tool {
            Tool::Measure => { corner(ui, "measure", at, true, 30.0, true, |ui| forms(ui, &mut self.measure)); }
            Tool::Erase => { corner(ui, "erase", at, true, 30.0, true, |ui| {
                let r = self.rubber.0;
                slide(ui, "크기", &mut self.rubber.0, 3.0..=300.0, true, format!("{r:.0}"));
                let s = self.rubber.1;
                slide(ui, "강도", &mut self.rubber.1, 0.05..=1.0, false, format!("{:.0}%", s * 100.0));
                ui.label(muted(format!("{:.0}%", s * 100.0)));
                let l = self.active(me);
                if me.gm && scene.drawings.values().any(|d| d.layer == l) && ui.button("모두 지우기").on_hover_text("이 레이어의 그림을 모두 지웁니다. 되돌릴 수 있습니다.").clicked() { out.push(ClientMsg::EraseAll(l)); }
            }); }
            Tool::Pen | Tool::Shape | Tool::Select => {
                let id = if self.tool == Tool::Select { let Some(i) = self.drawing.filter(|i| scene.drawings.contains_key(i)) else { return }; Some(i) } else { None };
                let old = id.map_or_else(|| self.pen.clone(), |i| scene.drawings[&i].clone());
                let mut d = old.clone();
                let closed = if self.tool == Tool::Shape { self.form != Form::Line } else { d.shape.closed() };
                corner(ui, if closed { "pen_fill" } else { "pen" }, at, true, 30.0, true, |ui| {
                    if self.tool == Tool::Shape { forms(ui, &mut self.form); ui.separator(); }
                    ComboBox::from_id_salt("brush").width(92.0).selected_text(BRUSHES.iter().find(|b| b.0 == d.brush).unwrap().1).show_ui(ui, |ui| for (b, n) in BRUSHES { ui.selectable_value(&mut d.brush, b, n); });
                    ui.color_edit_button_srgb(&mut d.color);
                    let (w, o) = (d.width, d.opacity);
                    slide(ui, "굵기", &mut d.width, 1.0..=120.0, true, format!("{w:.0}"));
                    slide(ui, "진하기", &mut d.opacity, 0.05..=1.0, false, format!("{:.0}%", o * 100.0));
                    if closed {
                        let mut on = if id.is_some() { d.fill > 0.0 } else { self.filled };
                        if ui.checkbox(&mut on, "채우기").changed() { if id.is_some() { d.fill = if on { 0.28 } else { 0.0 }; } else { self.filled = on; } }
                    }
                    if let Some(i) = id { if danger(ui, "삭제").clicked() { out.push(ClientMsg::Erase(i)); self.drawing = None; } }
                });
                if d != old { match id { Some(i) if self.drawing == id => out.push(ClientMsg::Draw(i, d)), Some(_) => {} None => self.pen = d } }
            }
            _ => {}
        }
    }

    /// 글자를 치고 있지 않을 때의 단축키.
    pub fn keys(&mut self, i: &InputState, scene: &Scene, me: &Player) -> Vec<ClientMsg> {
        for ((key, _), (tool, ..)) in KEYS.iter().zip(tools(self.active(me))) { if i.key_pressed(*key) { self.hold(*tool); } }
        if me.gm { for (k, l) in [Key::Z, Key::X, Key::C].iter().zip(LAYERS) { if i.key_pressed(*k) { self.use_layer(l.0); } } }
        // WASD를 누르고 있는 동안 화면을 민다.
        let way = [(Key::A, -1.0, 0.0), (Key::D, 1.0, 0.0), (Key::W, 0.0, -1.0), (Key::S, 0.0, 1.0)].into_iter().filter(|(k, ..)| i.key_down(*k)).fold(Vec2::ZERO, |v, (_, x, y)| v + vec2(x, y));
        self.pan_lock &= way != Vec2::ZERO;
        self.moving = way != Vec2::ZERO && !self.pan_lock;
        if self.moving { self.center += way.normalized() * 900.0 * i.stable_dt.min(0.05) / self.zoom; }
        if i.key_pressed(Key::F) { self.fit(); }
        let g = scene.grid.cell;
        let step = [(Key::ArrowLeft, -g, 0.0), (Key::ArrowRight, g, 0.0), (Key::ArrowUp, 0.0, -g), (Key::ArrowDown, 0.0, g)]
            .into_iter().filter(|(k, ..)| i.key_pressed(*k)).fold(Vec2::ZERO, |v, (_, x, y)| v + vec2(x, y));
        // 고른 토큰이 없으면 내 토큰이 하나뿐일 때 그것을 움직인다.
        let mut mine = scene.tokens.values().filter(|t| !me.gm && t.movable_by(me) && t.owned_by(me));
        let only = match (mine.next(), mine.next()) { (Some(t), None) => Some(t.id), _ => None };
        let Some(t) = self.selected.or(only).and_then(|id| scene.tokens.get(&id)).filter(|t| step != Vec2::ZERO && self.drag.is_none() && t.movable_by(me)) else { return vec![] };
        self.pick_token(t.id);
        let to = clamp(Pos2::from(t.pos) + step);
        if !me.gm && scene.move_blocked(t.pos, to) { return vec![]; }
        vec![ClientMsg::MoveToken { id: t.id, pos: to, done: true }]
    }

    fn to_screen(&self, rect: Rect, p: Pos2) -> Pos2 { rect.center() + (p - self.center) * self.zoom }
    fn to_map(&self, rect: Rect, p: Pos2) -> Pos2 { self.center + (p - rect.center()) / self.zoom }

    fn navigate(&mut self, ui: &Ui, resp: &Response, rect: Rect) {
        let hand = !matches!(self.tool, Tool::Measure | Tool::Pen | Tool::Shape | Tool::Erase);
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

    /// 이 자리에서 잡히는 것. 보이는 순서대로 위에 있는 것부터 찾는다.
    fn grab(&self, scene: &Scene, props: &BTreeMap<ItemId, Placed>, at: Pos2, me: &Player, locked: bool) -> Option<Held> {
        let prop = |above: bool| {
            props.values().filter(|x| (x.prop.order >= 0) == above && (me.gm || x.prop.open) && (locked || !x.prop.locked) && !(self.preview && x.prop.hidden) && props::inside(&x.prop, at))
                .max_by_key(|x| (!props::under_fog(&x.prop), x.prop.order, x.prop.id)).map(|x| Held::Prop(x.prop.id))
        };
        let l = self.active(me);
        let d = 8.0 / self.zoom;
        prop(true).or_else(|| self.hit(scene, at, |t| self.reachable(t)).map(Held::Token)).or_else(|| prop(false))
            .or_else(|| scene.lights.iter().find(|(_, x)| me.gm && at.distance(x.pos.into()) < d * 1.5).map(|(i, _)| Held::Light(*i)))
            .or_else(|| scene.drawings.iter().rev().find(|(_, x)| x.layer == l && (me.gm || x.owner == me.name) && !(me.gm && self.hidden.contains(&l)) && x.touches(at.into(), d)).map(|(i, _)| Held::Drawing(*i)))
    }
    fn pick(&mut self, h: Option<Held>) {
        self.unpick();
        match h {
            Some(Held::Token(i)) => self.selected = Some(i),
            Some(Held::Light(i)) => self.light = Some(i),
            Some(Held::Prop(i) | Held::Size(i) | Held::Turn(i)) => self.prop = Some(i),
            Some(Held::Drawing(i)) => self.drawing = Some(i),
            None => {}
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn use_tool(&mut self, ui: &Ui, resp: &Response, rect: Rect, scene: &Scene, props: &BTreeMap<ItemId, Placed>, me: &Player, out: &mut Vec<ClientMsg>) {
        let click = resp.clicked().then(|| resp.interact_pointer_pos()).flatten().map(|p| self.to_map(rect, p));
        if self.tool == Tool::Select {
            if let Some(p) = resp.interact_pointer_pos().map(|p| self.to_map(rect, p)) {
                if resp.secondary_clicked() {
                    // 잠근 물건도 오른쪽 클릭으로는 찾아 풀 수 있어야 한다.
                    let h = self.grab(scene, props, p, me, true);
                    self.menu = (p, h);
                    if h.is_some() { self.pick(h); }
                }
                if resp.double_clicked() {
                    match self.grab(scene, props, p, me, true) {
                        Some(Held::Token(id)) => self.ask = Some(Ask::Edit(id)),
                        Some(Held::Prop(id)) => match props::actions(&props[&id]).into_iter().next() { Some((a, _)) => out.push(ClientMsg::ActProp(id, a)), None if me.gm => self.ask = Some(Ask::EditProp(id)), None => {} },
                        _ => {}
                    }
                }
            }
        }
        match self.tool {
            Tool::Select => {
                if let Some(at) = click { self.click(scene, props, at, me, out); }
                self.move_things(ui, resp, rect, scene, props, me, out);
            }
            Tool::Ping => if let Some(at) = click { out.push(ClientMsg::MapPing(clamp(at))); },
            Tool::Cut => if let Some(at) = click { self.cut(scene, at, out); },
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
            Tool::Measure | Tool::Pen | Tool::Shape | Tool::Erase => self.draw_tool(ui, resp, rect, me, out),
        }
    }

    fn draw_tool(&mut self, ui: &Ui, resp: &Response, rect: Rect, me: &Player, out: &mut Vec<ClientMsg>) {
        let free = matches!(self.tool, Tool::Pen | Tool::Erase);
        if resp.drag_started_by(PointerButton::Primary) {
            self.stroke = ui.input(|i| i.pointer.press_origin()).map(|p| self.to_map(rect, p)).into_iter().collect();
            self.measured = None;
        } else if let (Tool::Erase, true, Some(p)) = (self.tool, resp.clicked(), resp.interact_pointer_pos()) {
            // 지우개는 한 번 눌러도 지운다.
            let path = vec![clamp(self.to_map(rect, p))];
            return out.push(ClientMsg::Rub { layer: self.active(me), path, radius: self.rubber.0, strength: self.rubber.1 });
        } else if resp.clicked() { self.measured = None; }
        if self.stroke.is_empty() { return; }
        if let Some(p) = ui.input(|i| i.pointer.latest_pos()).map(|p| self.to_map(rect, p)) {
            if free {
                if self.stroke.last().unwrap().distance(p) * self.zoom > 3.0 { self.stroke.push(p); }
            } else {
                self.stroke.truncate(1);
                self.stroke.push(p);
            }
        }
        if resp.dragged_by(PointerButton::Primary) { return; }
        let s = std::mem::take(&mut self.stroke);
        if self.tool == Tool::Erase { return out.push(ClientMsg::Rub { layer: self.active(me), path: thin(&s), radius: self.rubber.0, strength: self.rubber.1 }); }
        if s.len() < 2 { return; }
        let (a, b) = (clamp(s[0]), clamp(*s.last().unwrap()));
        let shape = match self.tool {
            Tool::Pen => Figure::Free(thin(&s)),
            Tool::Shape => self.form.figure(a, b),
            _ => { self.measured = Some((a, b)); return }
        };
        out.push(ClientMsg::Draw(0, self.draft(shape, me)));
    }
    /// 지금 붓으로 그린 그림.
    fn draft(&self, shape: Figure, me: &Player) -> Drawing {
        let fill = if self.filled && shape.closed() { 0.28 } else { 0.0 };
        Drawing { shape, fill, layer: self.active(me), ..self.pen.clone() }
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

    fn click(&mut self, scene: &Scene, props: &BTreeMap<ItemId, Placed>, at: Pos2, me: &Player, out: &mut Vec<ClientMsg>) {
        let h = self.grab(scene, props, at, me, false);
        let door = || scene.walls.iter().find(|(_, w)| me.gm && matches!(w.kind, WallKind::Door { .. }) && sight::near_segment(at.into(), w.a, w.b, 8.0 / self.zoom));
        if let (None | Some(Held::Drawing(_)), Some((id, w))) = (h, door()) {
            if let WallKind::Door { open } = w.kind { out.push(ClientMsg::PutWall(*id, Wall { kind: WallKind::Door { open: !open }, ..*w })); }
            return self.pick(None);
        }
        self.pick(h);
    }

    /// 벽과 조명을 치운다.
    fn cut(&self, scene: &Scene, at: Pos2, out: &mut Vec<ClientMsg>) {
        let d = 9.0 / self.zoom;
        if let Some((id, _)) = scene.lights.iter().find(|(_, l)| at.distance(l.pos.into()) < d * 1.5) { return out.push(ClientMsg::RemoveLight(*id)); }
        if let Some((id, _)) = scene.walls.iter().find(|(_, w)| sight::near_segment(at.into(), w.a, w.b, d)) { out.push(ClientMsg::RemoveWall(*id)); }
    }

    #[allow(clippy::too_many_arguments)]
    fn move_things(&mut self, ui: &Ui, resp: &Response, rect: Rect, scene: &Scene, props: &BTreeMap<ItemId, Placed>, me: &Player, out: &mut Vec<ClientMsg>) {
        if resp.drag_started_by(PointerButton::Primary) {
            if let Some(o) = ui.input(|i| i.pointer.press_origin()) {
                let at = self.to_map(rect, o);
                // 고른 물건의 손잡이가 다른 것보다 먼저 잡힌다.
                let handle = self.prop.and_then(|i| props.get(&i)).filter(|x| me.gm && !x.prop.locked).and_then(|x| {
                    let c = self.to_screen(rect, props::corners(&x.prop)[2]);
                    if o.distance(c) < 11.0 { Some(Held::Size(x.prop.id)) } else if o.distance(self.knob(x, rect)) < 11.0 { Some(Held::Turn(x.prop.id)) } else { None }
                });
                if let Some(what) = handle.or_else(|| self.grab(scene, props, at, me, false)) {
                    let pos = match what { Held::Token(id) => scene.tokens[&id].pos, Held::Light(id) => scene.lights[&id].pos, Held::Prop(id) => props[&id].prop.pos, _ => [0.0, 0.0] };
                    self.pick(Some(what));
                    let grab = if matches!(what, Held::Size(_) | Held::Turn(_)) { Vec2::ZERO } else { Pos2::from(pos) - at };
                    self.drag = Some(Drag { what, grab, pos, last_sent: pos, sent: Instant::now() });
                }
            }
        }
        // 드래그하는 사이 GM이 지웠거나 권한을 거뒀으면 놓는다.
        let alive = |d: &Drag| match d.what {
            Held::Token(id) => scene.tokens.get(&id).is_some_and(|t| t.movable_by(me)),
            Held::Light(id) => scene.lights.contains_key(&id),
            Held::Prop(id) | Held::Size(id) | Held::Turn(id) => props.get(&id).is_some_and(|x| !x.prop.locked && (me.gm || x.prop.open)),
            Held::Drawing(id) => scene.drawings.contains_key(&id),
        };
        if self.drag.as_ref().is_some_and(|d| !alive(d)) { self.drag = None; }
        let pointer = ui.input(|i| i.pointer.latest_pos()).map(|p| self.to_map(rect, p));
        let (shift, held) = (ui.input(|i| i.modifiers.shift), resp.dragged_by(PointerButton::Primary));
        let Some(d) = &mut self.drag else { return };
        // 크기와 각도는 물건을 통째로 다시 보낸다.
        if let Held::Size(id) | Held::Turn(id) = d.what {
            let mut x = props[&id].prop.clone();
            if let Some(p) = pointer {
                let v = p - Pos2::from(x.pos);
                if let Held::Turn(_) = d.what {
                    let a = v.angle().to_degrees() + 90.0;
                    x.angle = if shift { (a / 15.0).round() * 15.0 } else { a.round() }.rem_euclid(360.0);
                } else {
                    let q = emath::Rot2::from_angle(-x.angle.to_radians()) * v * 2.0;
                    // 그림의 비율은 Shift를 눌러야 바뀐다.
                    let k = (q.x / x.size[0]).max(q.y / x.size[1]);
                    x.size = if shift { [q.x, q.y] } else { x.size.map(|s| s * k) }.map(|s| s.clamp(12.0, 20_000.0));
                }
            }
            if !held { self.drag = None; } else if d.sent.elapsed() < SEND_EVERY { ui.ctx().request_repaint_after(SEND_EVERY); return; } else { d.sent = Instant::now(); }
            if x != props[&id].prop { self.ask = Some(Ask::Put(x)); }
            return;
        }
        let mut send = |d: &Drag, done| out.push(match d.what {
            Held::Token(id) => ClientMsg::MoveToken { id, pos: d.pos, done },
            Held::Light(id) => ClientMsg::PutLight(id, Light { pos: d.pos, ..scene.lights[&id] }),
            Held::Prop(id) => ClientMsg::MoveProp { id, pos: d.pos, done },
            // 그림은 놓을 때 한 번만 보낸다. `pos`는 옮긴 거리다.
            Held::Drawing(id) => { if !done || d.pos == [0.0, 0.0] { return; } let x = &scene.drawings[&id]; ClientMsg::Draw(id, Drawing { shape: x.shape.shifted(d.pos), ..x.clone() }) }
            Held::Size(_) | Held::Turn(_) => return,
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
        if !held {
            send(d, true);
            // 뽑은 카드를 덱 위에 놓으면 덱으로 돌아간다.
            if let Held::Prop(id) = d.what {
                if let PropKind::Image { deck: Some(k), .. } = props[&id].prop.kind {
                    if props.get(&k).is_some_and(|x| props::inside(&x.prop, d.pos.into())) { out.push(ClientMsg::ActProp(k, PropAct::Put(id))); }
                }
            }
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
            let far = scene.extent()[0].hypot(scene.extent()[1]);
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
                let y = tag(painter, c + vec2(0.0, r + 6.0), &name, if other { MUTED } else { TEXT });
                let marks: Vec<String> = tracker.entries.iter().filter(|e| e.token == Some(t.id)).flat_map(|e| &e.conditions).map(|c| match c.turns { Some(n) => format!("{} {n}", c.name), None => c.name.clone() }).collect();
                if !marks.is_empty() { tag(painter, pos2(c.x, y + 4.0), &marks.join(" · "), RED_TEXT); }
            }
        }
        if self.tool != Tool::Select { if hover.is_some() { ui.ctx().set_cursor_icon(CursorIcon::Crosshair); } }
        else if self.drag.is_some() { ui.ctx().set_cursor_icon(CursorIcon::Grabbing); }
        else if hovered.is_some_and(|id| self.reachable(&scene.tokens[&id])) { ui.ctx().set_cursor_icon(CursorIcon::Grab); }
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
        let to = |q: Pt| self.to_screen(rect, q.into());
        if let (Tool::Erase, Some(h)) = (self.tool, hover) {
            let r = self.rubber.0 * self.zoom;
            p.circle(h, r, Color32::from_white_alpha(18), Stroke::new(3.0_f32, Color32::from_black_alpha(140)));
            p.circle_stroke(h, r, Stroke::new(1.5_f32, Color32::WHITE));
        } else if let (Tool::Pen, Some(h)) = (self.tool, hover) {
            p.circle_stroke(h, (self.pen.width * self.zoom / 2.0).max(1.5), Stroke::new(1.0_f32, color(self.pen.color)));
        }
        if let (Tool::Measure, Some((a, b))) = (self.tool, self.measured) { ink::measuring(p, self.measure, a, b, &scene.grid, to); }
        let [a, .., b] = self.stroke[..] else { return };
        let me = Player { id: 0, name: String::new(), gm: self.gm };
        match self.tool {
            Tool::Pen => ink::drawing(p, &self.draft(Figure::Free(self.stroke.iter().map(|p| (*p).into()).collect()), &me), self.zoom, 1.0, to),
            Tool::Shape => ink::drawing(p, &self.draft(self.form.figure(a.into(), b.into()), &me), self.zoom, 1.0, to),
            Tool::Measure => ink::measuring(p, self.measure, a.into(), b.into(), &scene.grid, to),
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
            tag(p, c + vec2(0.0, 12.0), by, TEXT);
            p.ctx().request_repaint();
        }
    }

}

/// 긴 선은 점을 고르게 솎아 보낸다.
fn thin(s: &[Pos2]) -> Vec<Pt> {
    let mut v: Vec<Pt> = s.iter().step_by(s.len().div_ceil(MAX_STROKE - 1).max(1)).map(|p| clamp(*p)).collect();
    if let Some(l) = s.last().map(|p| clamp(*p)) { if v.last() != Some(&l) { v.push(l); } }
    v
}

/// 맵 그림. `cover`면 비율을 지키며 채우고 넘치는 곳을 자르고, 아니면 자리에 맞춰 늘인다.
fn picture(p: &Painter, assets: &Assets, m: &MapImage, r: Rect, cover: bool) {
    match assets.images.get(&m.asset) {
        Some(Img::Ready(t)) => {
            let s = t.size_vec2();
            let k = if cover { let k = (r.width() / s.x).max(r.height() / s.y); vec2(r.width() / (s.x * k), r.height() / (s.y * k)) } else { Vec2::splat(1.0) };
            p.image(t.id(), r, Rect::from_center_size(pos2(0.5, 0.5), k), Color32::WHITE);
        }
        state => {
            p.rect_filled(r, 0.0, INK);
            let text = match state {
                Some(Img::Failed) => "맵 이미지를 읽을 수 없습니다".to_string(),
                Some(Img::Loading(p)) => format!("맵 받는 중 {:.0}%", p * 100.0),
                _ => "맵 받는 중".to_string(),
            };
            p.text(r.intersect(p.clip_rect()).center(), Align2::CENTER_CENTER, text, bold(16.0), TEXT);
        }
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
