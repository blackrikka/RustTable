//! 판의 오른쪽 클릭 메뉴와 그 안의 일들: 복사와 붙여넣기, 레이어와 순서, 파티, 변환.
use crate::{board::{layer_name, Held, LAYERS}, props, table::Table, theme::*};
use eframe::egui::*;
use rt_core::{draw::Drawing, prop::{Prop, PropAct, PropKind}, table::{ItemId, Layer, Player, Pt, Token, MAX_COORD}};
use rt_net::proto::ClientMsg;

/// 복사해 둔 것. 페이지를 옮겨도 남는다.
#[derive(Clone)]
pub enum Clip { Token(Box<Token>), Prop(Box<Prop>), Drawing(Drawing) }

/// 위치, 크기, 각도를 숫자로 넣는 창. 단위는 칸.
pub struct Transform { what: Held, name: String, was: [f32; 5], now: [f32; 5] }

const PIN_COLORS: [[u8; 3]; 5] = [[226, 74, 58], [240, 168, 40], [70, 160, 96], [64, 128, 214], [150, 96, 196]];

/// 누르면 메뉴를 닫는 한 줄.
fn hit(ui: &mut Ui, live: bool, i: Item) -> bool { let c = ui.add_enabled(live, i).clicked(); if c { ui.close_menu(); } c }

impl Table {
    pub fn active_layer(&self) -> Layer { if self.is_gm() { self.board.layer } else { Layer::Token } }
    /// 이 레이어에서 맨 앞이나 맨 뒤에 올 순서.
    pub fn edge(&self, l: Layer, front: bool) -> i32 {
        let v = self.scene.tokens.values().filter(|t| t.layer == l).map(|t| t.order).chain(self.props.values().filter(|x| x.prop.layer == l).map(|x| x.prop.order));
        if front { v.max().map_or(0, |o| o + 1) } else { v.min().map_or(0, |o| o - 1) }
    }

    fn alive(&self, h: Held) -> bool {
        match h { Held::Token(i) => self.scene.tokens.contains_key(&i), Held::Prop(i) | Held::Size(i) | Held::Turn(i) => self.props.contains_key(&i), Held::Drawing(i) => self.scene.drawings.contains_key(&i), Held::Light(i) => self.scene.lights.contains_key(&i) }
    }

    /// 토큰, 물건, 그림, 빈 바닥이 모두 이 메뉴를 쓴다.
    pub fn board_menu(&mut self, ui: &mut Ui, me: &Player) {
        menu_style(ui, 196.0);
        let (at, held) = self.board.menu;
        let held = held.filter(|h| self.alive(*h));
        let pos: Pt = [at.x.clamp(-MAX_COORD, MAX_COORD), at.y.clamp(-MAX_COORD, MAX_COORD)];
        // 덱을 섞고 주사위를 굴리는 일이 먼저 온다.
        if let Some(x) = held.and_then(|h| match h { Held::Prop(i) => self.props.get(&i).cloned(), _ => None }) {
            let id = x.prop.id;
            let mut any = false;
            for (a, n) in props::actions(&x) { any = true; if hit(ui, true, item(props::icon_of(&x.prop), n)) { self.send(ClientMsg::ActProp(id, a)); } }
            if let PropKind::Image { deck: Some(d), .. } = x.prop.kind { if self.props.contains_key(&d) { any = true; if hit(ui, true, item(Icon::Cards, "덱에 넣기")) { self.send(ClientMsg::ActProp(d, PropAct::Put(id))); } } }
            if any { rule(ui); }
        }
        if hit(ui, me.gm || self.rules.ping, item(Icon::Ping, "모두에게 핑")) { self.send(ClientMsg::MapPing { pos, focus: false }); }
        if me.gm {
            if hit(ui, true, item(Icon::Focus, "시선 집중 핑")) { self.send(ClientMsg::MapPing { pos, focus: true }); }
            match held.and_then(|h| match h { Held::Token(i) => self.scene.tokens.get(&i).cloned(), _ => None }) {
                Some(t) => if hit(ui, true, item(Icon::Ban, "이동 제한").on(t.still)) { self.toast(if t.still { format!("플레이어가 {}을(를) 다시 옮길 수 있습니다", t.name) } else { format!("플레이어는 {}을(를) 옮길 수 없습니다", t.name) }); self.send(ClientMsg::PutToken(Token { still: !t.still, ..t })); },
                None => if hit(ui, true, item(Icon::Ban, "이동 제한").on(self.scene.still)) {
                    self.scene.still = !self.scene.still;
                    self.put_setup();
                    self.toast(if self.scene.still { "이 페이지에서 플레이어의 이동을 모두 막았습니다" } else { "플레이어가 다시 토큰을 옮길 수 있습니다" }.into());
                },
            }
            if let Some(Held::Token(id)) = held { self.party_menu(ui, id); }
            if hit(ui, !self.gm.party.is_empty(), item(Icon::Gather, "파티 배치")) { self.send(ClientMsg::PlaceParty(pos)); }
        }
        if hit(ui, me.gm || self.rules.draw, item(Icon::Pin, "핀 놓기")) { self.put_pin(pos); }
        rule(ui);
        if let Some(h) = held.filter(|h| !matches!(h, Held::Light(_))) { if hit(ui, self.can_copy(h, me), item(Icon::Copy, "복사").key("Ctrl+C")) { self.copy(ui.ctx(), h, me); } }
        if hit(ui, self.clip.is_some(), item(Icon::Paste, "붙여넣기").key("Ctrl+V")) { self.paste(pos, me); }
        if hit(ui, !self.history.0.is_empty(), item(Icon::Undo, "실행 취소").key("Ctrl+Z")) { self.send(ClientMsg::Undo); }
        if hit(ui, !self.history.1.is_empty(), item(Icon::Redo, "다시 실행").key("Ctrl+Y")) { self.send(ClientMsg::Redo); }
        let Some(h) = held else { return };
        rule(ui);
        match h {
            Held::Token(id) => {
                let t = self.scene.tokens[&id].clone();
                if hit(ui, true, item(Icon::Gear, "토큰 설정")) { self.open_token(id); }
                if hit(ui, t.sheet.is_some_and(|s| self.sheets.iter().any(|x| x.id == s)), item(Icon::Sheet, "캐릭터 시트")) { self.docs.open_sheet(t.sheet.unwrap()); }
                if me.gm && hit(ui, !self.tracker.entries.iter().any(|e| e.token == Some(id)), item(Icon::Turn, "턴 추가")) { self.fight(id); }
            }
            Held::Prop(id) => {
                let x = self.props[&id].prop.clone();
                if matches!(x.kind, PropKind::Text(_)) && x.mine(me) && hit(ui, !x.locked, item(Icon::Pencil, "글 고치기")) { self.board.rewrite(&x, me); }
                if x.mine(me) && hit(ui, true, item(Icon::Gear, "오브젝트 설정")) { self.open_prop(id); }
            }
            _ => {}
        }
        if me.gm {
            if !matches!(h, Held::Light(_)) {
                let now = match h { Held::Token(i) => self.scene.tokens[&i].layer, Held::Prop(i) => self.props[&i].prop.layer, Held::Drawing(i) => self.scene.drawings[&i].layer, _ => Layer::Map };
                sub_menu(ui, Icon::Layers, "레이어 변경", |ui| for l in &LAYERS { if hit(ui, l.layer != now, item(l.icon, &format!("{} 레이어", l.name)).on(l.layer == now)) { self.to_layer(h, l.layer); } });
                if hit(ui, true, item(Icon::Front, "앞으로 가져오기")) { self.restack(h, true); }
                if hit(ui, true, item(Icon::Back, "뒤로 보내기")) { self.restack(h, false); }
            }
            let locked = match h { Held::Token(i) => Some(self.scene.tokens[&i].locked), Held::Prop(i) => Some(self.props[&i].prop.locked), _ => None };
            if let Some(on) = locked {
                if hit(ui, true, item(Icon::Lock, "위치 고정").on(on)) { match h { Held::Token(i) => self.send(ClientMsg::PutToken(Token { locked: !on, ..self.scene.tokens[&i].clone() })), Held::Prop(i) => { let x = self.props[&i].prop.clone(); self.put_prop(Prop { locked: !on, ..x }); } _ => {} } }
                ui.add_enabled_ui(!on, |ui| sub_menu(ui, Icon::Frame, "고급 변환", |ui| {
                    if hit(ui, true, item(Icon::TurnLeft, "왼쪽으로 90° 돌리기")) { self.turn(h, Some(-90.0)); }
                    if hit(ui, true, item(Icon::TurnRight, "오른쪽으로 90° 돌리기")) { self.turn(h, Some(90.0)); }
                    if hit(ui, true, item(Icon::Undo, "각도 처음으로")) { self.turn(h, None); }
                    rule(ui);
                    if hit(ui, true, item(Icon::Ruler, "위치·크기·각도 입력")) { self.open_transform(h); }
                }));
            }
        }
        let own = match h { Held::Token(_) | Held::Light(_) => me.gm, Held::Prop(i) => self.props[&i].prop.mine(me), Held::Drawing(_) => true, _ => false };
        if own { rule(ui); if hit(ui, true, item(Icon::Trash, "삭제").key("Del").red()) { self.remove(h); } }
    }

    fn party_menu(&mut self, ui: &mut Ui, id: ItemId) {
        let party = self.gm.party.clone();
        let on = party.contains(&id);
        sub_menu(ui, Icon::Party, "파티 정의", |ui| {
            if hit(ui, true, item(if on { Icon::Close } else { Icon::Plus }, if on { "파티에서 빼기" } else { "파티에 넣기" })) {
                let mut v = party.clone();
                if on { v.retain(|x| *x != id) } else { v.push(id) }
                self.toast(format!("파티 {}명", v.len()));
                self.send(ClientMsg::Party(v));
            }
            if party.is_empty() { ui.label(muted("아직 파티가 없습니다")); return; }
            rule(ui);
            ui.label(muted(format!("파티 {}명 · 누르면 뺍니다", party.len())));
            for i in &party {
                // 다른 페이지에 있는 토큰은 이름을 모른다.
                let name = self.scene.tokens.get(i).map_or("다른 페이지의 토큰".to_string(), |t| t.name.clone());
                if hit(ui, true, item(Icon::Token, &name)) { self.send(ClientMsg::Party(party.iter().copied().filter(|x| x != i).collect())); }
            }
            rule(ui);
            if hit(ui, true, item(Icon::Trash, "파티 비우기").red()) { self.send(ClientMsg::Party(vec![])); }
        });
    }

    fn put_pin(&mut self, pos: Pt) {
        let u = self.scene.unit;
        let size = [u * 0.6, u * 0.85];
        let color = PIN_COLORS[self.props.values().filter(|x| matches!(x.prop.kind, PropKind::Pin { .. })).count() % PIN_COLORS.len()];
        let pin = Prop { id: 0, page: Some(self.page), name: String::new(), pos: [pos[0], pos[1] - size[1] / 2.0], size, angle: 0.0, order: 0, locked: false, layer: Layer::Token, owner: String::new(), open: false, kind: PropKind::Pin { color, text: String::new() } };
        self.new_prop(pin, true);
    }

    fn can_copy(&self, h: Held, me: &Player) -> bool {
        me.gm || match h { Held::Prop(i) => self.props.get(&i).is_some_and(|x| x.prop.mine(me)), Held::Drawing(_) => true, _ => false }
    }
    pub fn copy(&mut self, ctx: &Context, h: Held, me: &Player) {
        if !self.can_copy(h, me) { return; }
        let (clip, name) = match h {
            Held::Token(i) => { let Some(t) = self.scene.tokens.get(&i) else { return }; (Clip::Token(Box::new(t.clone())), t.name.clone()) }
            Held::Prop(i) => { let Some(x) = self.props.get(&i) else { return }; (Clip::Prop(Box::new(x.prop.clone())), props::title_of(&x.prop)) }
            Held::Drawing(i) => { let Some(d) = self.scene.drawings.get(&i) else { return }; (Clip::Drawing(d.clone()), "그림".into()) }
            _ => return,
        };
        self.toast(format!("복사했습니다: {name}"));
        // 클립보드가 비어 있으면 Ctrl+V가 앱에 전달되지 않으므로 이름을 넣어 둔다.
        ctx.output_mut(|o| o.copied_text = name);
        self.clip = Some(clip);
    }
    /// 복사한 것의 설정을 그대로 가진 새것을 이 자리의 지금 레이어에 놓는다.
    pub fn paste(&mut self, pos: Pt, me: &Player) {
        let layer = self.active_layer();
        match self.clip.clone() {
            Some(Clip::Token(t)) => if me.gm { self.send(ClientMsg::PutToken(Token { id: 0, pos, layer, locked: false, order: self.edge(layer, true), ..*t })) },
            Some(Clip::Prop(mut p)) => {
                if let PropKind::Timer { total, left, running } = &mut p.kind { (*left, *running) = (*total, false); }
                let page = p.page.map(|_| self.page);
                self.new_prop(Prop { id: 0, pos, page, locked: false, ..*p }, false);
            }
            Some(Clip::Drawing(d)) => {
                let r = Rect::from_points(&d.shape.outline().iter().map(|p| Pos2::from(*p)).collect::<Vec<_>>()).center();
                self.send(ClientMsg::Draw(0, Drawing { shape: d.shape.shifted([pos[0] - r.x, pos[1] - r.y]), layer, ..d }));
            }
            None => {}
        }
    }

    pub fn remove(&mut self, h: Held) {
        self.send(match h { Held::Token(i) => ClientMsg::RemoveToken(i), Held::Light(i) => ClientMsg::RemoveLight(i), Held::Prop(i) | Held::Size(i) | Held::Turn(i) => ClientMsg::RemoveProp(i), Held::Drawing(i) => ClientMsg::Erase(i) });
        self.board.unpick();
    }

    fn to_layer(&mut self, h: Held, layer: Layer) {
        match h {
            Held::Token(i) => self.send(ClientMsg::PutToken(Token { layer, ..self.scene.tokens[&i].clone() })),
            Held::Prop(i) => { let x = self.props[&i].prop.clone(); self.put_prop(Prop { layer, ..x }); }
            Held::Drawing(i) => self.send(ClientMsg::Draw(i, Drawing { layer, ..self.scene.drawings[&i].clone() })),
            _ => return,
        }
        self.board.unpick();
        self.toast(format!("{} 레이어로 옮겼습니다", layer_name(layer)));
    }

    fn restack(&mut self, h: Held, front: bool) {
        match h {
            Held::Token(i) => { let t = self.scene.tokens[&i].clone(); self.send(ClientMsg::PutToken(Token { order: self.edge(t.layer, front), ..t })); }
            Held::Prop(i) => { let x = self.props[&i].prop.clone(); self.put_prop(Prop { order: self.edge(x.layer, front), ..x }); }
            Held::Drawing(i) => {
                let d = self.scene.drawings[&i].clone();
                let v = self.scene.drawings.values().filter(|x| x.layer == d.layer).map(|x| x.order);
                let order = if front { v.max().unwrap_or(0) + 1 } else { v.min().unwrap_or(0) - 1 };
                self.send(ClientMsg::Draw(i, Drawing { order, ..d }));
            }
            _ => {}
        }
    }

    /// `None`이면 각도를 처음으로 되돌린다.
    fn turn(&mut self, h: Held, by: Option<f32>) {
        let to = |a: f32| by.map_or(0.0, |b| (a + b).rem_euclid(360.0));
        match h {
            Held::Token(i) => { let t = self.scene.tokens[&i].clone(); self.send(ClientMsg::PutToken(Token { angle: to(t.angle), ..t })); }
            Held::Prop(i) => { let x = self.props[&i].prop.clone(); self.put_prop(Prop { angle: to(x.angle), ..x }); }
            _ => {}
        }
    }

    fn open_transform(&mut self, h: Held) {
        let u = self.scene.grid.cell;
        let (name, was) = match h {
            Held::Token(i) => { let t = &self.scene.tokens[&i]; (t.name.clone(), [t.pos[0] / u, t.pos[1] / u, t.cells, t.cells, t.angle]) }
            Held::Prop(i) => { let x = &self.props[&i].prop; (props::title_of(x), [x.pos[0] / u, x.pos[1] / u, x.size[0] / u, x.size[1] / u, x.angle]) }
            _ => return,
        };
        self.transform = Some(Transform { what: h, name, was, now: was });
    }

    pub fn transform_window(&mut self, ctx: &Context) {
        let Some(mut w) = self.transform.take().filter(|w| self.alive(w.what)) else { return };
        let (mut open, mut apply) = (true, false);
        let token = matches!(w.what, Held::Token(_));
        // 글은 글자 크기로 맞추므로 폭과 높이를 따로 바꾸지 않는다.
        let text = matches!(w.what, Held::Prop(i) if matches!(self.props[&i].prop.kind, PropKind::Text(_)));
        Window::new("고급 변환").id(Id::new("transform")).open(&mut open).collapsible(false).resizable(false).default_pos(self.board.free().center()).show(ctx, |ui| {
            ui.label(heading(&w.name));
            Grid::new("transform").num_columns(3).spacing(vec2(8.0, 6.0)).show(ui, |ui| {
                let num = |ui: &mut Ui, v: &mut f32, r: std::ops::RangeInclusive<f32>, p: &str| { ui.add(DragValue::new(v).range(r).speed(0.05).max_decimals(2).prefix(p).suffix("칸")); };
                ui.label(muted("위치"));
                num(ui, &mut w.now[0], -1000.0..=1000.0, "가로 ");
                num(ui, &mut w.now[1], -1000.0..=1000.0, "세로 ");
                ui.end_row();
                if !text {
                    ui.label(muted("크기"));
                    if token { num(ui, &mut w.now[2], 0.25..=20.0, ""); } else { num(ui, &mut w.now[2], 0.1..=200.0, "폭 "); num(ui, &mut w.now[3], 0.1..=200.0, "높이 "); }
                    ui.end_row();
                }
                ui.label(muted("각도"));
                ui.add(DragValue::new(&mut w.now[4]).range(-360.0..=360.0).speed(1.0).max_decimals(1).suffix("°"));
                ui.end_row();
            });
            ui.add_space(4.0);
            apply = ui.add(primary("적용")).clicked();
        });
        if apply {
            let u = self.scene.grid.cell;
            let (n, o) = (w.now, w.was);
            let pos = [(n[0] * u).clamp(-MAX_COORD, MAX_COORD), (n[1] * u).clamp(-MAX_COORD, MAX_COORD)];
            let moved = n[..2] != o[..2];
            match w.what {
                Held::Token(i) => {
                    if n[2..] != o[2..] { self.send(ClientMsg::PutToken(Token { cells: n[2], angle: n[4], ..self.scene.tokens[&i].clone() })); }
                    if moved { self.send(ClientMsg::MoveToken { id: i, pos, done: true }); }
                }
                Held::Prop(i) => {
                    if n[2..] != o[2..] { let x = self.props[&i].prop.clone(); let size = if text { x.size } else { [n[2] * u, n[3] * u].map(|s| s.clamp(4.0, 20_000.0)) }; self.put_prop(Prop { size, angle: n[4], ..x }); }
                    if moved { if let Some(x) = self.props.get_mut(&i) { x.prop.pos = pos; } self.send(ClientMsg::MoveProp { id: i, pos, done: true }); }
                }
                _ => {}
            }
            w.was = w.now;
        }
        if open { self.transform = Some(w); }
    }
}
