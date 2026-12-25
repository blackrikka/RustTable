//! 접속한 뒤의 테이블 화면: 상태를 받아 적용하고 창들을 배치한다.
use crate::{assets::{kind, Assets, Data, Img, Kind, Out, Picked, Purpose}, board::{Ask, Board}, chat, dice3d::Throw, docs::Docs, library::Library, mixer::Mixing, pages::page_name, props::Placed, side::Side, sound::{Cmd, Sound}, theme::*};
use eframe::egui::{self, *};
use rt_core::{campaign::Track, prop::{Picture, Shelf}, sheet::Sheet, table::{AssetHash, Control, ItemId, MapImage, Player, Scene, Token}, tracker::Tracker};
use rt_net::{client::{Client, Event, Login}, proto::*, server::{lan_ip, Host, Invite}};
use std::{collections::{BTreeMap, HashMap, HashSet}, path::PathBuf, sync::Arc, time::{Duration, Instant}};

pub enum Next { Stay, Leave(Option<String>) }

const LOG_KEEP: usize = 500;
const TOKEN_COLORS: [[u8; 3]; 6] = [[201, 74, 48], [62, 124, 177], [221, 170, 60], [96, 150, 84], [138, 99, 172], [90, 96, 104]];

/// 이 PC에만 남는 취향.
#[derive(Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Prefs { pub music: f32, pub effect: f32, pub dice_3d: bool, pub weather: bool, /** 채팅 창을 펼쳐 두는가 */ pub chat: bool, /** 판 위에 뜨는 것들의 진하기 */ pub glass: f32 }
impl Default for Prefs { fn default() -> Self { Prefs { music: 0.6, effect: 0.8, dice_3d: true, weather: true, chat: true, glass: 0.8 } } }

pub struct Hosting { pub host: Host, pub local_only: bool, pub file: Option<PathBuf> }

pub struct Table {
    pub client: Client,
    pub hosting: Option<Hosting>,
    login: Login,
    /// 참가자에게 알려 줄 주소.
    address: Option<String>,
    me: Option<Player>,
    room: String,
    pub players: Vec<Player>,
    /// 내가 보고 있는 페이지.
    pub page: ItemId,
    pub scene: Scene,
    pub props: BTreeMap<ItemId, Placed>,
    pub library: Library,
    pub sheets: Vec<Sheet>,
    pub tracker: Tracker,
    pub gm: GmView,
    pub log: Vec<ChatEntry>,
    /// 지금 나는 소리와 받은 시각.
    pub playing: Vec<(Playing, Instant)>,
    pub mixing: Option<Mixing>,
    /// 되돌릴 일과 다시 할 일.
    pub history: (Vec<String>, Vec<String>),
    /// 내가 방금 고친 맵 설정. 늦게 온 응답으로 덮어쓰지 않는다.
    setup_edit: Option<Instant>,
    /// 이번 프레임을 시작할 때 작은 메뉴가 펼쳐져 있었는가.
    popup: bool,
    cut_in: Option<(AssetHash, Option<Instant>)>,
    latency: Option<Duration>,
    pub assets: Assets,
    pub sound: Sound,
    sounds: HashMap<AssetHash, Option<Arc<Vec<u8>>>>,
    pub board: Board,
    pub side: Side,
    pub docs: Docs,
    pub chat: chat::Chat,
    pub throws: Vec<(u64, Throw)>,
    pub prefs: Prefs,
    dropped: Vec<PathBuf>,
    toasts: Vec<(String, Instant)>,
    confirm_leave: Option<Exit>,
    closed: Option<String>,
}

#[derive(Clone, Copy, PartialEq)]
enum Exit { ToLobby, Quit }

impl Table {
    pub fn new(client: Client, hosting: Option<Hosting>, login: Login, prefs: Prefs) -> Self {
        let address = hosting.as_ref().filter(|h| !h.local_only).map(|h| match lan_ip() {
            Some(ip) => format!("{ip}:{}", h.host.port),
            None => format!("127.0.0.1:{}", h.host.port),
        });
        let sound = Sound::default();
        sound.send(Cmd::Volume { music: prefs.music, effect: prefs.effect });
        Table {
            client, hosting, login, address, me: None, room: String::new(), players: vec![], page: 0, scene: Scene::default(), props: BTreeMap::new(), library: Library::default(), sheets: vec![], tracker: Tracker::default(), gm: GmView::default(),
            log: vec![], playing: vec![], mixing: None, history: Default::default(), setup_edit: None, popup: false, cut_in: None, latency: None, assets: Assets::default(), sound, sounds: HashMap::new(), board: Board::default(), side: Side::default(), docs: Docs::default(),
            chat: Default::default(), throws: vec![], prefs, dropped: vec![], toasts: vec![], confirm_leave: None, closed: None,
        }
    }

    pub fn send(&self, m: ClientMsg) { self.client.send(m) }

    pub fn update(&mut self, ctx: &egui::Context) -> Next {
        self.receive(ctx);
        let Some(me) = self.me.clone() else { return self.connecting(ctx) };
        self.collect_files(ctx, &me);

        let mut next = Next::Stay;
        if ctx.input(|i| i.viewport().close_requested()) && self.hosting.is_some() && self.confirm_leave != Some(Exit::Quit) {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.confirm_leave = Some(Exit::Quit);
        }
        self.popup = ctx.memory(|m| m.any_popup_open()) || ctx.is_context_menu_open();
        set_glass(ctx, self.prefs.glass);
        self.flush_mix(ctx);
        self.shortcuts(ctx, &me);
        // 판을 화면 전체에 먼저 그리고 나머지를 그 위에 띄운다.
        CentralPanel::default().frame(Frame::none().fill(FIELD)).show(ctx, |ui| self.show_board(ui, &me));
        self.top_bar(ctx, &me, &mut next);
        SidePanel::left("menu").resizable(false).show_separator_line(false).exact_width(104.0).frame(Frame::none().inner_margin(Margin { left: 10.0, right: 4.0, top: 4.0, bottom: 10.0 })).show(ctx, |ui| self.show_menu(ui, &me));
        if ctx.input(|i| i.key_pressed(Key::F8)) { self.prefs.chat = !self.prefs.chat; }
        if self.prefs.chat {
            self.chat.unread = 0;
            SidePanel::right("chat").resizable(true).show_separator_line(false).default_width(310.0).width_range(290.0..=480.0).frame(panel()).show(ctx, |ui| {
                shield(ui, "chat_back");
                ui.horizontal(|ui| {
                    title(ui, "채팅");
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| if ui.button("접기 F8").on_hover_text("채팅을 접어 맵을 넓게 봅니다").clicked() { self.prefs.chat = false; });
                });
                self.party(ui, &me);
                self.show_chat(ui, &me);
            });
        } else {
            SidePanel::right("chat_closed").resizable(false).show_separator_line(false).exact_width(74.0).frame(Frame::none().inner_margin(6.0)).show(ctx, |ui| {
                let n = self.chat.unread;
                if menu_tile(ui, vec2(60.0, 72.0), "채팅", &if n > 0 { format!("새 글 {n}") } else { "F8".into() }, n > 0).clicked() { self.prefs.chat = true; }
            });
        }
        if self.drawer_open() {
            SidePanel::left("drawer").resizable(true).show_separator_line(false).default_width(330.0).width_range(300.0..=440.0).frame(panel()).show(ctx, |ui| { shield(ui, "drawer_back"); self.show_side(ui, &me) });
        }
        self.board.set_free(ctx.available_rect());
        self.show_docs(ctx, &me);
        if me.gm { self.show_setup(ctx); self.show_library(ctx); }
        if ctx.memory(|m| m.focused().is_none()) {
            if ctx.input(|i| i.key_pressed(Key::Delete)) { self.delete_picked(&me); }
            // 펼친 작은 메뉴가 있었으면 ESC는 그것만 닫는다.
            if ctx.input(|i| i.key_pressed(Key::Escape)) && !self.popup { self.escape(); }
        }
        self.drop_dialog(ctx);
        self.leave_dialog(ctx, &mut next);
        self.closed_dialog(ctx, &mut next);
        self.show_toasts(ctx);
        next
    }

    fn delete_picked(&mut self, me: &Player) {
        if let Some(id) = self.board.picked_drawing() { self.send(ClientMsg::Erase(id)); }
        if !me.gm { return; }
        if let Some(id) = self.board.selected { self.send(ClientMsg::RemoveToken(id)); }
        if let Some(id) = self.board.light { self.send(ClientMsg::RemoveLight(id)); }
        if let Some(id) = self.board.prop { self.send(ClientMsg::RemoveProp(id)); }
    }

    /// 위에 떠 있는 것부터 하나씩 닫는다.
    fn escape(&mut self) {
        if std::mem::take(&mut self.library.open) || self.library.setup.take().is_some() || self.board.cancel() { return; }
        self.close_drawer();
    }

    /// 바꾼 맵 설정을 화면에 먼저 반영하고 보낸다.
    pub fn put_setup(&mut self) {
        self.setup_edit = Some(Instant::now());
        self.send(ClientMsg::Setup(Box::new(self.scene.setup())));
    }

    fn show_board(&mut self, ui: &mut Ui, me: &Player) {
        self.board.effects = self.prefs.weather;
        let acts = self.board.show(ui, &self.scene, &self.props, &self.assets, &self.tracker, me);
        self.act(acts);
        match self.board.ask.take() {
            Some(Ask::Edit(id)) => self.open_token(id),
            Some(Ask::Fight(id)) => self.fight(id),
            Some(Ask::NewToken(p)) => self.add_token(format!("토큰 {}", self.scene.tokens.len() + 1), p, None),
            Some(Ask::EditProp(id)) => self.open_prop(id),
            Some(Ask::CopyProp(id)) => self.copy_prop(id),
            Some(Ask::Reorder(id, to)) => self.reorder(id, to),
            Some(Ask::Put(p)) => self.put_prop(p),
            Some(Ask::NextTurn) => self.next_turn(),
            Some(Ask::Undo) => self.send(ClientMsg::Undo),
            Some(Ask::Redo) => self.send(ClientMsg::Redo),
            None => {}
        }
        if self.board.moving { ui.ctx().request_repaint(); }
        let rect = self.board.free();
        if self.scene.map.is_none() && self.scene.tokens.is_empty() && self.props.is_empty() && self.scene.drawings.is_empty() {
            let text = if me.gm { "맵 이미지를 여기로 끌어다 놓으세요" } else { "GM이 맵을 준비하고 있습니다" };
            ui.painter().text(rect.center(), Align2::CENTER_CENTER, text, bold(18.0), MUTED);
        }
        self.throws.retain(|t| !t.1.over());
        self.board.rolling = self.throws.iter().any(|t| !t.1.settled());
        for (_, t) in &self.throws { t.paint(ui.painter(), rect); }
        self.paint_cut_in(ui, rect);
    }

    /// 컷인을 가운데에 잠깐 띄운다. 그림을 다 받은 때부터 센다.
    fn paint_cut_in(&mut self, ui: &Ui, rect: Rect) {
        const SHOW: f32 = 3.4;
        let Some((h, since)) = &mut self.cut_in else { return };
        let Some(Img::Ready(t)) = self.assets.images.get(h) else { if matches!(self.assets.images.get(h), Some(Img::Failed)) { self.cut_in = None; } return };
        let k = since.get_or_insert_with(Instant::now).elapsed().as_secs_f32();
        if k > SHOW { self.cut_in = None; return; }
        let a = (k / 0.25).min((SHOW - k) / 0.4).clamp(0.0, 1.0);
        let p = ui.painter();
        p.rect_filled(rect, 0.0, Color32::from_black_alpha((150.0 * a) as u8));
        let s = t.size_vec2() * ((rect.width() * 0.9) / t.size_vec2().x).min(rect.height() * 0.8 / t.size_vec2().y);
        let c = rect.center() + vec2((1.0 - (k / 0.35).min(1.0)).powi(3) * 160.0, 0.0);
        p.image(t.id(), Rect::from_center_size(c, s), Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE.gamma_multiply(a));
        ui.ctx().request_repaint();
    }

    pub fn my_name(&self) -> Option<String> { self.me.as_ref().map(|m| m.name.clone()) }

    /// 글자를 치거나 대화 상자가 떠 있을 때는 단축키가 끼어들지 않는다.
    fn shortcuts(&mut self, ctx: &egui::Context, me: &Player) {
        self.board.moving = false;
        if ctx.wants_keyboard_input() || self.confirm_leave.is_some() || !self.dropped.is_empty() || self.asking() || self.closed.is_some() { return; }
        // 글자를 칠 때의 Ctrl+Z는 입력 칸이 쓴다.
        if me.gm {
            let hit = |m, k| ctx.input_mut(|i| i.consume_key(m, k));
            let redo = hit(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z) || hit(Modifiers::COMMAND, Key::D) || hit(Modifiers::COMMAND, Key::Y);
            // Ctrl을 먼저 떼도 D가 화면을 밀지 않게 한다.
            if redo { self.board.pan_lock = true; }
            if redo { self.send(ClientMsg::Redo); } else if hit(Modifiers::COMMAND, Key::Z) { self.send(ClientMsg::Undo); }
        }
        if ctx.input(|i| i.modifiers.any()) { return; }
        let acts = ctx.input(|i| self.board.keys(i, &self.scene, me));
        self.act(acts);
        let (enter, r, n) = ctx.input(|i| (i.key_pressed(Key::Enter), i.key_pressed(Key::R), i.key_pressed(Key::N)));
        if enter { (self.chat.focus, self.prefs.chat) = (true, true); }
        if r { self.reroll(); }
        if n && me.gm { self.next_turn(); }
    }

    fn next_turn(&mut self) {
        if self.tracker.entries.is_empty() { return; }
        self.tracker.next();
        self.send(ClientMsg::SetTracker(self.tracker.clone()));
    }

    fn act(&mut self, acts: Vec<ClientMsg>) {
        for m in acts {
            // 내가 움직인 것은 호스트의 응답을 기다리지 않고 바로 반영한다.
            match &m {
                ClientMsg::MoveToken { id, pos, .. } => if let Some(t) = self.scene.tokens.get_mut(id) { t.pos = *pos; self.board.touch(); },
                // 열려 있는 속성 창이 옛 값을 다시 보내 숨김을 풀지 않게 한다.
                ClientMsg::PutToken(t) => self.side.set_token(t),
                ClientMsg::MoveProp { id, pos, .. } => if let Some(x) = self.props.get_mut(id) { x.prop.pos = *pos; },
                ClientMsg::Draw(id, d) if *id != 0 => { self.scene.drawings.insert(*id, d.clone()); }
                ClientMsg::PutLight(id, l) if *id != 0 => { self.scene.lights.insert(*id, *l); self.board.touch(); }
                _ => {}
            }
            self.send(m);
        }
    }

    fn receive(&mut self, ctx: &egui::Context) {
        while let Ok(e) = self.client.events.try_recv() {
            match e {
                Event::Latency(d) => self.latency = Some(d),
                Event::AssetProgress(h, p) => self.assets.progress(h, p),
                Event::Asset(h, b) => { self.assets.keep(h, &b); self.got_bytes(ctx, h, b); }
                Event::Closed(why) => self.closed = Some(why),
                Event::Msg(m) => self.apply(ctx, m),
            }
        }
        for r in self.assets.poll(ctx) {
            match r {
                Out::Picked(p) => self.use_picked(p),
                Out::Error(e) => self.toast(e),
                Out::Request(h) => self.send(ClientMsg::WantAsset(h)),
                Out::Bytes(h, b) => self.got_bytes(ctx, h, b),
            }
        }
        // 필요한데 아직 없는 이미지를 찾고, 더는 쓰지 않는 이미지는 버린다.
        let used: HashSet<AssetHash> = self.scene.assets().chain(self.docs.images()).chain(self.props.values().flat_map(|x| x.prop.assets())).chain(self.cut_in.map(|c| c.0)).collect();
        for h in &used {
            if !self.assets.images.contains_key(h) {
                self.assets.images.insert(*h, Img::Loading(0.0));
                self.assets.want(ctx, *h);
            }
        }
        let gm = self.me.as_ref().is_some_and(|m| m.gm);
        // GM이 막 고른 이미지는 호스트의 응답이 오기 전까지 장면에 없으므로 남겨 둔다.
        if !gm { self.assets.images.retain(|h, _| used.contains(h)); }
    }

    fn got_bytes(&mut self, ctx: &egui::Context, h: AssetHash, b: Vec<u8>) {
        if let Some(s) = self.sounds.get_mut(&h) {
            *s = Some(Arc::new(b));
            if self.playing.iter().any(|p| p.0.asset == h) { self.sync_sound(ctx); }
            return;
        }
        // 같은 그림을 판과 라이브러리에서 함께 기다릴 수 있다.
        if matches!(self.assets.thumbs.get(&h), Some(Img::Loading(_))) { self.assets.decode_thumb(ctx, h, b.clone()); }
        if matches!(self.assets.images.get(&h), Some(Img::Loading(_))) { self.assets.decode(ctx, h, b); }
    }

    pub fn sound_bytes(&mut self, ctx: &egui::Context, h: AssetHash) -> Option<Arc<Vec<u8>>> {
        if let Some(b) = self.sounds.get(&h) { return b.clone(); }
        self.sounds.insert(h, None);
        self.assets.want(ctx, h);
        None
    }

    fn set_playing(&mut self, ctx: &egui::Context, v: Vec<Playing>) {
        let now = Instant::now();
        let held = self.mixing.as_ref().and_then(|m| self.playing.iter().find(|p| m.holds(p.0.asset)).map(|p| (p.0.asset, p.0.volume)));
        self.playing = v.into_iter().map(|mut p| { if let Some((h, v)) = held { if h == p.asset { p.volume = v; } } (p, now) }).collect();
        self.sync_sound(ctx);
    }

    fn set_gm(&mut self, mut g: GmView) {
        // 음량을 끄는 중이면 내 화면의 값이 더 새롭다.
        if let Some(m) = &self.mixing {
            let v = self.gm.tracks.iter().find(|t| m.holds(t.asset)).map(|t| (t.asset, t.volume));
            if let Some((h, v)) = v { if let Some(t) = g.tracks.iter_mut().find(|t| t.asset == h) { t.volume = v; } }
        }
        self.gm = g;
    }

    fn set_props(&mut self, v: Vec<rt_core::prop::Prop>) { let since = Instant::now(); self.props = v.into_iter().map(|p| (p.id, Placed { prop: p, since })).collect(); }

    fn set_view(&mut self, ctx: &egui::Context, v: View) {
        let same = self.page == v.page;
        (self.page, self.scene) = (v.page, v.scene);
        // 되돌렸을 때는 보고 있던 자리를 지킨다.
        if same { self.board.touch(); self.board.unpick(); } else { self.board.new_scene(); }
        self.set_props(v.props);
        (self.sheets, self.tracker, self.log) = (v.sheets, v.tracker, v.log);
        self.docs.handouts = v.handouts.into_iter().map(|h| (h.id, h)).collect();
        self.gm = v.gm.unwrap_or_default();
        self.side.reset();
        self.set_playing(ctx, v.playing);
    }

    fn apply(&mut self, ctx: &egui::Context, m: ServerMsg) {
        let gm = self.me.as_ref().is_some_and(|m| m.gm);
        let s = &mut self.scene;
        match m {
            ServerMsg::Welcome { you, room, players, view } => {
                self.me = players.iter().find(|p| p.id == you).cloned();
                (self.room, self.players) = (room, players);
                self.set_view(ctx, *view);
            }
            ServerMsg::View(v) => self.set_view(ctx, *v),
            ServerMsg::Gm(g) => self.set_gm(g),
            ServerMsg::History { undo, redo } => self.history = (undo, redo),
            ServerMsg::Players(p) => self.players = p,
            ServerMsg::Chat(e) => {
                if let (ChatBody::Roll { roll, seed, .. }, true) = (&e.body, self.prefs.dice_3d) {
                    let color = if e.gm { Color32::from_rgb(196, 58, 40) } else { Color32::from_rgb(48, 128, 98) };
                    if let Some(t) = Throw::new(&roll.dice, *seed, color) {
                        self.throws.push((*seed, t));
                        if self.throws.len() > 3 { self.throws.remove(0); }
                    }
                }
                if !self.prefs.chat { self.chat.unread += 1; }
                self.log.push(e);
                if self.log.len() > LOG_KEEP { self.log.remove(0); }
            }
            ServerMsg::Notice(n) => self.toast(n),
            ServerMsg::TokenMoved { id, pos } => if let Some(t) = s.tokens.get_mut(&id) { t.pos = pos; self.board.touch() },
            ServerMsg::TokenSet(t) => {
                let id = t.id;
                // 방금 놓은 토큰을 바로 고칠 수 있게 골라 둔다.
                if s.tokens.insert(id, t).is_none() && gm { self.board.pick_token(id); }
                self.board.touch();
            }
            ServerMsg::TokenRemoved(id) => {
                s.tokens.remove(&id);
                if self.board.selected == Some(id) { self.board.selected = None; }
                self.board.touch();
            }
            ServerMsg::Setup(n) => {
                // 조절하는 중인 값을 늦게 온 응답이 되돌리면 안 된다.
                if !(gm && self.setup_edit.is_some_and(|t| t.elapsed() < Duration::from_millis(700))) {
                    let old = (s.size, s.unit, s.map.is_some());
                    s.set_setup(*n);
                    if old != (s.size, s.unit, s.map.is_some()) { self.board.fit(); }
                }
                self.board.touch();
            }
            ServerMsg::Wall(id, w) => { put(&mut s.walls, id, w); self.board.touch() }
            ServerMsg::Light(id, l) => {
                // 끌고 있는 조명은 내 화면이 더 새롭다.
                if !(gm && l.is_some() && self.board.light == Some(id)) { put(&mut s.lights, id, l); }
                self.board.touch()
            }
            ServerMsg::Drawing(id, d) => put(&mut s.drawings, id, d),
            ServerMsg::Prop(id, None) => { self.props.remove(&id); if self.board.prop == Some(id) { self.board.prop = None; } }
            ServerMsg::Prop(id, Some(mut p)) => {
                // 내가 고치고 있는 것은 내 화면이 더 새롭다. 덱의 카드와 타이머는 호스트의 것을 따른다.
                if let (Some(x), Some((i, t))) = (self.props.get(&id), self.board.prop_edit) {
                    if gm && i == id && t.elapsed() < Duration::from_millis(500) { let kind = std::mem::replace(&mut p, x.prop.clone()).kind; if !matches!(kind, rt_core::prop::PropKind::Image { .. } | rt_core::prop::PropKind::Dice { .. }) { p.kind = kind; } }
                }
                let new = self.props.insert(id, Placed { prop: p, since: Instant::now() }).is_none();
                if new && std::mem::take(&mut self.board.want_prop) { self.open_prop(id); }
            }
            ServerMsg::CutIn(h) => self.cut_in = Some((h, None)),
            ServerMsg::MapPing { by, pos } => self.board.ping(by, pos),
            ServerMsg::Page { id, scene, props } => {
                (self.page, *s) = (id, *scene);
                self.set_props(props);
                self.board.new_scene();
                self.side.reset();
                self.library.setup = None;
                if gm { let n = page_name(&self.scene.name).to_string(); self.toast(format!("페이지 이동: {n}")); }
            }
            ServerMsg::Sheet(n) => match self.sheets.iter_mut().find(|x| x.id == n.id) {
                Some(x) => if !self.docs.typing_in(n.id) { *x = n } else { self.docs.later.insert(n.id, n); },
                None => { if n.control == Control::Player(self.me.as_ref().map(|m| m.name.clone()).unwrap_or_default()) || self.docs.expect_new { self.docs.open_sheet(n.id); self.docs.expect_new = false; } self.sheets.push(n); }
            },
            ServerMsg::SheetRemoved(id) => { self.sheets.retain(|x| x.id != id); self.docs.later.remove(&id); }
            ServerMsg::Tracker(t) => self.tracker = t,
            ServerMsg::Handout { handout, popup } => self.docs.receive(handout, popup, gm),
            ServerMsg::HandoutRemoved(id) => { self.docs.handouts.remove(&id); }
            ServerMsg::Sound(v) => self.set_playing(ctx, v),
            ServerMsg::Preload(v) => for h in v { self.sound_bytes(ctx, h); },
            ServerMsg::Challenge { .. } | ServerMsg::Reject(_) | ServerMsg::Heartbeat(_) => {}
        }
    }

    pub fn toast(&mut self, s: String) {
        self.toasts.retain(|(t, _)| *t != s);
        self.toasts.push((s, Instant::now()));
    }

    fn use_picked(&mut self, p: Picked) {
        let name: String = p.name.chars().take(MAX_NAME).collect();
        match (p.purpose, p.data) {
            (Purpose::Vtt, Data::Vtt { bytes, size, mut scene }) => {
                let asset = self.client.upload(bytes);
                scene.name = name.clone();
                scene.map = Some(MapImage { asset, name, size });
                self.keep_picture(Shelf::Front, &scene.name, asset, size);
                self.scene_fit(&mut scene);
                self.send(ClientMsg::AddPage(scene));
            }
            (Purpose::Audio { effect }, Data::Audio { bytes, secs }) => {
                // 끌어다 놓은 짧은 소리는 효과음으로 본다. 목록에서 바꿀 수 있다.
                let effect = effect.unwrap_or(secs < 12.0);
                let asset = self.client.upload(bytes.clone());
                self.sounds.insert(asset, Some(bytes));
                self.send(ClientMsg::AddTrack(Track { asset, name: p.name.chars().take(80).collect(), effect, secs, volume: 0.8, repeat: None }));
            }
            (Purpose::Sheet, Data::Text(text)) => self.docs.importing.get_or_insert_with(Default::default).text = text,
            (_, Data::Text(t)) => self.side.load_script(name, t),
            (_, Data::Image { bytes, .. }) if bytes.len() > MAX_PLAYER_ASSET && !self.me.as_ref().is_some_and(|m| m.gm) => self.toast(format!("그림이 너무 큽니다 ({}MB까지)", MAX_PLAYER_ASSET >> 20)),
            (purpose, Data::Image { bytes, size }) => {
                let asset = self.client.upload(bytes);
                match purpose {
                    Purpose::Library(shelf) => self.keep_picture(shelf, &p.name, asset, size),
                    Purpose::Map => {
                        self.keep_picture(Shelf::Front, &name, asset, size);
                        let mut s = self.scene.setup();
                        s.map = Some(MapImage { asset, name, size });
                        s.fit_image();
                        self.send(ClientMsg::Setup(Box::new(s)));
                    }
                    Purpose::NewToken(pos) => { self.keep_picture(Shelf::Character, &name, asset, size); self.add_token(name, pos, Some(asset)) }
                    Purpose::TokenImage(id) => if let Some(mut t) = self.side.token(id).or_else(|| self.scene.tokens.get(&id).cloned()) {
                        t.image = Some(asset);
                        self.side.set_token(&t);
                        self.send(ClientMsg::PutToken(t));
                    },
                    Purpose::Handout => self.docs.set_image(asset),
                    _ => {}
                }
            }
            _ => {}
        }
    }

    /// 판에 바로 올린 그림도 다음에 다시 쓸 수 있게 라이브러리에 넣는다.
    fn keep_picture(&self, shelf: Shelf, name: &str, asset: AssetHash, size: [u32; 2]) {
        self.send(ClientMsg::PutPicture(Picture { id: 0, shelf, name: name.chars().take(60).collect(), asset, size }));
    }
    /// 가져온 맵은 벽이 그림에 맞춰져 있으므로 크기를 그림대로 둔다.
    fn scene_fit(&self, s: &mut Scene) { s.unit = s.grid.cell.clamp(8.0, 1000.0); let mut n = s.setup(); n.fit_image(); s.set_setup(n); }

    pub fn add_token(&mut self, name: String, pos: [f32; 2], image: Option<AssetHash>) {
        let color = TOKEN_COLORS[self.scene.tokens.len() % TOKEN_COLORS.len()];
        let name = clean_name(&name).unwrap_or_else(|_| "토큰".into());
        self.send(ClientMsg::PutToken(Token { name, pos, color, image, layer: self.board.layer, ..Default::default() }));
    }

    /// 새 토큰 자리. 이미 토큰이 있으면 옆 칸으로 비킨다.
    pub fn free_spot(&self) -> [f32; 2] {
        let g = &self.scene.grid;
        let mut p: [f32; 2] = self.board.middle().into();
        while self.scene.tokens.values().any(|t| Pos2::from(t.pos).distance(g.snap(p, 1.0).into()) < g.cell * 0.9) { p[0] += g.cell; }
        p
    }

    fn collect_files(&mut self, ctx: &egui::Context, me: &Player) {
        let files: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().filter_map(|f| f.path.clone()).collect());
        if files.is_empty() { return; }
        for f in files {
            match kind(&f) {
                Kind::Sheet => self.assets.load(ctx, f, Purpose::Sheet),
                _ if !me.gm => self.toast("맵과 토큰 파일은 GM만 올릴 수 있습니다".into()),
                Kind::Image if self.library.open => self.assets.load(ctx, f, Purpose::Library(self.library.shelf)),
                Kind::Image => self.dropped.push(f),
                Kind::Audio => self.assets.load(ctx, f, Purpose::Audio { effect: None }),
                Kind::Vtt => self.assets.load(ctx, f, Purpose::Vtt),
                Kind::Other => self.toast("이미지, 음원, dd2vtt 맵, 캐릭터 JSON만 놓을 수 있습니다".into()),
            }
        }
    }

    fn connecting(&mut self, ctx: &egui::Context) -> Next {
        if let Some(why) = self.closed.take() { return Next::Leave(Some(why)); }
        let mut next = Next::Stay;
        CentralPanel::default().frame(Frame::none().fill(FIELD)).show(ctx, |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space(ui.available_height() * 0.42);
                ui.spinner();
                ui.label("접속하는 중");
                if ui.button("취소").clicked() { next = Next::Leave(None); }
            });
        });
        next
    }

    fn top_bar(&mut self, ctx: &egui::Context, me: &Player, next: &mut Next) {
        TopBottomPanel::top("top").show_separator_line(false).frame(Frame::none().inner_margin(Margin { left: 10.0, right: 10.0, top: 8.0, bottom: 4.0 })).show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.set_height(34.0);
                // 방 이름을 비스듬한 노란 판에 얹는다.
                let g = ui.painter().layout_no_wrap(self.room.clone(), bold(16.0), INK);
                let (r, _) = ui.allocate_exact_size(vec2(g.size().x + 40.0, 34.0), Sense::hover());
                ui.painter().add(Shape::convex_polygon(vec![r.left_top(), r.right_top(), r.right_bottom() - vec2(16.0, 0.0), r.left_bottom()], AMBER, Stroke::NONE));
                ui.painter().galley(pos2(r.min.x + 12.0, r.center().y - g.size().y / 2.0), g, INK);
                if me.gm && self.gm.pages.len() > 1 { cell(ui, if self.page == self.gm.active || self.gm.places.iter().any(|(n, p)| *p == self.page && *n != me.name) { "페이지" } else { "나만 보는 페이지" }, page_name(&self.scene.name)); }
                if me.gm && (tile(ui, vec2(96.0, 34.0), "에셋 F9", "", self.library.open).on_hover_text("전경, 배경, 캐릭터, 마커, 컷인 그림을 모아 두고 씁니다").clicked() || ui.input(|i| i.key_pressed(Key::F9))) { self.toggle_library(); }
                cell(ui, "참가", &self.players.len().to_string());
                if self.tracker.round > 0 { cell(ui, "라운드", &self.tracker.round.to_string()); }
                if let (Some(l), false) = (self.latency, me.gm) { cell(ui, "지연", &format!("{}ms", l.as_millis())); }
                if self.assets.busy > 0 { ui.spinner(); }
                // 접속 정보와 나가기는 오른쪽 끝에 모은다.
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 5.0;
                    if tile(ui, vec2(70.0, 34.0), if self.hosting.is_some() { "방 닫기" } else { "나가기" }, "", false).clicked() {
                        if self.hosting.is_some() { self.confirm_leave = Some(Exit::ToLobby) } else { *next = Next::Leave(None) }
                    }
                    let mut copied = None;
                    if let Some(a) = &self.address {
                        match self.hosting.as_ref().map(|h| h.host.invite()) {
                            Some(Invite::Ready(code)) => if tile(ui, vec2(110.0, 34.0), "초대 코드 복사", "", false).on_hover_text("인터넷으로 참가하는 사람은 이 코드를 주소 칸에 붙여 넣습니다.\n포트포워딩이 필요 없고 통신이 암호화됩니다.").clicked() { copied = Some((code, "초대 코드를 복사했습니다")); },
                            Some(Invite::Opening) => { cell(ui, "초대 코드", "만드는 중"); ctx.request_repaint_after(Duration::from_millis(300)); }
                            Some(Invite::Failed(e)) => { ui.scope(|ui| cell(ui, "초대 코드", "사용 불가")).response.on_hover_text(e); }
                            _ => {}
                        }
                        if tile(ui, vec2(150.0, 34.0), a, "", false).on_hover_text("같은 공유기 안에서 쓰는 주소입니다. 눌러서 복사합니다.").clicked() { copied = Some((a.clone(), "주소를 복사했습니다")); }
                    } else if self.hosting.is_some() { cell(ui, "혼자 준비 중", "외부 접속 꺼짐"); }
                    if let Some((text, note)) = copied { ui.output_mut(|o| o.copied_text = text); self.toast(note.into()); }
                });
            });
        });
    }

    /// 통신 창 위에 놓는 참가자 명패.
    fn party(&self, ui: &mut Ui, me: &Player) {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(5.0, 5.0);
            for p in &self.players {
                let g = ui.painter().layout_no_wrap(p.name.clone(), bold(14.0), TEXT);
                let tag = match (p.gm, p.id == me.id) { (true, _) => "GM", (_, true) => "나", _ => "플레이어" };
                let (r, _) = ui.allocate_exact_size(vec2((g.size().x + 26.0).max(84.0), 42.0), Sense::hover());
                let mark = if p.gm { AMBER } else { GREEN_TEXT };
                cut_plate(ui.painter(), r, 8.0, if p.id == me.id { RAISED } else { INK }, EDGE);
                ui.painter().rect_filled(Rect::from_min_size(r.min, vec2(4.0, r.height())), 0.0, mark);
                ui.painter().galley(r.min + vec2(12.0, 4.0), g, TEXT);
                ui.painter().text(r.min + vec2(12.0, 24.0), Align2::LEFT_TOP, tag, FontId::proportional(11.0), mark);
            }
        });
        ui.add_space(6.0);
    }

    fn drop_dialog(&mut self, ctx: &egui::Context) {
        if self.dropped.is_empty() { return; }
        let mut done = false;
        modal(ctx, "drop", |ui| {
            ui.heading(if self.dropped.len() == 1 { "이 이미지를 어디에 쓸까요?".to_string() } else { format!("이미지 {}장을 토큰으로 놓을까요?", self.dropped.len()) });
            for p in self.dropped.iter().take(5) { ui.label(muted(p.file_name().unwrap_or_default().to_string_lossy())); }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if self.dropped.len() == 1 && ui.add(primary("맵으로 쓰기")).clicked() {
                    self.assets.load(ctx, self.dropped[0].clone(), Purpose::Map);
                    done = true;
                }
                if ui.add(Button::new("토큰으로 놓기").min_size(vec2(0.0, 36.0))).clicked() {
                    let p = self.free_spot();
                    for (i, f) in self.dropped.iter().enumerate() {
                        self.assets.load(ctx, f.clone(), Purpose::NewToken([p[0] + i as f32 * self.scene.grid.cell, p[1]]));
                    }
                    done = true;
                }
                if ui.add(Button::new("취소").min_size(vec2(0.0, 36.0))).clicked() { done = true; }
            });
        });
        if done { self.dropped.clear(); }
    }

    fn leave_dialog(&mut self, ctx: &egui::Context, next: &mut Next) {
        let Some(exit) = self.confirm_leave else { return };
        let saved = self.hosting.as_ref().and_then(|h| h.file.as_ref()).map(|f| f.display().to_string());
        modal(ctx, "leave", |ui| {
            ui.heading("방을 닫을까요?");
            let others = self.players.len().saturating_sub(1);
            if others > 0 { ui.label(format!("참가자 {others}명의 연결이 끊어집니다.")); }
            match &saved {
                Some(f) => { ui.label("지금까지의 내용은 저장됩니다."); ui.label(muted(f)); }
                None => { ui.label("저장 파일이 없는 방이라 내용이 모두 사라집니다."); }
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.add(primary(if saved.is_some() { "저장하고 닫기" } else { "방 닫기" })).clicked() {
                    match exit {
                        Exit::ToLobby => *next = Next::Leave(None),
                        Exit::Quit => ctx.send_viewport_cmd(ViewportCommand::Close),
                    }
                }
                if ui.add(Button::new("계속하기").min_size(vec2(0.0, 36.0))).clicked() { self.confirm_leave = None; }
            });
        });
    }

    fn closed_dialog(&mut self, ctx: &egui::Context, next: &mut Next) {
        let Some(why) = self.closed.clone() else { return };
        self.sound.send(Cmd::Sync(vec![]));
        modal(ctx, "closed", |ui| {
            ui.heading("연결이 끊어졌습니다");
            ui.label(why);
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if self.hosting.is_none() && ui.add(primary("다시 접속")).clicked() {
                    let c = ctx.clone();
                    match Client::connect(self.login.clone(), move || c.request_repaint()) {
                        Ok(client) => *self = Table::new(client, None, self.login.clone(), self.prefs),
                        Err(e) => *next = Next::Leave(Some(e)),
                    }
                }
                if ui.add(Button::new("처음 화면으로").min_size(vec2(0.0, 36.0))).clicked() { *next = Next::Leave(None); }
            });
        });
    }

    fn show_toasts(&mut self, ctx: &egui::Context) {
        const SHOW: Duration = Duration::from_secs(4);
        self.toasts.retain(|(_, t)| t.elapsed() < SHOW);
        if self.toasts.is_empty() { return; }
        ctx.request_repaint_after(Duration::from_millis(200));
        Area::new("toasts".into()).anchor(Align2::CENTER_TOP, vec2(0.0, 54.0)).order(Order::Tooltip).interactable(false).show(ctx, |ui| {
            for (s, _) in &self.toasts {
                Frame::none().fill(INK).stroke(Stroke::new(1.0_f32, MUTED)).rounding(2.0).inner_margin(Margin::symmetric(14.0, 9.0)).show(ui, |ui| ui.add(Label::new(s).extend()));
            }
        });
    }
}

fn put<T>(m: &mut std::collections::BTreeMap<u32, T>, id: u32, v: Option<T>) {
    match v { Some(v) => { m.insert(id, v); } None => { m.remove(&id); } }
}

fn panel() -> Frame { Frame::none().fill(glass(PANEL)).inner_margin(12.0) }

/// 비치는 서랍 아래의 판이 눌리지 않게 막는다.
fn shield(ui: &mut Ui, id: &str) { let r = ui.max_rect().expand(12.0); block(ui, r, id); }
