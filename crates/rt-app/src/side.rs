//! 헤더의 메뉴 버튼과 서랍: 전투, 맵, 시트, 핸드아웃, 소리, 관리, 페이지.
use crate::{assets::Purpose, board::LAYERS, library::Slot, props, table::Table, theme::*};
use eframe::egui::*;
use rt_core::{campaign::Script, coc, prop::{PropKind, Shelf}, sheet::{Sheet, System}, table::{AssetHash, Control, GridKind, ItemId, Layer, Player, Token, TokenId, Weather}, tracker::{Condition, Entry, Tracker}};
use rt_net::proto::*;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, PartialEq, Default)]
enum Tab { #[default] Board, Battle, Sheets, Docs, Sound, Manage, Pages }

/// 헤더에 놓이는 순서와 단축키. 뒤의 둘은 GM만 쓴다.
const TABS: [(Tab, Icon, &str, Key, &str, &str); 7] = [
    (Tab::Battle, Icon::Battle, "전투", Key::F1, "F1", "전투 순서와 라운드"),
    (Tab::Board, Icon::Map, "맵", Key::F2, "F2", "토큰 만들기, 맵, 빛과 날씨, 그리드"),
    (Tab::Sheets, Icon::Sheet, "시트", Key::F3, "F3", "캐릭터 시트"),
    (Tab::Docs, Icon::Doc, "핸드아웃", Key::F4, "F4", "나눠 주는 자료와 메모"),
    (Tab::Sound, Icon::Speaker, "소리", Key::F5, "F5", "음악, 효과음, 내 음량"),
    (Tab::Manage, Icon::Gear, "관리", Key::F6, "F6", "저장 시점과 스크립트"),
    (Tab::Pages, Icon::Pages, "페이지", Key::F7, "F7", "페이지를 만들고 누가 무엇을 볼지 정합니다"),
];

#[derive(Default)]
pub struct Side {
    tab: Tab,
    /// 서랍을 펼쳤는가. 처음에는 맵이 넓게 보이도록 접어 둔다.
    open: bool,
    pub page_name: Option<(ItemId, String)>,
    pub track_name: Option<(AssetHash, String)>,
    label: String,
    script: Option<Script>,
    condition: (String, u32),
    confirm: Option<(String, ClientMsg)>,
}

impl Side {
    pub fn reset(&mut self) { self.page_name = None; }
    pub fn load_script(&mut self, name: String, source: String) { self.script = Some(Script { name, source, enabled: true }); (self.tab, self.open) = (Tab::Manage, true); }
}

/// 다룰 수 있는 사람을 고르는 상자. 플레이어는 여럿을 고를 수 있다. 바뀌었으면 참.
pub fn control_box(ui: &mut Ui, id: impl std::hash::Hash, c: &mut Control, players: &[Player]) -> bool {
    let old = c.clone();
    let label = match c {
        Control::GmOnly => "GM만".to_string(),
        Control::Anyone => "모두".to_string(),
        _ => c.names().into_iter().collect::<Vec<_>>().join(", "),
    };
    let short: String = if label.chars().count() > 16 { label.chars().take(15).chain(['…']).collect() } else { label.clone() };
    ui.push_id(id, |ui| drop_menu(ui, &short, |ui| {
        ui.set_min_width(130.0);
        for (v, n) in [(Control::GmOnly, "GM만"), (Control::Anyone, "모두")] { if ui.selectable_label(*c == v, n).clicked() { *c = v; ui.close_menu(); } }
        let mut names = c.names();
        let all: std::collections::BTreeSet<String> = players.iter().filter(|p| !p.gm).map(|p| p.name.clone()).chain(names.iter().cloned()).collect();
        if all.is_empty() { return; }
        ui.separator();
        for n in all {
            let mut on = names.contains(&n);
            if ui.checkbox(&mut on, &n).changed() {
                if on { names.insert(n); } else { names.remove(&n); }
                *c = Control::of(names.clone());
            }
        }
    }).on_hover_text(label));
    *c != old
}


/// "3분 전"처럼 읽기 쉬운 시각.
fn ago(t: i64) -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    match (now - t).max(0) {
        s if s < 60 => "방금".into(),
        s if s < 3600 => format!("{}분 전", s / 60),
        s if s < 86_400 => format!("{}시간 전", s / 3600),
        s => format!("{}일 전", s / 86_400),
    }
}

impl Table {
    pub fn drawer_open(&self) -> bool { self.side.open }

    /// 헤더에 놓는 서랍 버튼들. 켜진 것을 다시 누르면 서랍을 접는다.
    pub fn tab_buttons(&mut self, ui: &mut Ui, me: &Player) {
        for (t, i, name, _, key, about) in &TABS[..if me.gm { 7 } else { 5 }] {
            if key_button(ui, HEAD, *i, name, key, about, self.side.open && self.side.tab == *t).clicked() { self.flip(*t); }
        }
    }
    pub fn tab_keys(&mut self, ctx: &Context, me: &Player) {
        for (t, _, _, k, ..) in &TABS[..if me.gm { 7 } else { 5 }] { if ctx.input(|i| i.key_pressed(*k)) { self.flip(*t); } }
    }
    fn flip(&mut self, t: Tab) { self.side.open = !(self.side.open && self.side.tab == t); self.side.tab = t; }

    pub fn close_drawer(&mut self) -> bool { std::mem::take(&mut self.side.open) }
    pub fn open_prop(&mut self, id: ItemId) {
        self.board.pick_prop(id);
        self.prop_win = Some(id);
    }

    pub fn fight(&mut self, id: TokenId) {
        let Some(t) = self.scene.tokens.get(&id).cloned() else { return };
        if self.tracker.entries.iter().any(|e| e.token == Some(id)) { return self.toast(format!("{}은(는) 이미 전투에 있습니다", t.name)); }
        self.tracker.entries.push(Entry { name: t.name.clone(), init: 0, token: Some(id), hidden: t.layer == Layer::Gm, conditions: vec![] });
        self.toast(format!("전투 순서에 넣었습니다: {}", t.name));
        self.send(ClientMsg::SetTracker(self.tracker.clone()));
    }

    pub fn asking(&self) -> bool { self.side.confirm.is_some() }

    pub fn show_side(&mut self, ui: &mut Ui, me: &Player) {
        let tab = self.side.tab;
        ScrollArea::vertical().id_salt(tab as u8).auto_shrink(false).show(ui, |ui| match tab {
            Tab::Board => self.board_tab(ui, me),
            Tab::Battle => self.battle_tab(ui, me),
            Tab::Sheets => self.sheets_tab(ui, me),
            Tab::Docs => self.docs_tab(ui, me),
            Tab::Sound => self.sound_tab(ui, me),
            Tab::Manage => self.manage_tab(ui),
            Tab::Pages => self.pages_tab(ui, me),
        });
    }

    /// 되돌릴 수 없는 일은 한 번 더 묻는다.
    pub fn ask(&mut self, what: String, m: ClientMsg) { self.side.confirm = Some((what, m)); }
    pub fn confirm(&mut self, ctx: &Context) {
        let Some((what, m)) = self.side.confirm.clone() else { return };
        modal(ctx, "confirm", |ui| {
            ui.heading(what);
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.add(primary("계속")).clicked() { self.send(m); self.side.confirm = None; }
                if ui.add(Button::new("취소").min_size(vec2(0.0, 36.0))).clicked() { self.side.confirm = None; }
            });
        });
    }

    fn board_tab(&mut self, ui: &mut Ui, me: &Player) {
        if !me.gm {
            section(ui, "보이는 토큰");
            let list: Vec<Token> = self.scene.tokens.values().filter(|t| t.layer == Layer::Token && self.board.visible(t.id)).cloned().collect();
            if list.is_empty() { ui.label(muted("보이는 토큰이 없습니다.")); }
            for t in list { if ui.horizontal(|ui| token_row(ui, &t, self.board.selected == Some(t.id))).inner { self.board.pick_token(t.id); self.board.look_at(t.pos); } }
            ui.add_space(6.0);
            ui.label(muted("토큰을 오른쪽 클릭하면 설정과 시트를 엽니다."));
            return;
        }
        section(ui, "토큰 생성");
        ui.horizontal_wrapped(|ui| {
            if ui.button("새 토큰").on_hover_text("그림 없이 색으로만 만듭니다").clicked() { let p = self.free_spot(); self.add_token(format!("토큰 {}", self.scene.tokens.len() + 1), p, None); }
            if ui.button("이미지에서").on_hover_text("이 컴퓨터의 그림으로 만듭니다. 그림은 공용 에셋에도 들어갑니다.").clicked() { let p = self.free_spot(); self.assets.pick(ui.ctx(), Purpose::NewToken(p)); }
            if ui.button("에셋에서").on_hover_text("라이브러리의 캐릭터 그림으로 만듭니다").clicked() { self.open_library(Shelf::Character, Slot::Free); }
        });
        section(ui, "맵");
        if ui.add_sized([ui.available_width(), 32.0], Button::new("전경, 배경, 크기 바꾸기")).clicked() { let s = self.scene.setup(); self.library.setup = Some((s.clone(), s)); }
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            ui.label(muted("놓기"));
            let b = |ui: &mut Ui, i, n, tip| key_button(ui, vec2(40.0, 32.0), i, n, "", tip, false).clicked();
            if b(ui, Icon::ImagePlus, "스크린 패널", "어느 페이지에서나 보이는 그림") { self.open_library(Shelf::Screen, Slot::Screen); }
            if b(ui, Icon::MarkerPlus, "마커 패널", "이 페이지에만 놓는 그림") { self.open_library(Shelf::Marker, Slot::Marker); }
            let r = key_button(ui, vec2(40.0, 32.0), Icon::DicePlus, "주사위", "", "눌러 굴리는 주사위를 놓습니다", false);
            let id = ui.make_persistent_id("dice_kinds");
            if r.clicked() { ui.memory_mut(|m| m.toggle_popup(id)); }
            popup_below_widget(ui, id, &r, PopupCloseBehavior::CloseOnClick, |ui| {
                ui.set_min_width(70.0);
                for sides in rt_core::prop::DICE { if ui.button(format!("d{sides}")).clicked() { self.add_prop(PropKind::Dice { sides, value: sides }, String::new(), [self.scene.unit * 1.6; 2], true, None); } }
            });
            let u = self.scene.unit;
            if b(ui, Icon::Cards, "카드 덱", "섞고 뽑는 덱을 놓습니다") { self.add_prop(PropKind::Deck { cards: vec![], back: None, up: false }, String::new(), [u * 2.0, u * 2.8], true, None); }
            if b(ui, Icon::Clock, "타이머", "모두에게 보이는 타이머를 놓습니다") { self.add_prop(PropKind::Timer { total: 300.0, left: 300.0, running: false }, String::new(), [u * 3.4, u * 1.4], false, None); }
        });
        self.scene_tools(ui);
        ui.add_space(8.0);
        self.finder(ui);
    }

    /// 놓인 것을 이름으로 찾아간다. 고치는 일은 판의 오른쪽 클릭에서 한다.
    fn finder(&mut self, ui: &mut Ui) {
        let n = self.scene.tokens.len() + self.props.len();
        CollapsingHeader::new(format!("오브젝트 찾기 ({n})")).id_salt("finder").show(ui, |ui| for l in &LAYERS {
            let tokens: Vec<Token> = self.scene.tokens.values().filter(|t| t.layer == l.layer).cloned().collect();
            let things: Vec<_> = self.props.values().filter(|x| x.prop.layer == l.layer).map(|x| x.prop.clone()).collect();
            if tokens.is_empty() && things.is_empty() { continue; }
            ui.label(muted(format!("{} 레이어", l.name)));
            for t in tokens { if ui.horizontal(|ui| token_row(ui, &t, self.board.selected == Some(t.id))).inner { self.board.use_layer(l.layer); self.board.pick_token(t.id); self.board.look_at(t.pos); } }
            for x in things {
                let hit = ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(Vec2::splat(12.0), Sense::hover());
                    icon(ui.painter(), r, props::icon_of(&x), MUTED);
                    ui.add(SelectableLabel::new(self.board.prop == Some(x.id), props::title_of(&x))).clicked()
                }).inner;
                if hit { self.board.use_layer(l.layer); self.board.pick_prop(x.id); self.board.look_at(x.pos); }
            }
        });
    }

    fn scene_tools(&mut self, ui: &mut Ui) {
        section(ui, "밝기와 날씨");
        let old = Env::of(&self.scene);
        let mut e = old;
        switch(ui, &mut e.fog, "토큰의 시야만큼만 보이기", "플레이어는 자기가 다루는 토큰이 보는 곳만 봅니다. 벽은 시야를 가립니다.");
        switch(ui, &mut e.daylight, "장면 전체가 밝음", "끄면 조명, 토큰의 빛, 암시야가 닿는 곳만 보입니다");
        icon_pick(ui, &mut e.weather, &[(Weather::Clear, Icon::Sun, "맑음"), (Weather::Rain, Icon::Rain, "비"), (Weather::Snow, Icon::Snow, "눈"), (Weather::Fog, Icon::Fog, "안개")]);
        if e != old { e.apply(&mut self.scene); self.board.touch(); self.put_setup(); }

        section(ui, "그리드");
        let g = &mut self.scene.grid;
        let before = g.clone();
        icon_pick(ui, &mut g.kind, &[(GridKind::Square, Icon::Square, "사각형"), (GridKind::Hex, Icon::Hex, "육각형"), (GridKind::None, Icon::Empty, "그리드 없음")]);
        ui.horizontal(|ui| {
            switch(ui, &mut g.show, "그리드 표시", "");
            ui.add_space(8.0);
            switch(ui, &mut g.snap, "칸에 맞추기", "옮긴 것이 칸의 가운데에 놓입니다");
        });
        CollapsingHeader::new("고급 설정").id_salt("grid_more").show(ui, |ui| Grid::new("grid_more").num_columns(2).spacing(vec2(10.0, 6.0)).show(ui, |ui| {
            ui.label(muted("한 칸의 크기"));
            ui.add(DragValue::new(&mut g.cell).range(8.0..=1000.0).speed(0.25).max_decimals(2).suffix("px"));
            ui.end_row();
            ui.label(muted("한 칸의 거리"));
            ui.horizontal(|ui| {
                ui.add(DragValue::new(&mut g.scale).range(0.01..=10_000.0).speed(0.1).max_decimals(2));
                ui.add(TextEdit::singleline(&mut g.unit).desired_width(40.0).char_limit(8)).on_hover_text("거리 단위. 예: m, ft");
            });
            ui.end_row();
            ui.label(muted("위치 보정"));
            ui.horizontal(|ui| for (v, l) in g.offset.iter_mut().zip(["가로 ", "세로 "]) { ui.add(DragValue::new(v).range(-1000.0..=1000.0).speed(0.25).max_decimals(2).prefix(l)); });
            ui.end_row();
        }));
        if *g != before { self.board.touch(); self.put_setup(); }
    }



    fn battle_tab(&mut self, ui: &mut Ui, me: &Player) {
        if !me.gm {
            if self.tracker.round == 0 { ui.label(muted("아직 전투가 시작되지 않았습니다.")); return; }
            ui.label(heading(format!("{}라운드", self.tracker.round)));
            for (i, e) in self.tracker.entries.iter().enumerate() {
                let now = i == self.tracker.turn;
                ui.horizontal(|ui| {
                    ui.label(RichText::new(e.init.to_string()).font(bold(14.0)).color(MUTED));
                    ui.label(if now { RichText::new(&e.name).font(bold(15.0)).color(AMBER) } else { RichText::new(&e.name) });
                });
                if !e.conditions.is_empty() { ui.label(RichText::new(conditions(&e.conditions)).size(12.5).color(RED_TEXT)); }
            }
            return;
        }
        let mut t = self.tracker.clone();
        ui.horizontal(|ui| {
            title(ui, if t.round > 0 { format!("{}라운드", t.round) } else { "전투 준비".into() });
            if t.round > 0 && ui.button("전투 끝내기").clicked() { t = Tracker::default(); }
        });
        ui.horizontal(|ui| {
            if ui.button("참가자 추가").clicked() { t.entries.push(Entry { name: "새 참가자".into(), init: 0, token: None, hidden: false, conditions: vec![] }); }
            if ui.button("높은 순 정렬").clicked() { t.sort(); }
            if ui.button("모두 굴림").on_hover_text("모두에게 1d20을 새로 굴려 줍니다").clicked() {
                for e in &mut t.entries { e.init = rand::Rng::gen_range(&mut rand::thread_rng(), 1..=20); }
                t.sort();
            }
        });
        if t.entries.is_empty() { ui.label(muted("토큰을 오른쪽 클릭해 '턴 추가'를 누르거나, 참가자를 직접 추가하세요.")); }
        let mut remove = None;
        let (turn, round) = (t.turn, t.round);
        for (i, e) in t.entries.iter_mut().enumerate() {
            let now = round > 0 && i == turn;
            Frame::none().fill(if now { RAISED } else { INK }).stroke(Stroke::new(1.0_f32, if now { AMBER } else { EDGE })).rounding(2.0).inner_margin(8.0).show(ui, |ui| {
                ui.push_id(i, |ui| {
                    ui.horizontal(|ui| {
                        ui.add(DragValue::new(&mut e.init).range(-99..=999));
                        // 남는 폭만 쓰게 오른쪽부터 채운다. 넘치면 패널이 계속 넓어진다.
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.small_button("×").on_hover_text("빼기").clicked() { remove = Some(i); }
                            ui.add(TextEdit::singleline(&mut e.name).char_limit(40).desired_width(ui.available_width() - 8.0));
                        });
                    });
                    ui.horizontal_wrapped(|ui| {
                        ui.checkbox(&mut e.hidden, "숨김").on_hover_text("플레이어의 순서표에 보이지 않습니다");
                        e.conditions.retain(|c| !ui.button(RichText::new(conditions(std::slice::from_ref(c))).size(12.5).color(RED_TEXT)).on_hover_text("눌러서 없앱니다").clicked());
                        drop_menu(ui, "상태 +", |ui| {
                            let (name, turns) = &mut self.side.condition;
                            ui.horizontal(|ui| {
                                ui.add(DragValue::new(turns).range(0..=99).suffix("턴"));
                                ui.label(muted("0은 계속"));
                            });
                            let mut add = None;
                            ui.horizontal_wrapped(|ui| for c in ["중독", "기절", "공포", "속박", "실명", "출혈", "화상", "은신"] { if ui.button(c).clicked() { add = Some(c.to_string()); } });
                            ui.horizontal(|ui| {
                                ui.add(TextEdit::singleline(name).hint_text("직접 입력").char_limit(20).desired_width(110.0));
                                if ui.button("추가").clicked() && !name.trim().is_empty() { add = Some(std::mem::take(name)); }
                            });
                            if let Some(name) = add {
                                e.conditions.push(Condition { name, turns: (*turns > 0).then_some(*turns) });
                                ui.close_menu();
                            }
                        });
                    });
                });
            });
        }
        if let Some(i) = remove { t.remove(i); }
        if t != self.tracker { self.tracker = t.clone(); self.send(ClientMsg::SetTracker(t)); }
    }

    fn sheets_tab(&mut self, ui: &mut Ui, me: &Player) {
        let mut new = None;
        if ui.add(primary("CoC 7판 탐사자 만들기")).clicked() { new = Some(coc::template()); }
        ui.horizontal(|ui| {
            if ui.button("JSON 가져오기").on_hover_text("구글 시트에서 가져오는 방법도 여기에 있습니다").clicked() { self.docs.importing.get_or_insert_with(Default::default); }
            drop_menu(ui, "다른 양식", |ui| for t in Sheet::templates().into_iter().filter(|t| t.system == System::Free) {
                if ui.button(&t.name).clicked() { new = Some(t); ui.close_menu(); }
            });
        });
        if let Some(t) = new {
            self.docs.expect_new = true;
            self.send(ClientMsg::PutSheet(Sheet { name: if me.gm { "새 캐릭터".into() } else { me.name.clone() }, ..t }));
        }
        section(ui, "캐릭터");
        if self.sheets.is_empty() { ui.label(muted("아직 캐릭터가 없습니다.")); }
        for s in &self.sheets {
            ui.horizontal(|ui| {
                if ui.add(SelectableLabel::new(self.docs.is_open(s.id), &s.name)).clicked() { self.docs.toggle_sheet(s.id); }
                let on = self.chat.speaker == Some(s.id);
                if ui.add(Button::new("말하기").small().selected(on)).on_hover_text("채팅과 굴림을 이 캐릭터의 이름으로 보냅니다").clicked() { self.chat.speaker = (!on).then_some(s.id); }
                if me.gm { ui.label(muted(s.control.names().into_iter().collect::<Vec<_>>().join(", "))); }
            });
        }
    }

    fn manage_tab(&mut self, ui: &mut Ui) {
        title(ui, "저장 시점");
        match self.hosting.as_ref().and_then(|h| h.file.as_ref()) {
            None => { ui.label(muted("이 방은 저장 파일이 없습니다.")); }
            Some(f) => {
                ui.label(muted("바뀐 내용은 20초마다 저장됩니다. 파일로 내보내기는 왼쪽 위 세션 메뉴의 저장입니다."));
                ui.label(muted(f.file_name().unwrap_or_default().to_string_lossy())).on_hover_text(f.display().to_string());
                ui.horizontal(|ui| {
                    ui.add(TextEdit::singleline(&mut self.side.label).hint_text("예: 보스전 직전").char_limit(40).desired_width(130.0));
                    if ui.button("시점 남기기").clicked() { let l = std::mem::take(&mut self.side.label); self.send(ClientMsg::Snapshot(l)); }
                });
                let list = self.gm.snapshots.clone();
                if list.is_empty() { ui.label(muted("10분마다 자동으로도 남습니다.")); }
                for s in list {
                    ui.horizontal(|ui| {
                        if ui.button("되돌리기").clicked() { self.ask(format!("'{}' ({}) 시점으로 되돌릴까요?", s.label, ago(s.time)), ClientMsg::Restore(s.id)); }
                        ui.add(Label::new(&s.label).truncate());
                        ui.label(muted(ago(s.time)));
                    });
                }
            }
        }
        section(ui, "스크립트");
        ui.label(muted("채팅에서 /이름 으로 부르는 Lua 명령입니다."));
        ui.horizontal(|ui| {
            if ui.button("새 스크립트").clicked() { self.side.script = Some(Script { name: "공격".into(), source: EXAMPLE.into(), enabled: true }); }
            if ui.button("파일 열기").clicked() { self.assets.pick(ui.ctx(), Purpose::Script); }
        });
        for s in self.gm.scripts.clone() {
            ui.horizontal(|ui| {
                let mut on = s.enabled;
                if ui.checkbox(&mut on, "").changed() { self.send(ClientMsg::PutScript(Script { enabled: on, ..s.clone() })); }
                if ui.button(&s.name).clicked() { self.side.script = Some(s.clone()); }
                if ui.small_button("×").clicked() { self.ask(format!("스크립트 '{}'을(를) 지울까요?", s.name), ClientMsg::RemoveScript(s.name.clone())); }
            });
        }
        let Some(mut s) = self.side.script.take() else { return };
        let mut open = true;
        Window::new("스크립트 편집").open(&mut open).default_size([560.0, 460.0]).default_pos([330.0, 110.0]).show(ui.ctx(), |ui| {
            ui.horizontal(|ui| {
                ui.label(muted("이름"));
                ui.add(TextEdit::singleline(&mut s.name).char_limit(40).desired_width(160.0));
                if ui.button("저장").clicked() { self.send(ClientMsg::PutScript(s.clone())); }
                if ui.button("내보내기").clicked() { self.assets.export(ui.ctx(), &s.name, "lua", s.source.clone()); }
            });
            ui.label(muted("rt.roll(식, 이름)  rt.quiet(식)  rt.say(글)  rt.get(시트, 칸)  rt.set(시트, 칸, 값)"));
            ScrollArea::vertical().show(ui, |ui| ui.add(TextEdit::multiline(&mut s.source).code_editor().desired_width(f32::INFINITY).desired_rows(20)));
        });
        if open { self.side.script = Some(s); }
    }
}

/// 색 점이 붙은 토큰 이름. 눌렀으면 참.
fn token_row(ui: &mut Ui, t: &Token, on: bool) -> bool {
    let (r, _) = ui.allocate_exact_size(vec2(12.0, 12.0), Sense::hover());
    ui.painter().circle_filled(r.center(), 5.0, Color32::from_rgb(t.color[0], t.color[1], t.color[2]));
    ui.add(SelectableLabel::new(on, &t.name)).clicked()
}

fn conditions(c: &[Condition]) -> String {
    c.iter().map(|c| match c.turns { Some(n) => format!("{} {n}턴", c.name), None => c.name.clone() }).collect::<Vec<_>>().join(", ")
}

const EXAMPLE: &str = r#"-- /공격 시트이름  : 명중을 굴리고, 맞으면 체력을 깎습니다.
rt.command("공격", function(target, who)
  local ac = rt.get(target, "방어도")
  if not ac then
    rt.say("'" .. target .. "' 시트를 찾을 수 없습니다")
    return
  end
  local hit = rt.roll("1d20+5>=" .. ac, target .. "에게 명중")
  if hit.success then
    local dmg = rt.roll("1d8+3", "피해")
    local hp, max = rt.get(target, "체력")
    rt.set(target, "체력", math.max(0, hp - dmg.total))
  end
end)
"#;

