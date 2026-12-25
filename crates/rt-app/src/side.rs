//! 왼쪽 메뉴 타일과 서랍: 전투, 맵, 시트, 핸드아웃, 소리, 관리.
use crate::{assets::Purpose, board::LAYERS, sound::Cmd, table::Table, theme::*};
use eframe::egui::*;
use rt_core::{campaign::Script, coc, sheet::{Sheet, System}, table::{Control, GridKind, ItemId, Layer, Player, Scene, Token, TokenId, Weather}, tracker::{Condition, Entry, Tracker}};
use rt_net::proto::*;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, PartialEq, Default)]
enum Tab { #[default] Board, Battle, Sheets, Docs, Sound, Manage }

#[derive(Default)]
pub struct Side {
    tab: Tab,
    /// 서랍을 펼쳤는가. 처음에는 맵이 넓게 보이도록 접어 둔다.
    open: bool,
    /// 선택한 토큰의 편집본. 고치는 동안에는 늦게 온 응답으로 덮어쓰지 않는다.
    edit: Option<Token>,
    edited: Option<Instant>,
    scene_name: Option<(ItemId, String)>,
    label: String,
    script: Option<Script>,
    condition: (String, u32),
    confirm: Option<(String, ClientMsg)>,
}

impl Side {
    pub fn reset(&mut self) { (self.edit, self.scene_name) = (None, None); }
    pub fn token(&self, id: TokenId) -> Option<Token> { self.edit.clone().filter(|t| t.id == id) }
    pub fn set_token(&mut self, t: &Token) { if self.edit.as_ref().is_some_and(|e| e.id == t.id) { self.edit = Some(t.clone()); } }
    pub fn load_script(&mut self, name: String, source: String) { self.script = Some(Script { name, source, enabled: true }); (self.tab, self.open) = (Tab::Manage, true); }
}

/// 플레이어를 고르는 상자. 바뀌었으면 참.
pub fn control_box(ui: &mut Ui, id: &str, c: &mut Control, players: &[Player]) -> bool {
    let old = c.clone();
    let label = |c: &Control| match c {
        Control::GmOnly => "GM만".to_string(),
        Control::Anyone => "모두".to_string(),
        Control::Player(n) => n.clone(),
    };
    ComboBox::from_id_salt(id).width(ui.available_width().min(220.0)).selected_text(label(c)).show_ui(ui, |ui| {
        let who = players.iter().filter(|p| !p.gm).map(|p| Control::Player(p.name.clone()));
        for v in [Control::GmOnly, Control::Anyone].into_iter().chain(who) {
            let l = label(&v);
            ui.selectable_value(c, v, l);
        }
    });
    *c != old
}

fn choose<T: PartialEq + Copy>(ui: &mut Ui, v: &mut T, list: &[(T, &str)]) {
    ui.horizontal(|ui| { ui.spacing_mut().item_spacing.x = 2.0; for (x, n) in list { ui.selectable_value(v, *x, *n); } });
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

    /// 왼쪽 가장자리의 큰 메뉴 타일. 켜진 타일을 다시 누르면 서랍을 접는다.
    pub fn show_menu(&mut self, ui: &mut Ui, me: &Player) {
        const MENU: [(Tab, &str, &str); 6] = [(Tab::Battle, "전투", "COMBAT"), (Tab::Board, "맵", "MAP"), (Tab::Sheets, "시트", "DATA"), (Tab::Docs, "핸드아웃", "HANDOUT"), (Tab::Sound, "소리", "SOUND"), (Tab::Manage, "관리", "SYSTEM")];
        let open = self.drawer_open();
        let n = if me.gm { 6 } else { 5 };
        let h = ((ui.available_height() - 6.0 * (n - 1) as f32) / n as f32).clamp(48.0, 104.0);
        ui.spacing_mut().item_spacing.y = 6.0;
        const KEYS: [Key; 6] = [Key::F1, Key::F2, Key::F3, Key::F4, Key::F5, Key::F6];
        for (i, (t, name, en)) in MENU[..n].iter().enumerate() {
            let on = open && self.side.tab == *t;
            let r = menu_tile(ui, vec2(ui.available_width(), h), name, &format!("F{}  {en}", i + 1), on);
            if r.clicked() || ui.input(|x| x.key_pressed(KEYS[i])) {
                self.side.open = !on;
                self.side.tab = *t;
            }
        }
    }

    pub fn open_token(&mut self, id: TokenId) {
        self.board.selected = Some(id);
        (self.side.open, self.side.tab) = (true, Tab::Board);
    }

    pub fn fight(&mut self, id: TokenId) {
        let Some(t) = self.scene.tokens.get(&id) else { return };
        if self.tracker.entries.iter().any(|e| e.token == Some(id)) { return self.toast(format!("{}은(는) 이미 전투에 있습니다", t.name)); }
        self.tracker.entries.push(Entry { name: t.name.clone(), init: 0, token: Some(id), hidden: t.layer == Layer::Gm, conditions: vec![] });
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
        });
        self.confirm(ui.ctx());
    }

    /// 되돌릴 수 없는 일은 한 번 더 묻는다.
    fn ask(&mut self, what: String, m: ClientMsg) { self.side.confirm = Some((what, m)); }
    fn confirm(&mut self, ctx: &Context) {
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
        // 고른 것의 편집기는 목록이 길어도 바로 보이도록 위에 둔다.
        self.token_editor(ui, me);
        if me.gm { self.light_editor(ui); }
        section(ui, if me.gm { "토큰과 레이어" } else { "토큰" });
        if me.gm {
            ui.horizontal(|ui| {
                if ui.button("새 토큰").clicked() {
                    let p = self.free_spot();
                    self.add_token(format!("토큰 {}", self.scene.tokens.len() + 1), p, None);
                }
                if ui.button("이미지로 만들기").clicked() {
                    let p = self.free_spot();
                    self.assets.pick(ui.ctx(), Purpose::NewToken(p));
                }
            });
        }
        if self.scene.tokens.is_empty() { ui.label(muted("아직 토큰이 없습니다.")); }
        if !me.gm {
            for t in self.scene.tokens.values().filter(|t| t.layer == Layer::Token) {
                if !self.board.visible(t.id) { continue; }
                ui.horizontal(|ui| if token_row(ui, t, self.board.selected == Some(t.id)) { self.board.selected = Some(t.id); self.board.center = t.pos.into(); });
            }
            return;
        }
        ui.label(muted("새 토큰은 노란 레이어에 놓입니다. 판에서는 노란 레이어의 토큰만 잡힙니다."));
        for (l, name, _, tip) in LAYERS {
            let list: Vec<&Token> = self.scene.tokens.values().filter(|t| t.layer == l).collect();
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if tile(ui, vec2(150.0, 32.0), &format!("{name} 레이어 ({})", list.len()), "", self.board.layer == l).on_hover_text(tip).clicked() { self.board.use_layer(l); }
                let mut show = !self.board.hidden.contains(&l);
                if ui.checkbox(&mut show, "보기").on_hover_text("내 화면에서만 감춥니다").changed() { if show { self.board.hidden.remove(&l); } else { self.board.hidden.insert(l); } }
            });
            ui.label(muted(tip));
            let mut moved = None;
            for t in list {
                ui.horizontal(|ui| {
                    if token_row(ui, t, self.board.selected == Some(t.id)) { self.board.use_layer(l); self.board.selected = Some(t.id); self.board.center = t.pos.into(); }
                    ui.menu_button("옮기기", |ui| for (to, name, ..) in LAYERS.iter().filter(|x| x.0 != l) {
                        if ui.button(format!("{name} 레이어로")).clicked() { moved = Some(Token { layer: *to, ..t.clone() }); ui.close_menu(); }
                    });
                });
            }
            if let Some(t) = moved { self.side.set_token(&t); self.send(ClientMsg::PutToken(t)); }
        }
        self.scene_tools(ui);
    }

    fn scene_tools(&mut self, ui: &mut Ui) {
        section(ui, "장면");
        let scenes = self.gm.scenes.clone();
        for (id, name) in &scenes {
            ui.horizontal(|ui| {
                let on = *id == self.gm.active;
                let label = if name.is_empty() { "이름 없는 장면" } else { name };
                if ui.add(SelectableLabel::new(on, label)).on_hover_text("누르면 모두 이 장면으로 옮겨 갑니다").clicked() && !on { self.send(ClientMsg::ShowScene(*id)); }
            });
        }
        ui.horizontal(|ui| {
            if ui.button("새 장면").clicked() { self.send(ClientMsg::AddScene(Box::new(Scene::named(&format!("장면 {}", scenes.len() + 1))))); }
            if ui.button("dd2vtt 가져오기").on_hover_text("Dungeondraft 등에서 내보낸 맵을 벽, 문, 조명까지 불러옵니다").clicked() { self.assets.pick(ui.ctx(), Purpose::Vtt); }
        });
        let active = self.gm.active;
        if self.side.scene_name.as_ref().map(|n| n.0) != Some(active) { self.side.scene_name = Some((active, self.scene.name.clone())); }
        ui.horizontal(|ui| {
            let (_, n) = self.side.scene_name.as_mut().unwrap();
            if ui.add(TextEdit::singleline(n).hint_text("장면 이름").char_limit(40).desired_width(150.0)).changed() {
                let n = n.clone();
                self.scene.name = n.clone();
                self.send(ClientMsg::RenameScene(active, n));
            }
            if scenes.len() > 1 && danger(ui, "삭제").clicked() { self.ask("이 장면을 지울까요?".into(), ClientMsg::RemoveScene(active)); }
        });

        section(ui, "맵");
        ui.horizontal(|ui| {
            if ui.button("이미지 불러오기").clicked() { self.assets.pick(ui.ctx(), Purpose::Map); }
            if self.scene.map.is_some() && ui.button("치우기").clicked() { self.send(ClientMsg::SetMap(None)); }
        });
        if let Some(m) = &self.scene.map { ui.label(muted(format!("{} · {}×{}", m.name, m.size[0], m.size[1]))); }

        section(ui, "빛과 날씨");
        let old = Env::of(&self.scene);
        let mut e = old;
        ui.checkbox(&mut e.fog, "토큰의 시야만큼만 보이기").on_hover_text("플레이어는 자기가 다루는 토큰이 보는 곳만 봅니다. 벽은 시야를 가립니다.");
        ui.checkbox(&mut e.daylight, "장면 전체가 밝음").on_hover_text("끄면 조명, 토큰의 빛, 암시야가 닿는 곳만 보입니다");
        choose(ui, &mut e.weather, &[(Weather::Clear, "맑음"), (Weather::Rain, "비"), (Weather::Snow, "눈"), (Weather::Fog, "안개")]);
        if e != old { e.apply(&mut self.scene); self.board.touch(); self.send(ClientMsg::SetEnv(e)); }

        section(ui, "그리드");
        let g = &mut self.scene.grid;
        let before = g.clone();
        choose(ui, &mut g.kind, &[(GridKind::Square, "사각"), (GridKind::Hex, "육각"), (GridKind::None, "없음")]);
        ui.horizontal(|ui| {
            ui.checkbox(&mut g.show, "선 보기");
            ui.checkbox(&mut g.snap, "칸에 맞추기");
        });
        ui.horizontal(|ui| {
            ui.label(muted("한 칸"));
            ui.add(DragValue::new(&mut g.cell).range(8.0..=1000.0).speed(0.25).max_decimals(2).suffix("px"));
            ui.label(muted("="));
            ui.add(DragValue::new(&mut g.scale).range(0.01..=10_000.0).speed(0.1).max_decimals(2));
            ui.add(TextEdit::singleline(&mut g.unit).desired_width(34.0).char_limit(8));
        });
        ui.horizontal(|ui| {
            ui.label(muted("위치"));
            for (v, l) in g.offset.iter_mut().zip(["가로 ", "세로 "]) {
                ui.add(DragValue::new(v).range(-1000.0..=1000.0).speed(0.25).max_decimals(2).prefix(l));
            }
        });
        if *g != before { let g = g.clone(); self.board.touch(); self.send(ClientMsg::SetGrid(g)); }
    }

    fn token_editor(&mut self, ui: &mut Ui, me: &Player) {
        let Some(cur) = self.board.selected.and_then(|id| self.scene.tokens.get(&id)).filter(|t| t.movable_by(me)) else { self.side.edit = None; return };
        // 다른 사람도 고칠 수 있으므로, 내가 손을 떼면 호스트의 값으로 맞춘다.
        let idle = !self.side.edited.is_some_and(|t| t.elapsed() < Duration::from_millis(1200));
        if !self.side.edit.as_ref().is_some_and(|e| e.id == cur.id && (!idle || clean_name(&e.name).is_err())) { self.side.edit = Some(cur.clone()); }
        let mut t = self.side.edit.clone().unwrap();
        let before = t.clone();
        section(ui, "선택한 토큰");
        ui.push_id(t.id, |ui| {
            field(ui, "이름", &mut t.name, "", false);
            ui.horizontal(|ui| {
                ui.label(muted("크기"));
                ui.add(DragValue::new(&mut t.cells).range(0.25..=20.0).speed(0.05).max_decimals(2).suffix("칸"));
                ui.label(muted("색"));
                ui.color_edit_button_srgb(&mut t.color);
                if ui.button("이미지").clicked() { self.assets.pick(ui.ctx(), Purpose::TokenImage(t.id)); }
            });
            if me.gm {
                ui.horizontal(|ui| { ui.label(muted("레이어")); choose(ui, &mut t.layer, &LAYERS.map(|l| (l.0, l.1))); });
                ui.label(muted("이 토큰의 눈으로 볼 사람")).on_hover_text("시야를 가리는 맵에서 이 사람의 화면이 토큰의 시야만큼 열립니다. 방향키로 옮기는 내 토큰도 됩니다.");
                control_box(ui, "token_control", &mut t.control, &self.players);
            }
            ui.horizontal(|ui| {
                ui.checkbox(&mut t.sees, "시야");
                ui.label(muted("암시야"));
                ui.add(DragValue::new(&mut t.darkvision).range(0.0..=200.0).speed(0.1).max_decimals(1).suffix("칸"));
                ui.label(muted("빛"));
                ui.add(DragValue::new(&mut t.light).range(0.0..=200.0).speed(0.1).max_decimals(1).suffix("칸"));
            });
            if me.gm {
                ui.horizontal(|ui| {
                    if ui.button("전투에 넣기").clicked() {
                        self.fight(t.id);
                        self.side.tab = Tab::Battle;
                    }
                    if danger(ui, "삭제").clicked() { self.send(ClientMsg::RemoveToken(t.id)); }
                });
            }
        });
        if t != before {
            self.side.edited = Some(Instant::now());
            // 이름을 지우고 새로 쓰는 중에는 보내지 않는다.
            if clean_name(&t.name).is_ok() { self.send(ClientMsg::PutToken(t.clone())); }
            // 옮긴 레이어를 따라가야 계속 고칠 수 있다.
            if t.layer != before.layer { self.board.use_layer(t.layer); self.board.selected = Some(t.id); }
            self.side.edit = Some(t);
        }
    }

    fn light_editor(&mut self, ui: &mut Ui) {
        let Some((id, l)) = self.board.light.and_then(|id| Some((id, *self.scene.lights.get(&id)?))) else { return };
        let mut n = l;
        section(ui, "선택한 조명");
        ui.horizontal(|ui| {
            ui.label(muted("밝기 거리"));
            ui.add(DragValue::new(&mut n.radius).range(0.5..=200.0).speed(0.1).max_decimals(1).suffix("칸"));
            ui.color_edit_button_srgb(&mut n.color);
            if danger(ui, "삭제").clicked() { self.send(ClientMsg::RemoveLight(id)); self.board.light = None; }
        });
        if n != l { self.scene.lights.insert(id, n); self.board.touch(); self.send(ClientMsg::PutLight(id, n)); }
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
        if t.entries.is_empty() { ui.label(muted("토큰을 고르고 '전투에 넣기'를 누르거나, 참가자를 직접 추가하세요.")); }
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
                        ui.menu_button("상태 +", |ui| {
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
            ui.menu_button("다른 양식", |ui| for t in Sheet::templates().into_iter().filter(|t| t.system == System::Free) {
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
                if let (Control::Player(n), true) = (&s.control, me.gm) { ui.label(muted(n)); }
            });
        }
    }

    fn sound_tab(&mut self, ui: &mut Ui, me: &Player) {
        let before = self.prefs;
        for (v, n) in [(&mut self.prefs.music, "음악"), (&mut self.prefs.effect, "효과음")] {
            ui.horizontal(|ui| {
                ui.add_sized([44.0, 20.0], Label::new(n));
                ui.add(Slider::new(v, 0.0..=1.0).show_value(false));
                ui.label(muted(format!("{:.0}%", *v * 100.0)));
            });
        }
        ui.label(muted("음량은 내 화면에만 적용됩니다."));
        ui.checkbox(&mut self.prefs.weather, "날씨 효과 보기");
        if self.prefs != before { self.sound.send(Cmd::Volume { music: self.prefs.music, effect: self.prefs.effect }); }
        if !me.gm { return; }

        section(ui, "음악");
        if let Some((p, since)) = self.playing {
            let t = self.gm.tracks.iter().find(|t| t.asset == p.asset);
            let at = if p.paused { p.at } else { p.at + since.elapsed().as_secs_f32() };
            let clock = |s: f32| format!("{}:{:02}", s as u32 / 60, s as u32 % 60);
            if let Some(t) = t { ui.label(&t.name); ui.label(muted(format!("{} / {}", clock(at.min(t.secs)), clock(t.secs)))); }
            ui.horizontal(|ui| {
                if ui.button(if p.paused { "이어서" } else { "잠시 멈춤" }).clicked() { self.send(ClientMsg::Music(if p.paused { MusicCmd::Resume } else { MusicCmd::Pause })); }
                if ui.button("다음 곡").clicked() { self.send(ClientMsg::Music(MusicCmd::Next)); }
                if ui.button("끄기").clicked() { self.send(ClientMsg::Music(MusicCmd::Stop)); }
            });
            let mut one = p.repeat_one;
            if ui.checkbox(&mut one, "이 곡만 반복").changed() { self.send(ClientMsg::Music(MusicCmd::RepeatOne(one))); }
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
        }
        self.track_list(ui, false);
        section(ui, "효과음");
        self.track_list(ui, true);
    }

    fn track_list(&mut self, ui: &mut Ui, effect: bool) {
        if ui.button(if effect { "효과음 추가" } else { "음악 추가" }).clicked() { self.assets.pick(ui.ctx(), Purpose::Audio { effect }); }
        let tracks: Vec<_> = self.gm.tracks.iter().filter(|t| t.effect == effect).cloned().collect();
        if tracks.is_empty() { ui.label(muted("mp3, ogg, wav, flac, m4a를 넣을 수 있습니다.")); }
        for t in tracks {
            ui.allocate_ui_with_layout(vec2(ui.available_width(), 28.0), Layout::right_to_left(Align::Center), |ui| {
                let on = self.playing.is_some_and(|p| p.0.asset == t.asset);
                if ui.small_button("×").on_hover_text("목록에서 빼기").clicked() { self.send(ClientMsg::RemoveTrack(t.asset)); }
                let w = ui.available_width();
                if ui.add_sized([w, 26.0], Button::new(&t.name).selected(on).truncate()).clicked() {
                    self.send(if effect { ClientMsg::PlayEffect(t.asset) } else { ClientMsg::Music(MusicCmd::Play(t.asset)) });
                }
            });
        }
    }

    fn manage_tab(&mut self, ui: &mut Ui) {
        title(ui, "저장");
        match self.hosting.as_ref().and_then(|h| h.file.as_ref()) {
            None => { ui.label(muted("이 방은 저장 파일이 없습니다.")); }
            Some(f) => {
                ui.label(muted("바뀐 내용은 20초마다 저장됩니다."));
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

