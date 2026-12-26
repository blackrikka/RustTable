//! 맵과 토큰을 그리고 마우스 도구로 다루는 판.
use crate::{assets::{Assets, Img}, fog::{Beam, Fog, Frame as FogFrame, Sight}, ink::{self, tag, Form, BRUSHES, FORMS}, props::{self, Placed}, text, theme::*, weather};
use eframe::egui::{Align, *};
use rt_core::{draw::{Drawing, Shape as Figure, MAX_STROKE}, prop::{Align as Side, Face, Prop, PropAct, PropKind, Text}, room::Rules, sight, table::{Bar, GridKind, ItemId, Layer, Light, MapImage, Player, Pt, Scene, Token, TokenId, Wall, WallKind, MAX_COORD}, tracker::Tracker};
use rt_net::proto::ClientMsg;
use std::{collections::{BTreeMap, HashMap, HashSet}, sync::Arc, time::{Duration, Instant}};

/// 드래그 중 위치를 보내는 간격.
const SEND_EVERY: Duration = Duration::from_millis(40);

#[derive(Clone, Copy, PartialEq)]
pub enum Tool { Select, Pan, Measure, Ping, Pen, Shape, Text, Erase, Wall, Door, Window, Light, Cut }

struct ToolRow { tool: Tool, icon: Icon, name: &'static str, key: (Key, &'static str), about: &'static str }
const fn row(tool: Tool, icon: Icon, name: &'static str, key: Key, label: &'static str, about: &'static str) -> ToolRow { ToolRow { tool, icon, name, key: (key, label), about } }

/// 왼쪽 도구창의 도구. 어느 레이어에서나 같은 자리와 단축키를 쓴다. 벽부터는 GM만 쓴다.
const TOOLS: [ToolRow; 13] = [
    row(Tool::Select, Icon::Cursor, "선택", Key::Num1, "1", "고르고 끌어 옮깁니다. 고른 레이어의 것만 잡힙니다."),
    row(Tool::Pan, Icon::Move, "화면 이동", Key::H, "H", "어디를 끌어도 화면만 움직입니다"),
    row(Tool::Measure, Icon::Ruler, "측정", Key::Num2, "2", "끌어서 거리와 도형의 크기를 잽니다. 나만 보입니다."),
    row(Tool::Ping, Icon::Ping, "핑", Key::P, "P", "누른 곳을 모두에게 알립니다"),
    row(Tool::Pen, Icon::Brush, "붓", Key::Num3, "3", "끌어서 자유롭게 그립니다"),
    row(Tool::Shape, Icon::Shapes, "도형", Key::Num4, "4", "끌어서 도형을 그립니다"),
    row(Tool::Text, Icon::Text, "텍스트", Key::T, "T", "누른 곳에 글을 씁니다. 쓴 글을 누르면 다시 고칩니다."),
    row(Tool::Erase, Icon::Eraser, "지우개", Key::Num5, "5", "고른 레이어의 그림을 문질러 지웁니다"),
    row(Tool::Wall, Icon::Wall, "벽", Key::Num6, "6", "모서리를 차례로 누르고 오른쪽 클릭으로 끝냅니다. Alt를 누르면 격자에 붙지 않습니다."),
    row(Tool::Door, Icon::Door, "문", Key::Num7, "7", "양 끝을 누릅니다. 선택 도구로 눌러 여닫습니다."),
    row(Tool::Window, Icon::Window, "창문", Key::Num8, "8", "양 끝을 누릅니다. 보이지만 지나갈 수 없습니다."),
    row(Tool::Light, Icon::Bulb, "조명", Key::Num9, "9", "누른 곳에 빛을 놓습니다. 놓은 빛을 누르면 고칩니다."),
    row(Tool::Cut, Icon::Hammer, "철거", Key::Num0, "0", "벽, 문, 창문, 조명을 눌러 지웁니다"),
];
const FREE_TOOLS: usize = 8;

pub struct LayerRow { pub layer: Layer, pub icon: Icon, pub name: &'static str, pub key: (Key, &'static str), pub about: &'static str }
/// GM이 골라 다루는 레이어와 단축키.
pub const LAYERS: [LayerRow; 3] = [
    LayerRow { layer: Layer::Token, icon: Icon::Token, name: "토큰", key: (Key::X, "X"), about: "플레이어는 조작 권한이 있는 토큰만 옮깁니다" },
    LayerRow { layer: Layer::Gm, icon: Icon::Mask, name: "GM", key: (Key::C, "C"), about: "GM에게만 보입니다" },
    LayerRow { layer: Layer::Map, icon: Icon::Map, name: "맵", key: (Key::Z, "Z"), about: "플레이어는 보기만 하고 만질 수 없습니다" },
];
pub fn layer_name(l: Layer) -> &'static str { LAYERS.iter().find(|x| x.layer == l).unwrap().name }

/// 판에서 눌렀지만 다른 패널이 처리할 일.
pub enum Ask { Edit(TokenId), EditProp(ItemId), Put(Prop), NewText(Text, Pt, Pt), NextTurn, Note(String) }

#[derive(Clone, Copy, PartialEq)]
pub enum Held { Token(TokenId), Light(ItemId), Prop(ItemId), /** 물건의 크기를 바꾼다 */ Size(ItemId), /** 물건을 돌린다 */ Turn(ItemId), Drawing(ItemId) }

/// 한 레이어 안에서 순서를 섞어 겹치는 것들.
#[derive(Clone, Copy)]
enum Thing<'a> { Token(&'a Token), Prop(&'a Placed) }

/// 쓰고 있는 글. `id`가 0이면 새 글이고 `at`은 왼쪽 위, 아니면 가운데다.
struct Writing { id: ItemId, at: Pt, text: Text, focus: bool }

struct Ping { by: String, at: Pos2, since: Instant, focus: bool }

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
    /// 새로 놓는 물건을 받으면 바로 고르고, 참이면 설정 창도 연다.
    pub want_prop: Option<bool>,
    writing: Option<Writing>,
    finish: bool,
    /// 글 도구로 새로 쓸 때의 모양.
    style: Text,
    /// 고른 토큰의 상태 바가 그려진 자리와, 고치고 있는 값.
    bar_rects: Vec<(TokenId, usize, Rect)>,
    bar_edit: Option<(TokenId, usize, String, Pos2)>,
    /// 화면을 여기로 부드럽게 옮긴다.
    glide: Option<Pos2>,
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
    pings: Vec<Ping>,
    fog: Fog,
    scene_no: u64,
    rev: u64,
    sight: Option<(u64, bool, Option<TokenId>, Arc<Sight>, Arc<HashSet<TokenId>>)>,
    pub effects: bool,
    pub ask: Option<Ask>,
    /// 오른쪽 메뉴를 연 자리와 그 아래에 있던 것.
    pub menu: (Pos2, Option<Held>),
}

impl Default for Board {
    fn default() -> Self {
        Board {
            center: Pos2::ZERO, zoom: 1.0, tool: Tool::Select, drag: None, stroke: vec![], wall_from: None, shown: HashMap::new(), selected: None, light: None,
            pen: Drawing { width: 6.0, ..Drawing::new(Figure::Free(vec![]), [230, 84, 52]) }, filled: true, form: Form::Circle, measure: Form::Line, rubber: (24.0, 1.0), measured: None,
            prop: None, drawing: None, prop_edit: None, want_prop: None, writing: None, finish: false, style: Text::default(), bar_rects: vec![], bar_edit: None, glide: None, free: Rect::NOTHING, moving: false, rolling: false, pan_lock: false, rect: Rect::NOTHING, layer: Layer::Token, hidden: HashSet::new(), gm: false, preview: false, fit_wanted: true, pings: vec![], fog: Fog::default(), scene_no: 0, rev: 0, sight: None, effects: true, ask: None, menu: (Pos2::ZERO, None),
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
        (self.drag, self.wall_from, self.measured, self.writing, self.glide) = (None, None, None, None, None);
        self.unpick();
    }
    pub fn unpick(&mut self) { (self.selected, self.light, self.prop, self.drawing, self.bar_edit) = (None, None, None, None, None); }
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
        if self.writing.take().is_some() || self.bar_edit.take().is_some() { return true; }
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
        }
        self.hidden.remove(&l);
    }
    pub fn ping(&mut self, by: String, at: Pt, focus: bool) {
        self.pings.push(Ping { by, at: at.into(), since: Instant::now(), focus });
        if focus { self.glide = Some(at.into()); }
    }

    /// 판을 그린다. 돌려주는 [`Response`]에는 오른쪽 클릭 메뉴를 붙인다.
    #[allow(clippy::too_many_arguments)]
    pub fn show(&mut self, ui: &mut Ui, scene: &Scene, props: &BTreeMap<ItemId, Placed>, assets: &Assets, tracker: &Tracker, me: &Player) -> (Vec<ClientMsg>, Response) {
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
        self.write(ui, rect, props);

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
        let ghost = self.rubbed(scene, me);
        let sketch = |l: Layer| {
            let mut list: Vec<_> = scene.drawings.iter().filter(|(_, d)| d.layer == l && !(gm && hidden.contains(&l))).collect();
            list.sort_by_key(|(id, d)| (d.order, **id));
            // 다루지 않는 레이어도 알아볼 수 있을 만큼만 흐리게 한다.
            let a = if l == Layer::Gm { 0.8 } else if gm && !preview && layer != l { 0.85 } else { 1.0 };
            for (id, d) in list {
                match ghost.get(id) {
                    // 문지르는 동안에는 지워질 모습을 미리 보여 준다.
                    Some(rest) => for d in rest { ink::drawing(&painter, d, zoom, a, |p| screen(p.into())); },
                    None => {
                        let moved = dragged.as_ref().filter(|x| x.0 == Held::Drawing(*id)).map(|x| Drawing { shape: d.shape.shifted(x.1), ..d.clone() });
                        ink::drawing(&painter, moved.as_ref().unwrap_or(d), zoom, a, |p| screen(p.into()));
                    }
                }
            }
        };
        sketch(Layer::Map);
        if scene.grid.show { self.grid(&painter, rect, Some(map), scene); }

        self.look(scene, me);
        let sight = self.sight.as_ref().map(|s| s.3.clone()).unwrap();
        let hover = resp.hover_pos();
        self.bar_rects.clear();
        self.ease(ui, scene);
        let view = Look { ui, painter: &painter, rect, scene, props, assets, tracker, me, hovered: hover.and_then(|p| self.hovered(scene, props, self.to_map(rect, p), me)) };
        self.things(&view, Layer::Map, None);
        sketch(Layer::Token);
        self.things(&view, Layer::Token, Some(false));
        for w in scene.walls.values() {
            if let WallKind::Door { open } = w.kind { self.door(&painter, rect, w, open); }
        }
        if sight.masked || !sight.daylight {
            // 배경 그림은 맵 밖의 화면이라 어둠으로 덮지 않는다.
            let area = if scene.background.is_some() { map.intersect(rect) } else { rect };
            if area.is_positive() {
                let o = self.to_map(rect, area.min);
                self.fog.paint(&painter, area, sight, FogFrame { scene: self.scene_no, rev: self.rev, origin: o.into(), zoom: self.zoom, map: Some(size.into()) });
            }
        }
        self.things(&view, Layer::Token, Some(true));
        if self.effects {
            weather::paint(&painter, map.intersect(rect), scene.weather, ui.input(|i| i.time) as f32);
            if scene.weather != rt_core::table::Weather::Clear { ui.ctx().request_repaint_after(Duration::from_millis(30)); }
        }
        if me.gm && !self.preview {
            sketch(Layer::Gm);
            self.things(&view, Layer::Gm, None);
            self.gm_marks(&painter, rect, scene);
        }
        let over = view.hovered;
        drop(view);
        self.cursor(ui, scene, props, over, hover, me);
        self.preview_tool(ui, &painter, rect, scene, hover);
        self.show_pings(&painter, free);
        self.handles(ui, rect, scene, props, me, &mut out);
        self.bar_editor(ui, scene, me, &mut out);
        self.bars(ui, free, scene, props, tracker, me, &mut out);
        // 설명은 고르거나 끌지 않을 때 마우스 옆에 뜬다.
        let tip = match over {
            _ if self.drag.is_some() || ui.ctx().is_context_menu_open() => None,
            Some(Held::Token(i)) => scene.tokens.get(&i).map(|t| t.tip.clone()),
            Some(Held::Prop(i)) => props.get(&i).and_then(|x| match &x.prop.kind { PropKind::Pin { text, .. } => Some(text.clone()), _ => None }),
            _ => None,
        };
        let resp = match tip.filter(|t| !t.trim().is_empty()) { Some(t) => resp.on_hover_text_at_pointer(t), None => resp };
        (out, resp)
    }

    /// 다른 사람이 옮긴 토큰을 부드럽게 따라가게 한다.
    fn ease(&mut self, ui: &Ui, scene: &Scene) {
        self.shown.retain(|id, _| scene.tokens.contains_key(id));
        let k = 1.0 - (-ui.input(|i| i.stable_dt).min(0.1) * 18.0).exp();
        for t in scene.tokens.values() {
            let held = self.drag.as_ref().filter(|d| d.what == Held::Token(t.id)).map(|d| Pos2::from(d.pos));
            let to = held.unwrap_or(t.pos.into());
            let shown = self.shown.entry(t.id).or_insert(to);
            if held.is_some() || shown.distance(to) * self.zoom < 0.5 { *shown = to; } else { *shown += (to - *shown) * k; ui.ctx().request_repaint(); }
        }
    }

    /// 이 레이어에서 지금 보이는 것들. 뒤에 있는 것이 위다.
    fn list<'a>(&self, scene: &'a Scene, props: &'a BTreeMap<ItemId, Placed>, l: Layer, me: &Player) -> Vec<(bool, Thing<'a>)> {
        if self.gm && (self.hidden.contains(&l) || (self.preview && l == Layer::Gm)) { return vec![]; }
        let seen = self.sight.as_ref().filter(|s| s.3.masked).map(|s| s.4.clone());
        let tokens = scene.tokens.values().filter(|t| t.layer == l && seen.as_ref().map_or(true, |s| s.contains(&t.id))).map(|t| (self.above_fog(t, me), Thing::Token(t)));
        let clear = me.gm && !self.preview;
        let things = props.values().filter(|x| x.prop.layer == l).map(|x| (clear || !props::under_fog(&x.prop), Thing::Prop(x)));
        let mut v: Vec<_> = tokens.chain(things).collect();
        v.sort_by_key(|(above, t)| match t { Thing::Token(t) => (*above, t.order, 1, t.id), Thing::Prop(x) => (*above, x.prop.order, 0, x.prop.id) });
        v
    }

    fn things(&mut self, v: &Look, l: Layer, above: Option<bool>) {
        for (up, t) in self.list(v.scene, v.props, l, v.me) {
            if above.is_some_and(|a| a != up) { continue; }
            match t {
                Thing::Token(t) => self.token(v, t),
                Thing::Prop(x) => {
                    if self.writing.as_ref().is_some_and(|w| w.id == x.prop.id) { continue; }
                    let near = self.prop == Some(x.prop.id) || v.hovered == Some(Held::Prop(x.prop.id));
                    props::paint(v.painter, x, self.to_screen(v.rect, x.prop.pos.into()), self.zoom, v.assets, near, self.rolling, self.dim(l));
                }
            }
        }
    }
    /// 레이어를 구분하는 진하기. 다루지 않는 레이어도 또렷하게 남긴다.
    fn dim(&self, l: Layer) -> f32 { if !self.gm || self.preview { 1.0 } else if l == Layer::Gm { 0.65 } else if self.layer == Layer::Map && l == Layer::Token { 0.8 } else { 1.0 } }

    /// 마우스 아래에 보이는 것. 고를 수 없는 것도 이름은 알려 준다.
    fn hovered(&self, scene: &Scene, props: &BTreeMap<ItemId, Placed>, at: Pos2, me: &Player) -> Option<Held> {
        [Layer::Gm, Layer::Token, Layer::Map].into_iter().find_map(|l| self.list(scene, props, l, me).into_iter().rev().find_map(|(_, t)| self.touch_at(scene, t, at)))
    }
    fn touch_at(&self, scene: &Scene, t: Thing, at: Pos2) -> Option<Held> {
        match t {
            Thing::Token(t) => (at.distance(t.pos.into()) <= radius(t, scene).max(8.0 / self.zoom)).then_some(Held::Token(t.id)),
            Thing::Prop(x) => props::inside(&x.prop, at).then_some(Held::Prop(x.prop.id)),
        }
    }

    fn cursor(&self, ui: &Ui, scene: &Scene, props: &BTreeMap<ItemId, Placed>, over: Option<Held>, hover: Option<Pos2>, me: &Player) {
        let set = |c| ui.ctx().set_cursor_icon(c);
        if hover.is_none() { return; }
        match self.tool {
            Tool::Pan => set(if ui.input(|i| i.pointer.primary_down()) { CursorIcon::Grabbing } else { CursorIcon::Grab }),
            Tool::Text => set(CursorIcon::Text),
            Tool::Select if self.drag.is_some() => set(CursorIcon::Grabbing),
            Tool::Select => match over {
                Some(Held::Token(i)) if scene.tokens[&i].layer == self.active(me) && scene.can_move(&scene.tokens[&i], me) => set(CursorIcon::Grab),
                Some(Held::Prop(i)) if props[&i].prop.layer == self.active(me) && !props[&i].prop.locked && props[&i].prop.movable_by(me) => set(CursorIcon::Grab),
                _ => {}
            },
            _ => set(CursorIcon::Crosshair),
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
        if x.prop.mine(me) && !x.prop.locked && !matches!(x.prop.kind, PropKind::Pin { .. }) {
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

    /// 판 아래쪽에 떠 있는 버튼들. 왼쪽은 화면과 진행, 오른쪽은 고른 도구의 설정.
    #[allow(clippy::too_many_arguments)]
    fn bars(&mut self, ui: &mut Ui, free: Rect, scene: &Scene, props: &BTreeMap<ItemId, Placed>, tracker: &Tracker, me: &Player, out: &mut Vec<ClientMsg>) {
        let (left, right) = (free.left_bottom() + vec2(12.0, -10.0), free.right_bottom() - vec2(16.0, 14.0));
        corner(ui, "zoom", left, false, 36.0, false, |ui| {
            for (name, f) in [("−", 1.0 / 1.25), ("+", 1.25)] {
                if tile(ui, vec2(34.0, 34.0), name, "", false).on_hover_text(if f > 1.0 { "확대" } else { "축소" }).clicked() { let m = self.middle(); self.zoom = (self.zoom * f).clamp(0.02, 8.0); self.look_at(m.into()); }
            }
            if icon_button_sized(ui, Icon::Frame, "맵 전체 보기 (F)", false, 34.0).clicked() { self.fit(); }
        });
        if !tracker.entries.is_empty() && (me.gm || tracker.round > 0) {
            corner(ui, "turn", left - vec2(0.0, 42.0), false, 44.0, false, |ui| {
                if me.gm {
                    let (name, en) = if tracker.round == 0 { ("전투 시작", "N  START") } else { ("다음 차례", "N  NEXT TURN") };
                    if tile(ui, vec2(128.0, 44.0), name, en, true).clicked() { self.ask = Some(Ask::NextTurn); }
                }
                if let (Some(e), true) = (tracker.current(), tracker.round > 0) { cell(ui, "차례", &e.name); }
            });
        }
        self.options(ui, right, scene, props, me, out);
    }

    /// 왼쪽 세로 도구창. 위는 도구, 아래에는 레이어를 붙박아 둔다.
    pub fn tool_panel(&mut self, ui: &mut Ui, scene: &Scene, me: &Player, rules: Rules, open: &mut bool) {
        ui.spacing_mut().item_spacing = vec2(3.0, 3.0);
        let w = ui.available_width();
        if key_button(ui, vec2(w, 20.0), Icon::Left, "도구창 접기", "", "F10으로 접고 펼칩니다. 접어도 단축키는 듣습니다.", false).clicked() { *open = false; }
        if !me.gm || (!scene.fog && scene.daylight) { self.preview = false; }
        let lens = me.gm && (scene.fog || !scene.daylight);
        let foot = if me.gm { 3.0 * 33.0 + 8.0 + if lens { 33.0 } else { 0.0 } } else { 0.0 };
        let list = if me.gm { &TOOLS[..] } else { &TOOLS[..FREE_TOOLS] };
        // 창이 낮으면 버튼을 조금 줄이고, 그래도 모자라면 굴려서 본다.
        let room = ui.available_height() - foot - 3.0;
        let h = (room / list.len() as f32 - 3.0).clamp(28.0, 36.0);
        ScrollArea::vertical().id_salt("tools").max_height(room).auto_shrink([false, true]).scroll_bar_visibility(scroll_area::ScrollBarVisibility::AlwaysHidden).show(ui, |ui| for t in list {
            let live = me.gm || match t.tool { Tool::Pen | Tool::Shape | Tool::Text => rules.draw, Tool::Ping => rules.ping, _ => true };
            ui.add_enabled_ui(live, |ui| if key_button(ui, vec2(w, h), t.icon, t.name, t.key.1, if live { t.about } else { "GM이 막아 두었습니다" }, self.tool == t.tool).clicked() { self.hold(t.tool); });
        });
        if !me.gm { return; }
        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            for l in LAYERS.iter().rev() {
                ui.allocate_ui_with_layout(vec2(w, 30.0), Layout::left_to_right(Align::Center), |ui| {
                    if key_button(ui, vec2(w - 21.0, 30.0), l.icon, &format!("{} 레이어", l.name), l.key.1, l.about, self.layer == l.layer).clicked() { self.use_layer(l.layer); }
                    let show = !self.hidden.contains(&l.layer);
                    let (r, resp) = ui.allocate_exact_size(vec2(18.0, 30.0), Sense::click());
                    let name = format!("{} 레이어 {}", l.name, if show { "감추기" } else { "보기" });
                    named(ui, &name, r);
                    if resp.hovered() { ui.painter().rect_filled(r, 2.0, EDGE); }
                    icon(ui.painter(), Rect::from_center_size(r.center(), Vec2::splat(13.0)), if show { Icon::Eye } else { Icon::EyeOff }, if show { MUTED } else { RED_TEXT });
                    resp.widget_info(|| WidgetInfo::selected(WidgetType::Checkbox, true, show, &name));
                    if resp.on_hover_text(format!("{name}\n내 화면에서만 바뀝니다")).clicked() { if show { self.hidden.insert(l.layer); if self.layer == l.layer { self.unpick(); } } else { self.hidden.remove(&l.layer); } }
                });
            }
            rule(ui);
            if lens && key_button(ui, vec2(w, 30.0), Icon::Eye, "플레이어 시야", "", "플레이어에게 보이는 모습을 확인합니다", self.preview).clicked() { self.preview = !self.preview; }
        });
    }

    fn hold(&mut self, t: Tool) {
        if self.writing.is_some() { self.finish = true; }
        (self.tool, self.wall_from, self.measured) = (t, None, None);
        self.stroke.clear();
        if t != Tool::Select && t != Tool::Pan { self.unpick(); }
    }

    /// 고른 도구의 설정. 그림을 골랐으면 그 그림을 고친다.
    fn options(&mut self, ui: &mut Ui, at: Pos2, scene: &Scene, props: &BTreeMap<ItemId, Placed>, me: &Player, out: &mut Vec<ClientMsg>) {
        let forms = |ui: &mut Ui, f: &mut Form| for (v, n) in FORMS { ui.selectable_value(f, v, n); };
        let slide = |ui: &mut Ui, name: &str, v: &mut f32, r: std::ops::RangeInclusive<f32>, log: bool, show: String| {
            ui.label(muted(name));
            ui.spacing_mut().slider_width = 74.0;
            ui.add(Slider::new(v, r).logarithmic(log).show_value(false)).on_hover_text(show);
        };
        // 쓰고 있는 글, 고른 글, 다음에 쓸 글의 모양.
        let picked = self.prop.and_then(|i| props.get(&i)).filter(|x| matches!(self.tool, Tool::Select | Tool::Pan) && x.prop.mine(me)).and_then(|x| match &x.prop.kind { PropKind::Text(t) => Some((x.prop.clone(), t.clone())), _ => None });
        if self.tool == Tool::Text || picked.is_some() {
            let old = self.writing.as_ref().map(|w| w.text.clone()).or(picked.as_ref().map(|p| p.1.clone())).unwrap_or_else(|| self.style.clone());
            let mut t = old.clone();
            corner(ui, "text", at, true, 30.0, true, |ui| text_options(ui, &mut t));
            if t != old {
                self.style = Text { text: String::new(), ..t.clone() };
                if let Some(w) = &mut self.writing { w.text = t; } else if let Some((mut p, _)) = picked { p.size = text::measure(ui.ctx(), &t); p.kind = PropKind::Text(t); self.ask = Some(Ask::Put(p)); }
            }
            return;
        }
        if let Some((id, l)) = self.light.and_then(|id| Some((id, *scene.lights.get(&id)?))).filter(|_| me.gm) {
            let mut n = l;
            corner(ui, "light", at, true, 30.0, true, |ui| {
                ui.label(muted("조명"));
                ui.add(DragValue::new(&mut n.radius).range(0.5..=200.0).speed(0.1).max_decimals(1).suffix("칸")).on_hover_text("빛이 닿는 거리");
                ui.color_edit_button_srgb(&mut n.color);
                if icon_button(ui, Icon::Trash, "조명 삭제", false).clicked() { out.push(ClientMsg::RemoveLight(id)); self.light = None; }
            });
            if n != l { out.push(ClientMsg::PutLight(id, n)); }
            return;
        }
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
    pub fn keys(&mut self, i: &InputState, scene: &Scene, me: &Player, rules: Rules) -> Vec<ClientMsg> {
        for t in &TOOLS[..if me.gm { TOOLS.len() } else { FREE_TOOLS }] {
            let live = me.gm || match t.tool { Tool::Pen | Tool::Shape | Tool::Text => rules.draw, Tool::Ping => rules.ping, _ => true };
            if live && i.key_pressed(t.key.0) { self.hold(t.tool); }
        }
        if me.gm { for l in &LAYERS { if i.key_pressed(l.key.0) { self.use_layer(l.layer); } } }
        // WASD를 누르고 있는 동안 화면을 민다.
        let way = [(Key::A, -1.0, 0.0), (Key::D, 1.0, 0.0), (Key::W, 0.0, -1.0), (Key::S, 0.0, 1.0)].into_iter().filter(|(k, ..)| i.key_down(*k)).fold(Vec2::ZERO, |v, (_, x, y)| v + vec2(x, y));
        self.pan_lock &= way != Vec2::ZERO;
        self.moving = way != Vec2::ZERO && !self.pan_lock;
        if self.moving { self.glide = None; self.center += way.normalized() * 900.0 * i.stable_dt.min(0.05) / self.zoom; }
        if i.key_pressed(Key::F) { self.fit(); }
        let g = scene.grid.cell;
        let step = [(Key::ArrowLeft, -g, 0.0), (Key::ArrowRight, g, 0.0), (Key::ArrowUp, 0.0, -g), (Key::ArrowDown, 0.0, g)]
            .into_iter().filter(|(k, ..)| i.key_pressed(*k)).fold(Vec2::ZERO, |v, (_, x, y)| v + vec2(x, y));
        // 고른 토큰이 없으면 내 토큰이 하나뿐일 때 그것을 움직인다.
        let mut mine = scene.tokens.values().filter(|t| !me.gm && scene.can_move(t, me));
        let only = match (mine.next(), mine.next()) { (Some(t), None) => Some(t.id), _ => None };
        let Some(t) = self.selected.or(only).and_then(|id| scene.tokens.get(&id)).filter(|t| step != Vec2::ZERO && self.drag.is_none() && scene.can_move(t, me)) else { return vec![] };
        self.pick_token(t.id);
        let to = clamp(Pos2::from(t.pos) + step);
        if !me.gm && scene.move_blocked(t.pos, to) { return vec![]; }
        vec![ClientMsg::MoveToken { id: t.id, pos: to, done: true }]
    }

    fn to_screen(&self, rect: Rect, p: Pos2) -> Pos2 { rect.center() + (p - self.center) * self.zoom }
    fn to_map(&self, rect: Rect, p: Pos2) -> Pos2 { self.center + (p - rect.center()) / self.zoom }

    fn navigate(&mut self, ui: &Ui, resp: &Response, rect: Rect) {
        if let Some(to) = self.glide {
            let goal = to - (self.free().center() - rect.center()) / self.zoom;
            let k = 1.0 - (-ui.input(|i| i.stable_dt).min(0.1) * 7.0).exp();
            self.center += (goal - self.center) * k;
            if self.center.distance(goal) * self.zoom < 1.0 { (self.center, self.glide) = (goal, None); }
            ui.ctx().request_repaint();
        }
        let hand = !matches!(self.tool, Tool::Measure | Tool::Pen | Tool::Shape | Tool::Erase);
        let pan = resp.dragged_by(PointerButton::Middle) || resp.dragged_by(PointerButton::Secondary)
            || (hand && resp.dragged_by(PointerButton::Primary) && self.drag.is_none() && (self.tool == Tool::Pan || !resp.drag_started()));
        if pan { (self.center, self.glide) = (self.center - resp.drag_delta() / self.zoom, None); }
        if let Some(p) = resp.hover_pos() {
            let f = ui.input(|i| i.zoom_delta() * (i.smooth_scroll_delta.y * 0.0035).exp());
            if f != 1.0 {
                // 마우스가 가리키는 지점을 고정한 채 확대한다.
                let before = self.to_map(rect, p);
                self.zoom = (self.zoom * f).clamp(0.02, 8.0);
                self.center += before - self.to_map(rect, p);
                self.glide = None;
            }
        }
    }

    /// 이 자리에서 고를 수 있는 것. 보이는 순서대로 위에 있는 것부터 찾는다.
    /// 다루고 있는 레이어의 것만, 플레이어는 조작 권한이 있는 것만 잡힌다.
    fn grab(&self, scene: &Scene, props: &BTreeMap<ItemId, Placed>, at: Pos2, me: &Player, locked: bool) -> Option<Held> {
        let l = self.active(me);
        if self.gm && self.hidden.contains(&l) { return None; }
        let ok = |t: &Thing| match t {
            Thing::Token(t) => t.editable_by(me),
            // 고정한 물건은 배경처럼 두고 오른쪽 클릭으로만 찾는다.
            Thing::Prop(x) => (locked || !x.prop.locked) && x.prop.movable_by(me),
        };
        let d = 8.0 / self.zoom;
        self.list(scene, props, l, me).into_iter().rev().filter(|x| ok(&x.1)).find_map(|(_, t)| self.touch_at(scene, t, at))
            .or_else(|| scene.lights.iter().find(|(_, x)| me.gm && l == Layer::Map && at.distance(x.pos.into()) < d * 1.5).map(|(i, _)| Held::Light(*i)))
            .or_else(|| {
                let mut v: Vec<_> = scene.drawings.iter().filter(|(_, x)| x.layer == l && (me.gm || x.owner == me.name) && x.touches(at.into(), d)).collect();
                v.sort_by_key(|(i, x)| (x.order, **i));
                v.last().map(|(i, _)| Held::Drawing(**i))
            })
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
        // 벽을 긋는 도구에서는 오른쪽 클릭이 긋기를 끝낸다.
        if let (false, Some(p)) = (self.walling(), resp.interact_pointer_pos().map(|p| self.to_map(rect, p))) {
            if resp.secondary_clicked() {
                let h = self.grab(scene, props, p, me, true);
                self.menu = (p, h);
                if h.is_some() { self.pick(h); }
            }
        }
        if let (Tool::Select, true, Some(p)) = (self.tool, resp.double_clicked(), resp.interact_pointer_pos().map(|p| self.to_map(rect, p))) {
            match self.grab(scene, props, p, me, true) {
                Some(Held::Token(id)) => self.ask = Some(Ask::Edit(id)),
                Some(Held::Prop(id)) => match (props::actions(&props[&id]).into_iter().next(), &props[&id].prop.kind) {
                    (Some((a, _)), _) => out.push(ClientMsg::ActProp(id, a)),
                    (None, PropKind::Text(_)) => self.rewrite(&props[&id].prop, me),
                    (None, _) if props[&id].prop.mine(me) => self.ask = Some(Ask::EditProp(id)),
                    _ => {}
                },
                _ => {}
            }
        }
        match self.tool {
            Tool::Select => {
                if let Some(at) = click { self.click(scene, props, at, me, out); }
                self.move_things(ui, resp, rect, scene, props, me, out);
            }
            Tool::Pan => {}
            Tool::Text => if let Some(at) = click {
                // 쓰던 글이 있으면 먼저 마치고, 이미 있는 글을 누르면 그 글을 고친다.
                if self.writing.is_some() { self.finish = true; return; }
                match self.grab(scene, props, at, me, true) {
                    Some(Held::Prop(id)) if matches!(props[&id].prop.kind, PropKind::Text(_)) && props[&id].prop.mine(me) => self.rewrite(&props[&id].prop, me),
                    _ => self.writing = Some(Writing { id: 0, at: clamp(at), text: self.style.clone(), focus: true }),
                }
            },
            Tool::Ping => if let Some(at) = click { out.push(ClientMsg::MapPing { pos: clamp(at), focus: false }); },
            Tool::Cut => if let Some(at) = click { self.cut(scene, at, out); },
            Tool::Light => if let Some(at) = click {
                if let Some((id, _)) = scene.lights.iter().find(|(_, l)| at.distance(l.pos.into()) < 13.0 / self.zoom) { self.light = Some(*id); return; }
                out.push(ClientMsg::PutLight(0, Light { pos: clamp(at), radius: 6.0, color: [255, 214, 150] }));
            },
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

    fn walling(&self) -> bool { matches!(self.tool, Tool::Wall | Tool::Door | Tool::Window) }

    /// 이미 있는 글을 고치기 시작한다.
    pub fn rewrite(&mut self, x: &Prop, me: &Player) {
        let PropKind::Text(t) = &x.kind else { return };
        if x.locked { self.ask = Some(Ask::Note("위치를 고정한 글입니다. 오른쪽 클릭해 고정을 풀어 주세요.".into())); return; }
        if x.mine(me) { self.writing = Some(Writing { id: x.id, at: x.pos, text: t.clone(), focus: true }); }
    }

    /// 판 위에서 바로 글을 쓰는 칸.
    fn write(&mut self, ui: &Ui, rect: Rect, props: &BTreeMap<ItemId, Placed>) {
        let done = std::mem::take(&mut self.finish) | (self.writing.is_some() && ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Enter)));
        let Some(mut w) = self.writing.take() else { return };
        let ctx = ui.ctx();
        let size = text::measure(ctx, &w.text);
        if done {
            let blank = w.text.text.trim().is_empty();
            w.text.text = w.text.text.trim_end().chars().take(1000).collect();
            self.ask = match (w.id, blank) {
                (0, true) => None,
                (0, false) => { let size = text::measure(ctx, &w.text); Some(Ask::NewText(w.text, [w.at[0] + size[0] / 2.0, w.at[1] + size[1] / 2.0], size)) }
                // 다 지우고 마쳐도 글을 없애지는 않는다. 지우려면 삭제를 쓴다.
                (_, true) => Some(Ask::Note("빈 글로는 바꿀 수 없습니다. 지우려면 글을 고르고 Delete를 누르세요.".into())),
                (id, false) => props.get(&id).map(|x| Ask::Put(Prop { size: text::measure(ctx, &w.text), kind: PropKind::Text(w.text), ..x.prop.clone() })),
            };
            return;
        }
        let px = (w.text.size * self.zoom).clamp(11.0, 140.0);
        let k = px / w.text.size;
        let room = vec2((size[0] * k + px * 2.0).max(150.0), (size[1] * k).max(px * 1.3));
        let at = self.to_screen(rect, w.at.into());
        let min = if w.id == 0 { at } else { at - room / 2.0 };
        Area::new(Id::new("writing")).order(Order::Middle).fixed_pos(min - vec2(8.0, 6.0)).constrain_to(self.free()).show(ctx, |ui| {
            Frame::none().fill(Color32::from_black_alpha(150)).stroke(Stroke::new(1.5_f32, AMBER)).inner_margin(Margin::symmetric(8.0, 6.0)).show(ui, |ui| {
                let ink = Color32::from_rgb(w.text.color[0], w.text.color[1], w.text.color[2]);
                let (font, side) = (text::font(&w.text, px), text::side(&w.text));
                let r = ui.add(TextEdit::multiline(&mut w.text.text).id_salt("write").font(font).text_color(ink).horizontal_align(side).desired_width(room.x).desired_rows(1).char_limit(1000).frame(false));
                named(ui, "글 쓰는 칸", r.rect);
                if std::mem::take(&mut w.focus) { r.request_focus(); }
                ui.label(RichText::new("바깥을 누르거나 Ctrl+Enter로 마칩니다. Esc는 취소").size(11.0).color(MUTED));
            });
        });
        self.writing = Some(w);
    }

    /// 고른 토큰의 상태 바를 눌러 값을 바로 고친다.
    fn bar_editor(&mut self, ui: &mut Ui, scene: &Scene, me: &Player, out: &mut Vec<ClientMsg>) {
        for (id, i, r) in self.bar_rects.clone() {
            let resp = ui.interact(r.expand(1.0), Id::new(("bar", id, i)), Sense::click()).on_hover_cursor(CursorIcon::PointingHand).on_hover_text("눌러서 값을 고칩니다");
            named(ui, &format!("상태 바 {}", i + 1), r);
            if resp.clicked() { self.bar_edit = Some((id, i, scene.tokens[&id].bars[i].now.to_string(), r.left_top())); }
        }
        let Some((id, i, mut s, at)) = self.bar_edit.take() else { return };
        let Some(b) = scene.tokens.get(&id).filter(|_| self.selected == Some(id)).map(|t| &t.bars[i]).filter(|b| b.on) else { return };
        let mut keep = true;
        let area = Area::new(Id::new("bar_edit")).order(Order::Foreground).fixed_pos(at - vec2(0.0, 40.0)).constrain_to(self.free()).show(ui.ctx(), |ui| Frame::menu(ui.style()).show(ui, |ui| ui.horizontal(|ui| {
            let r = ui.add(TextEdit::singleline(&mut s).id_salt("bar_value").desired_width(70.0).char_limit(16));
            if ui.memory(|m| m.focused().is_none()) && !r.lost_focus() { r.request_focus(); }
            if let Some(m) = b.max { ui.label(muted(format!("/ {m}"))); }
            ui.label(muted("+5, -3처럼 더하고 뺄 수 있습니다"));
            if r.lost_focus() {
                keep = false;
                if ui.input(|i| i.key_pressed(Key::Enter)) {
                    match bar_value(&s, b) { Some((now, max)) => out.push(ClientMsg::SetBar { token: id, bar: i as u8, now, max }), None => self.ask = Some(Ask::Note("숫자로 적어 주세요. 예: 12, +5, -3".into())) }
                }
            }
        })));
        let _ = (area, me);
        if keep { self.bar_edit = Some((id, i, s, at)); }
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
        self.bar_edit = None;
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
                let handle = self.prop.and_then(|i| props.get(&i)).filter(|x| x.prop.mine(me) && !x.prop.locked && !matches!(x.prop.kind, PropKind::Pin { .. })).and_then(|x| {
                    let c = self.to_screen(rect, props::corners(&x.prop)[2]);
                    if o.distance(c) < 11.0 { Some(Held::Size(x.prop.id)) } else if o.distance(self.knob(x, rect)) < 11.0 { Some(Held::Turn(x.prop.id)) } else { None }
                });
                if let Some(what) = handle.or_else(|| self.grab(scene, props, at, me, false)) {
                    let pos = match what { Held::Token(id) => scene.tokens[&id].pos, Held::Light(id) => scene.lights[&id].pos, Held::Prop(id) => props[&id].prop.pos, _ => [0.0, 0.0] };
                    self.pick(Some(what));
                    let stuck = match what {
                        Held::Token(id) if !scene.can_move(&scene.tokens[&id], me) => Some(if scene.tokens[&id].locked { "위치를 고정한 토큰입니다" } else { "GM이 이동을 제한했습니다" }),
                        Held::Drawing(id) if scene.drawings[&id].layer != self.active(me) => Some("다른 레이어의 그림입니다"),
                        _ => None,
                    };
                    if let Some(s) = stuck { self.ask = Some(Ask::Note(s.into())); return; }
                    let grab = if matches!(what, Held::Size(_) | Held::Turn(_)) { Vec2::ZERO } else { Pos2::from(pos) - at };
                    self.drag = Some(Drag { what, grab, pos, last_sent: pos, sent: Instant::now() });
                }
            }
        }
        // 드래그하는 사이 GM이 지웠거나 권한을 거뒀으면 놓는다.
        let alive = |d: &Drag| match d.what {
            Held::Token(id) => scene.tokens.get(&id).is_some_and(|t| scene.can_move(t, me)),
            Held::Light(id) => scene.lights.contains_key(&id),
            Held::Prop(id) | Held::Size(id) | Held::Turn(id) => props.get(&id).is_some_and(|x| !x.prop.locked && x.prop.movable_by(me)),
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
                    if let PropKind::Text(t) = &mut x.kind {
                        // 글은 상자를 늘이는 만큼 글자가 커진다.
                        t.size = (t.size * k.max(0.01)).clamp(4.0, 2000.0);
                        x.size = text::measure(ui.ctx(), t);
                    } else { x.size = if shift { [q.x, q.y] } else { x.size.map(|s| s * k) }.map(|s| s.clamp(12.0, 20_000.0)); }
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

    fn token(&mut self, v: &Look, t: &Token) {
        let Look { ui, painter, rect, scene, assets, tracker, me, .. } = *v;
        let c = self.to_screen(rect, self.shown.get(&t.id).copied().unwrap_or(t.pos.into()));
        let r = radius(t, scene) * self.zoom;
        if !rect.expand(r + 60.0).contains(c) { return; }
        let a = self.dim(t.layer) * t.opacity;
        let col = color(t.color).gamma_multiply(a);
        let shade = t.tint.map_or(Color32::WHITE, color).gamma_multiply(a);
        let object = t.layer == Layer::Map;
        let picked = self.selected == Some(t.id);
        if !object { painter.circle_filled(c + vec2(0.0, r * 0.08), r, Color32::from_black_alpha((100.0 * a) as u8)); }
        if tracker.current().and_then(|e| e.token) == Some(t.id) {
            let pulse = (ui.input(|i| i.time) as f32 * 4.0).sin() * 0.5 + 0.5;
            painter.circle_stroke(c, r + 5.0 + pulse * 3.0, Stroke::new(3.0_f32, Color32::from_rgb(255, 214, 120)));
            ui.ctx().request_repaint_after(Duration::from_millis(40));
        }
        match t.image.and_then(|h| assets.images.get(&h)) {
            Some(Img::Ready(tex)) if object => {
                // 가구는 원으로 자르지 않고 그림 모양 그대로 놓는다.
                let s = tex.size_vec2();
                let mut m = Mesh::with_texture(tex.id());
                m.add_rect_with_uv(Rect::from_center_size(c, s * (2.0 * r / s.max_elem())), FULL_UV, shade);
                m.rotate(emath::Rot2::from_angle(t.angle.to_radians()), c);
                painter.add(Shape::mesh(m));
            }
            Some(Img::Ready(tex)) => { painter.add(disc(tex, c, r * 0.94, t.angle, shade)); }
            _ => {
                painter.circle_filled(c, r * 0.94, t.tint.map_or(col, |k| color(std::array::from_fn(|i| (t.color[i] as u16 * k[i] as u16 / 255) as u8)).gamma_multiply(a)));
                let initial: String = t.name.chars().take(if t.name.is_ascii() { 2 } else { 1 }).collect();
                let lum = 0.299 * t.color[0] as f32 + 0.587 * t.color[1] as f32 + 0.114 * t.color[2] as f32;
                let ink = if lum > 140.0 { INK } else { Color32::WHITE }.gamma_multiply(a);
                // 글자 크기를 단계로 묶어 확대하는 동안 글꼴 텍스처가 계속 늘지 않게 한다.
                let size = ((r * 0.9 / 4.0).round() * 4.0).clamp(8.0, 96.0);
                let g = painter.layout_no_wrap(initial, bold(size), ink);
                let turn = t.angle.to_radians();
                let at = c - emath::Rot2::from_angle(turn) * (g.size() / 2.0);
                painter.add(epaint::TextShape::new(at, g, ink).with_angle(turn));
            }
        }
        if !object { painter.circle_stroke(c, r * 0.94, Stroke::new((r * 0.09).clamp(1.5, 6.0), col)); }
        if picked { painter.circle_stroke(c, r + 3.0, Stroke::new(2.0_f32, Color32::WHITE)); }
        if picked && t.locked { icon(painter, Rect::from_center_size(c + vec2(r * 0.75, r * 0.75), Vec2::splat(15.0)), Icon::Lock, AMBER); }
        self.token_bars(v, t, c, r, picked);
        let near = picked || v.hovered == Some(Held::Token(t.id));
        let own = me.gm || t.owned_by(me);
        if !t.name.is_empty() && ((near && (own || t.show_name)) || (t.show_name && r > 14.0 && !object)) {
            let other = near && self.gm && t.layer != self.layer;
            let name = if other { format!("{} · {} 레이어", t.name, layer_name(t.layer)) } else { t.name.clone() };
            let y = tag(painter, c + vec2(0.0, r + 6.0), &name, if other || !t.show_name { MUTED } else { TEXT });
            let marks: Vec<String> = tracker.entries.iter().filter(|e| e.token == Some(t.id)).flat_map(|e| &e.conditions).map(|c| match c.turns { Some(n) => format!("{} {n}", c.name), None => c.name.clone() }).collect();
            if !marks.is_empty() { tag(painter, pos2(c.x, y + 4.0), &marks.join(" · "), RED_TEXT); }
        }
    }

    /// 켜 둔 상태 바를 토큰 그림 바로 위에 쌓는다. 토큰을 돌려도 늘 가로로 선다.
    fn token_bars(&mut self, v: &Look, t: &Token, c: Pos2, r: f32, picked: bool) {
        let own = v.me.gm || t.owned_by(v.me);
        let list: Vec<(usize, &Bar)> = t.bars.iter().enumerate().filter(|(_, b)| b.on && b.view.allows(v.me, own)).collect();
        if list.is_empty() || r < 5.0 { return; }
        let h = (r * 0.3).clamp(4.0, 18.0);
        let gap = (h * 0.16).max(1.0);
        let base = c.y - r - 4.0 - if picked { 3.0 } else { 0.0 };
        for (k, (i, b)) in list.iter().rev().enumerate() {
            let y = base - (k as f32 + 1.0) * h - k as f32 * gap;
            let q = Rect::from_min_size(pos2(c.x - r, y), vec2(r * 2.0, h));
            bar(v.painter, q, b, 1.0);
            if picked && b.edit.allows(v.me, own) { self.bar_rects.push((t.id, *i, q)); }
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
        self.pings.retain(|x| x.since.elapsed().as_secs_f32() < LIFE);
        for Ping { by, at, since, focus } in &self.pings {
            let t = since.elapsed().as_secs_f32();
            // 화면 밖의 핑은 가장자리에 붙여 방향을 알린다.
            let c = rect.shrink(26.0).clamp(self.to_screen(rect, *at));
            // 시선 집중은 안쪽으로 조여드는 붉은 조준틀로 구분한다.
            if *focus {
                let q = (t * 1.6).min(1.0);
                let half = 54.0 - 26.0 * q * (2.0 - q) + (t * 9.0).sin() * 1.5;
                let ink = Color32::from_rgb(255, 110, 84).gamma_multiply((LIFE - t).min(1.0));
                for (x, y) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                    let k = c + vec2(x, y) * half;
                    p.add(Shape::line(vec![k - vec2(0.0, y * half * 0.5), k, k - vec2(x * half * 0.5, 0.0)], Stroke::new(4.0_f32, ink)));
                }
                p.circle_filled(c, 5.0, ink);
                tag(p, c + vec2(0.0, half + 8.0), &format!("{by} · 여기를 보세요"), Color32::from_rgb(255, 190, 170));
                p.ctx().request_repaint();
                continue;
            }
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
fn disc(tex: &TextureHandle, c: Pos2, r: f32, angle: f32, ink: Color32) -> Shape {
    const N: u32 = 48;
    let s = tex.size_vec2();
    let uv = vec2(s.min_elem() / s.x, s.min_elem() / s.y) * 0.5;
    let rot = emath::Rot2::from_angle(angle.to_radians());
    let mut m = Mesh::with_texture(tex.id());
    let mut push = |d: Vec2| m.vertices.push(epaint::Vertex { pos: c + rot * d * r, uv: pos2(0.5, 0.5) + d * uv, color: ink });
    push(Vec2::ZERO);
    for i in 0..N { push(Vec2::angled(i as f32 / N as f32 * std::f32::consts::TAU)); }
    for i in 0..N { m.add_triangle(0, 1 + i, 1 + (i + 1) % N); }
    Shape::mesh(m)
}

/// 상태 바 하나. 가운데에 `현재/최대`를 적는다.
pub fn bar(p: &Painter, r: Rect, b: &Bar, alpha: f32) {
    let c = color(b.color).gamma_multiply(alpha);
    p.rect_filled(r, 1.5, Color32::from_black_alpha((190.0 * alpha) as u8));
    let in_ = r.shrink(1.0_f32.min(r.height() * 0.12));
    p.rect_filled(Rect::from_min_size(in_.min, vec2(in_.width() * b.part(), in_.height())), 1.0, c);
    if r.height() < 9.0 { return; }
    let s = b.text();
    let size = (r.height() * 0.78).round().clamp(8.0, 14.0);
    let mut g = p.layout_no_wrap(s.clone(), bold(size), Color32::WHITE);
    if g.size().x > r.width() - 4.0 {
        // 숫자가 바보다 길면 줄이고, 그래도 길면 적지 않는다.
        g = p.layout_no_wrap(s, bold(8.0), Color32::WHITE);
        if g.size().x > r.width() - 2.0 { return; }
    }
    let at = r.center() - g.size() / 2.0;
    for d in [vec2(1.0, 1.0), vec2(-0.5, 0.5)] { p.galley_with_override_text_color(at + d, g.clone(), Color32::from_black_alpha(170)); }
    p.galley(at, g, Color32::WHITE);
}

/// `12`는 그 값으로, `+5`와 `-3`은 지금 값에 더하고 뺀다. `12/20`은 최댓값까지 바꾼다.
fn bar_value(s: &str, b: &Bar) -> Option<(i64, Option<i64>)> {
    let s: String = s.chars().filter(|c| !c.is_whitespace()).collect();
    let (now, max) = match s.split_once('/') { Some((a, m)) => (a.to_string(), Some(m.parse::<i64>().ok()?)), None => (s, b.max) };
    let n: i64 = now.parse().ok()?;
    Some((if now.starts_with(['+', '-']) { b.now.saturating_add(n) } else { n }, max))
}

fn text_options(ui: &mut Ui, t: &mut Text) {
    ComboBox::from_id_salt("face").width(72.0).selected_text(match t.face { Face::Gothic => "고딕", Face::Serif => "명조", Face::Mono => "고정폭" }).show_ui(ui, |ui| for (f, n) in [(Face::Gothic, "고딕"), (Face::Serif, "명조"), (Face::Mono, "고정폭")] { ui.selectable_value(&mut t.face, f, n); });
    ui.add(DragValue::new(&mut t.size).range(4.0..=2000.0).speed(0.5).max_decimals(0)).on_hover_text("글자 크기 (맵 픽셀)");
    ui.color_edit_button_srgb(&mut t.color);
    let flag = |ui: &mut Ui, s: RichText, name: &str, on: &mut bool| {
        let r = ui.add(Button::new(s.color(if *on { INK } else { TEXT })).fill(if *on { AMBER } else { RAISED }).min_size(Vec2::splat(26.0)));
        named(ui, name, r.rect);
        if r.on_hover_text(name).clicked() { *on = !*on; }
    };
    flag(ui, RichText::new("가").font(bold(14.0)), "굵게", &mut t.bold);
    flag(ui, RichText::new("가").italics(), "기울임", &mut t.italic);
    flag(ui, RichText::new("가").underline(), "밑줄", &mut t.underline);
    for (a, i, n) in [(Side::Left, Icon::AlignLeft, "왼쪽 맞춤"), (Side::Center, Icon::AlignCenter, "가운데 맞춤"), (Side::Right, Icon::AlignRight, "오른쪽 맞춤")] { if icon_button(ui, i, n, t.align == a).clicked() { t.align = a; } }
    ui.spacing_mut().slider_width = 70.0;
    let o = t.opacity;
    ui.add(Slider::new(&mut t.opacity, 0.05..=1.0).show_value(false)).on_hover_text(format!("진하기 {:.0}%", o * 100.0));
}

/// 한 프레임 동안 판을 그릴 때 함께 넘기는 것들.
struct Look<'a> { ui: &'a Ui, painter: &'a Painter, rect: Rect, scene: &'a Scene, props: &'a BTreeMap<ItemId, Placed>, assets: &'a Assets, tracker: &'a Tracker, me: &'a Player, hovered: Option<Held> }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bar_values_add_subtract_and_set() {
        let b = Bar { now: 12, max: Some(20), ..Default::default() };
        assert_eq!(bar_value("7", &b), Some((7, Some(20))));
        assert_eq!(bar_value(" + 5", &b), Some((17, Some(20))));
        assert_eq!(bar_value("-15", &b), Some((-3, Some(20))));
        assert_eq!(bar_value("9/30", &b), Some((9, Some(30))));
        assert_eq!(bar_value("많이", &b), None);
    }
}
