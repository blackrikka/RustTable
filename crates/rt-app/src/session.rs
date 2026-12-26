//! 세션 이름을 누르면 펼쳐지는 메뉴와 그 창들: 초대, 룸 설정, 룸 변수, 확장, 파일로 저장하고 불러오기.
use crate::{assets::{file_name, Purpose}, side::control_box, table::{Exit, Table}, theme::*};
use eframe::egui::*;
use rt_core::{room::{ExtState, RoomVar, VarValue}, table::{Control, ItemId, Player}};
use rt_net::{client::{lan_code, link}, ext, proto::{clean_name, ClientMsg, RoomSettings}, server::{lan_ip, Invite}};
use std::{net::{IpAddr, SocketAddrV4}, path::PathBuf, sync::mpsc::Receiver, time::Duration};

#[derive(Clone, Copy, PartialEq)]
enum Show { Invite, Settings, Vars, Exts, Load, Missing }

type Job = Receiver<Result<usize, String>>;

#[derive(Default)]
pub struct Session {
    show: Option<Show>,
    settings: Option<RoomSettings>,
    password: String,
    /// 만들거나 고치고 있는 변수.
    var: Option<RoomVar>,
    /// 값을 치고 있는 변수. 늦게 온 값으로 덮어쓰지 않는다.
    typing: Option<ItemId>,
    /// 파일 창. 앞의 값이 참이면 저장할 자리를 고르는 중이다.
    picking: Option<(bool, Receiver<Option<PathBuf>>)>,
    job: Option<(bool, PathBuf, Job)>,
    file: Option<PathBuf>,
}

impl Session {
    pub fn is_open(&self) -> bool { self.show.is_some() }
    /// 열린 창을 닫는다. 닫은 것이 있으면 참.
    pub fn close(&mut self) -> bool { (self.settings, self.var) = (None, None); self.show.take().is_some() }
}

fn kind_name(v: &VarValue) -> &'static str { match v { VarValue::Number(_) => "숫자", VarValue::Text(_) => "글자", VarValue::Bool(_) => "참·거짓" } }

/// 값 하나를 고치는 칸. (고치는 중인가, 다 고쳤는가)
fn value_box(ui: &mut Ui, id: impl std::hash::Hash, v: &mut VarValue, name: &str, w: f32) -> (bool, bool) {
    match v {
        VarValue::Bool(b) => { let r = toggle(ui, b, name); (false, r.changed()) }
        VarValue::Number(n) => { let r = ui.push_id(id, |ui| ui.add(DragValue::new(n).range(-1e12..=1e12).speed(0.1).custom_formatter(|n, _| format!("{}", (n * 1000.0).round() / 1000.0)))).inner; named(ui, name, r.rect); (r.has_focus() || r.dragged(), r.drag_stopped() || r.lost_focus()) }
        VarValue::Text(t) => { let r = ui.add(TextEdit::singleline(t).id_salt(id).char_limit(500).desired_width(w)); named(ui, name, r.rect); (r.has_focus(), r.lost_focus()) }
    }
}

/// 줄마다 폭이 같은 이름 칸.
fn left(ui: &mut Ui, w: f32, l: Label) -> Response { ui.allocate_ui_with_layout(vec2(w, 22.0), Layout::left_to_right(Align::Center), |ui| { ui.set_width(w); ui.add(l) }).inner }

fn copy_row(ui: &mut Ui, label: &str, text: &str, button: &str) -> bool {
    ui.label(muted(label));
    ui.horizontal(|ui| {
        let mut s = text;
        ui.add(TextEdit::singleline(&mut s).desired_width(ui.available_width() - 104.0).font(TextStyle::Monospace));
        let hit = ui.add_sized([96.0, 26.0], Button::new(button)).clicked();
        if hit { ui.output_mut(|o| o.copied_text = text.into()); }
        hit
    }).inner
}

impl Table {
    /// 헤더 왼쪽의 세션 이름. 누르면 세션 메뉴가 펼쳐진다.
    pub fn session_menu(&mut self, ui: &mut Ui, me: &Player) {
        let name: String = if self.room.chars().count() > 18 { self.room.chars().take(17).chain(['…']).collect() } else { self.room.clone() };
        let g = ui.painter().layout_no_wrap(name, bold(15.0), INK);
        let (r, resp) = ui.allocate_exact_size(vec2(g.size().x + 58.0, 30.0), Sense::click());
        resp.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, "세션 메뉴"));
        named(ui, "세션 메뉴", r);
        let fill = if resp.hovered() { Color32::from_rgb(0xff, 0xca, 0x4d) } else { AMBER };
        ui.painter().add(Shape::convex_polygon(vec![r.left_top(), r.right_top(), r.right_bottom() - vec2(14.0, 0.0), r.left_bottom()], fill, Stroke::NONE));
        let w = g.size().x;
        ui.painter().galley(pos2(r.min.x + 10.0, r.center().y - g.size().y / 2.0), g, INK);
        icon(ui.painter(), Rect::from_center_size(pos2(r.min.x + w + 24.0, r.center().y), Vec2::splat(12.0)), Icon::Down, INK);
        let id = Id::new("session_menu");
        if resp.clicked() { ui.memory_mut(|m| m.toggle_popup(id)); }
        let resp = resp.on_hover_text(&self.room);
        popup_below_widget(ui, id, &resp, PopupCloseBehavior::CloseOnClick, |ui| {
            menu_style(ui, 220.0);
            let host = self.hosting.is_some();
            let row = |ui: &mut Ui, live: bool, i: Icon, n: &str, key: &str| ui.add_enabled(live, item(i, n).key(key).right()).clicked();
            if row(ui, true, Icon::Invite, "친구 초대", "") { self.session.show = Some(Show::Invite); }
            if row(ui, true, Icon::Gear, "룸 설정", "") { self.open_settings(); }
            if row(ui, me.gm || !self.vars.is_empty(), Icon::Braces, "룸 변수", "") { self.session.show = Some(Show::Vars); }
            if row(ui, me.gm, Icon::Puzzle, "게임의 확장", "") { self.session.show = Some(Show::Exts); }
            rule(ui);
            let busy = self.session.job.is_some() || self.session.picking.is_some();
            if row(ui, host && !busy, Icon::Save, "저장", "") { self.pick_session(ui.ctx(), true); }
            if row(ui, host && !busy, Icon::Load, "로드", "") { self.pick_session(ui.ctx(), false); }
            rule(ui);
            if row(ui, !self.history.0.is_empty(), Icon::Undo, "실행 취소", "Ctrl+Z") { self.send(ClientMsg::Undo); }
            if row(ui, !self.history.1.is_empty(), Icon::Redo, "다시 실행", "Ctrl+Y") { self.send(ClientMsg::Redo); }
            rule(ui);
            if row(ui, true, Icon::Exit, "룸에서 나가기", "") { self.confirm_leave = Some(Exit::ToLobby); }
        });
    }

    fn open_settings(&mut self) {
        self.session.settings = Some(RoomSettings { name: self.room.clone(), max_players: self.gm.max_players.max(1), password: None, rules: self.rules });
        self.session.password.clear();
        self.session.show = Some(Show::Settings);
    }

    pub fn set_vars(&mut self, v: Vec<RoomVar>) {
        let held = self.session.typing.and_then(|i| self.vars.iter().find(|x| x.id == i)).cloned();
        self.vars = v;
        if let Some(h) = held { if let Some(x) = self.vars.iter_mut().find(|x| x.id == h.id && x.value.same_kind(&h.value)) { x.value = h.value; } }
    }

    pub fn session_windows(&mut self, ctx: &Context, me: &Player) {
        self.poll_jobs(ctx);
        let Some(show) = self.session.show else { return };
        if !me.gm && matches!(show, Show::Exts | Show::Load | Show::Missing) { self.session.show = None; return; }
        let (name, w) = match show { Show::Invite => ("친구 초대", 420.0), Show::Settings => ("룸 설정", 420.0), Show::Vars => ("룸 변수", 520.0), Show::Exts => ("게임의 확장", 480.0), Show::Load => ("세션 불러오기", 440.0), Show::Missing => ("빠진 자료", 460.0) };
        let mut close = false;
        let tall = (ctx.screen_rect().height() - 190.0).clamp(220.0, 560.0);
        Window::new(name).id(Id::new(("session", name))).title_bar(false).resizable(false).pivot(Align2::CENTER_CENTER).default_pos(self.board.free().center()).frame(Frame::window(&ctx.style()).fill(PANEL).inner_margin(16.0)).show(ctx, |ui| {
            ui.set_width(w);
            ui.horizontal(|ui| {
                ui.label(RichText::new(name).font(bold(19.0)).color(TEXT));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| close = icon_button_sized(ui, Icon::Close, "닫기", false, 28.0).clicked());
            });
            ui.add_space(4.0);
            ScrollArea::vertical().id_salt(name).max_height(tall).min_scrolled_height(tall).auto_shrink([false, true]).show(ui, |ui| match show {
                Show::Invite => self.invite_form(ui),
                Show::Settings => self.settings_form(ui, me),
                Show::Vars => self.vars_form(ui, me),
                Show::Exts => self.exts_form(ui),
                Show::Load => self.load_form(ui),
                Show::Missing => self.missing_form(ui),
            });
        });
        if close { self.session.close(); }
    }

    fn invite_form(&mut self, ui: &mut Ui) {
        let mut copied = false;
        let Some(h) = &self.hosting else {
            // 플레이어는 자기가 들어온 코드를 그대로 전할 수 있다.
            let a = rt_net::client::address(&self.login.addr);
            let code = a.parse::<SocketAddrV4>().map_or(a, |a| lan_code(*a.ip(), a.port()));
            if copy_row(ui, "초대 코드", &code, "코드 복사") | copy_row(ui, "접속 링크", &link(&code), "링크 복사") { self.toast("복사했습니다".into()); }
            ui.label(muted("시작 화면의 참가 칸에 코드나 링크를 붙여 넣으면 들어옵니다."));
            return;
        };
        if h.local_only { ui.label("혼자 준비하는 방이라 다른 사람은 들어올 수 없습니다."); ui.label(muted("방을 닫고 시작 화면에서 '혼자 준비'를 끈 뒤 이어하기로 다시 여세요.")); return; }
        ui.label(muted("시작 화면의 참가 칸에 코드나 링크를 붙여 넣으면 들어옵니다."));
        section(ui, "인터넷으로");
        match h.host.invite() {
            Invite::Ready(c) => { copied |= copy_row(ui, "초대 코드", &c, "코드 복사") | copy_row(ui, "접속 링크", &link(&c), "링크 복사"); ui.label(muted("공유기를 설정하지 않아도 되고, 주고받는 내용은 끝에서 끝까지 암호화됩니다.")); }
            Invite::Opening => { ui.horizontal(|ui| { ui.spinner(); ui.label("초대 코드를 만드는 중입니다"); }); ui.ctx().request_repaint_after(Duration::from_millis(300)); }
            Invite::Failed(e) => { ui.label(RichText::new("초대 코드를 만들지 못했습니다.").color(RED_TEXT)).on_hover_text(e); }
            Invite::Off => { ui.label(muted("이 방은 초대 코드 없이 열었습니다.")); }
        }
        if let Some(IpAddr::V4(ip)) = lan_ip() {
            section(ui, "같은 공유기에서");
            let c = lan_code(ip, h.host.port);
            copied |= copy_row(ui, "초대 코드", &c, "코드 복사 ") | copy_row(ui, "접속 링크", &link(&c), "링크 복사 ");
        }
        ui.add_space(4.0);
        ui.label(muted(format!("지금 {}명 / 최대 {}명{}", self.players.len(), self.gm.max_players, if self.gm.locked { " · 비밀번호 있음" } else { "" })));
        if copied { self.toast("복사했습니다".into()); }
    }

    fn settings_form(&mut self, ui: &mut Ui, me: &Player) {
        section(ui, "참가자");
        for p in self.players.clone() {
            ui.horizontal(|ui| {
                ui.label(RichText::new(&p.name).font(bold(14.0)).color(TEXT));
                ui.label(muted(if p.gm { "GM" } else if p.id == me.id { "나" } else { "플레이어" }));
                if me.gm && !p.gm { ui.with_layout(Layout::right_to_left(Align::Center), |ui| if danger(ui, "내보내기").clicked() { self.ask(format!("{} 님을 방에서 내보낼까요?", p.name), ClientMsg::Kick(p.name.clone())); }); }
            });
        }
        let Some(mut s) = self.session.settings.take() else { return };
        if !me.gm {
            section(ui, "플레이어에게 허락된 일");
            let r = self.rules;
            for (on, n) in [(r.draw, "그리기, 글, 핀"), (r.upload, "공용 에셋에 올리기"), (r.ping, "핑 찍기")] { ui.horizontal(|ui| { let (q, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover()); icon(ui.painter(), q, if on { Icon::Check } else { Icon::Ban }, if on { GREEN_TEXT } else { RED_TEXT }); ui.label(n); }); }
            ui.label(muted("룸 설정은 GM만 바꿀 수 있습니다."));
            self.session.settings = Some(s);
            return;
        }
        section(ui, "방");
        let r = field(ui, "세션 이름", &mut s.name, "", false);
        named(ui, "세션 이름 칸", r.rect);
        ui.horizontal(|ui| { ui.label(muted("최대 인원")); ui.add(DragValue::new(&mut s.max_players).range(1..=32).suffix("명")); });
        section(ui, "접근 권한");
        ui.label(muted(if self.gm.locked { "지금은 비밀번호를 알아야 들어옵니다." } else { "지금은 코드를 아는 누구나 들어옵니다." }));
        let mut change = s.password.is_some();
        if switch(ui, &mut change, "비밀번호 바꾸기", "비워 두고 저장하면 비밀번호를 없앱니다") { s.password = change.then(String::new); }
        if let Some(p) = &mut s.password { ui.add(TextEdit::singleline(p).password(true).hint_text("비우면 비밀번호 없음").char_limit(100).desired_width(f32::INFINITY)); }
        ui.label(muted("인원과 비밀번호는 이 방을 여는 동안만 쓰입니다. 이미 들어온 사람은 그대로 있습니다."));
        section(ui, "플레이어가 할 수 있는 일");
        switch(ui, &mut s.rules.draw, "그리기, 글, 핀", "토큰 레이어에 그리고 쓰고 핀을 놓습니다");
        switch(ui, &mut s.rules.upload, "공용 에셋에 올리기", "");
        switch(ui, &mut s.rules.ping, "핑 찍기", "시선 집중 핑은 늘 GM만 찍습니다");
        if !self.gm.missing.is_empty() && ui.button(format!("빠진 자료 {}개 보기", self.gm.missing.len())).clicked() { self.session.show = Some(Show::Missing); }
        ui.add_space(8.0);
        let mut done = false;
        ui.horizontal(|ui| {
            if ui.add(primary("변경사항 저장")).clicked() {
                match clean_name(&s.name) { Ok(_) => { self.send(ClientMsg::SetRoom(Box::new(s.clone()))); done = true; } Err(e) => self.toast(e) }
            }
            if ui.add(Button::new("취소").min_size(vec2(0.0, 36.0))).clicked() { done = true; }
        });
        if done { self.session.show = None; } else { self.session.settings = Some(s); }
    }

    fn vars_form(&mut self, ui: &mut Ui, me: &Player) {
        ui.label(muted("숫자와 참·거짓은 굴림식에 {이름}으로 넣어 쓸 수 있습니다. 예: 1d20+{사기}"));
        ui.add_space(4.0);
        let mut vars = std::mem::take(&mut self.vars);
        let mut typing = None;
        if vars.is_empty() { ui.label(muted("아직 변수가 없습니다.")); }
        for v in &mut vars {
            ui.horizontal(|ui| {
                ui.set_min_height(28.0);
                left(ui, 130.0, Label::new(RichText::new(&v.name).font(bold(14.0)).color(TEXT)).truncate());
                left(ui, 52.0, Label::new(muted(kind_name(&v.value))));
                if v.write.allows(me) {
                    let (busy, done) = value_box(ui, v.id, &mut v.value, &format!("{} 값", v.name), 170.0);
                    if busy { typing = Some(v.id); }
                    if done { self.send(ClientMsg::SetVar(v.id, v.value.clone())); }
                } else { ui.add(Label::new(v.value.show()).truncate()); }
                if me.gm {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if icon_button(ui, Icon::Trash, &format!("{} 삭제", v.name), false).clicked() { self.ask(format!("변수 '{}'을(를) 지울까요?", v.name), ClientMsg::RemoveVar(v.id)); }
                        if icon_button(ui, Icon::Pencil, &format!("{} 고치기", v.name), false).clicked() { self.session.var = Some(v.clone()); }
                        let hidden = !matches!(v.read, Control::Anyone);
                        let (r, resp) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::hover());
                        icon(ui.painter(), r.shrink(3.0), if hidden { Icon::EyeOff } else { Icon::Eye }, MUTED);
                        let who = |c: &Control| match c { Control::GmOnly => "GM만".into(), Control::Anyone => "모두".into(), _ => c.names().into_iter().collect::<Vec<_>>().join(", ") };
                        resp.on_hover_text(format!("보는 사람: {}\n바꾸는 사람: {}", who(&v.read), who(&v.write)));
                    });
                }
            });
        }
        self.session.typing = typing;
        self.vars = vars;
        if !me.gm { return; }
        ui.add_space(6.0);
        let Some(mut v) = self.session.var.take() else {
            if ui.button("변수 추가").clicked() { self.session.var = Some(RoomVar { id: 0, name: String::new(), value: VarValue::Number(0.0), read: Control::Anyone, write: Control::GmOnly }); }
            return;
        };
        section(ui, if v.id == 0 { "새 변수" } else { "변수 고치기" });
        let mut done = false;
        Grid::new("var").num_columns(2).spacing(vec2(12.0, 7.0)).show(ui, |ui| {
            ui.label(muted("이름"));
            let r = ui.add(TextEdit::singleline(&mut v.name).char_limit(30).desired_width(200.0));
            named(ui, "변수 이름 칸", r.rect);
            ui.end_row();
            ui.label(muted("자료형"));
            ui.horizontal(|ui| for k in [VarValue::Number(0.0), VarValue::Text(String::new()), VarValue::Bool(false)] { if ui.selectable_label(v.value.same_kind(&k), kind_name(&k)).clicked() && !v.value.same_kind(&k) { v.value = k; } });
            ui.end_row();
            ui.label(muted("값"));
            value_box(ui, "new", &mut v.value, "변수 값", 200.0);
            ui.end_row();
            ui.label(muted("보는 사람"));
            control_box(ui, "read", &mut v.read, &self.players);
            ui.end_row();
            ui.label(muted("바꾸는 사람"));
            control_box(ui, "write", &mut v.write, &self.players);
            ui.end_row();
        });
        ui.label(muted("볼 수 없는 사람에게는 변수가 있다는 것도 알리지 않습니다."));
        ui.horizontal(|ui| {
            if ui.add(primary("변수 저장")).clicked() {
                v.name = v.name.trim().into();
                match v.check() {
                    Ok(()) if self.vars.iter().any(|x| x.name == v.name && x.id != v.id) => self.toast("같은 이름의 변수가 있습니다".into()),
                    Ok(()) => { self.send(ClientMsg::PutVar(v.clone())); done = true; }
                    Err(e) => self.toast(e),
                }
            }
            if ui.add(Button::new("취소").min_size(vec2(0.0, 36.0))).clicked() { done = true; }
        });
        if !done { self.session.var = Some(v); }
    }

    fn exts_form(&mut self, ui: &mut Ui) {
        ui.label(muted("프로그램에 함께 들어 있는 확장입니다. 꺼도 세션의 자료와 확장의 설정은 그대로 남습니다."));
        for m in ext::ALL {
            let old = self.gm.exts.get(m.id).cloned().unwrap_or_default();
            let mut s: ExtState = old.clone();
            let mut done = false;
            ui.add_space(4.0);
            Frame::none().fill(INK).stroke(Stroke::new(1.0_f32, if s.on { AMBER } else { EDGE })).rounding(2.0).inner_margin(10.0).show(ui, |ui| ui.push_id(m.id, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    done |= toggle(ui, &mut s.on, m.name).changed();
                    ui.label(RichText::new(m.name).font(bold(15.0)).color(TEXT));
                    ui.label(muted(format!("버전 {}", m.version)));
                });
                ui.add(Label::new(muted(m.about)).wrap());
                CollapsingHeader::new("설정").id_salt("config").show(ui, |ui| for x in m.settings {
                    let mut v = s.config.get(x.key).filter(|v| v.same_kind(&x.default())).cloned().unwrap_or_else(|| x.default());
                    let before = v.clone();
                    ui.horizontal(|ui| {
                        left(ui, 150.0, Label::new(x.name)).on_hover_text(x.about);
                        done |= value_box(ui, x.key, &mut v, x.name, 160.0).1;
                    });
                    if v != before { s.config.insert(x.key.into(), v); }
                });
            }));
            // 글자를 치는 동안에는 화면에만 두고, 다 치면 보낸다.
            if s != old { self.gm.exts.insert(m.id.into(), s.clone()); }
            if done { self.send(ClientMsg::SetExt(m.id.into(), s)); }
        }
    }

    // 저장과 불러오기

    fn pick_session(&mut self, ctx: &Context, save: bool) {
        // 자동 검증은 파일 창을 띄우지 않고 정해 준 자리를 쓴다.
        #[cfg(feature = "harness")]
        if let Some(p) = std::env::var_os("RUSTTABLE_EXPORT").map(PathBuf::from) { if save { self.export(p) } else { self.ask_load(p) } return; }
        let (tx, rx) = std::sync::mpsc::channel();
        self.session.picking = Some((save, rx));
        let dialog = rfd::FileDialog::new().add_filter("RustTable 세션", &["rtable"]).set_title(if save { "세션을 파일로 저장" } else { "불러올 세션 파일 고르기" }).set_file_name(if save { format!("{}.rtable", file_name(&self.room)) } else { String::new() });
        let run = move |d: rfd::FileDialog| if save { d.save_file() } else { d.pick_file() };
        #[cfg(target_os = "macos")]
        let _ = tx.send(run(dialog));
        #[cfg(not(target_os = "macos"))]
        { let ctx = ctx.clone(); std::thread::spawn(move || { let _ = tx.send(run(dialog)); ctx.request_repaint(); }); }
        #[cfg(target_os = "macos")]
        let _ = ctx;
    }

    fn export(&mut self, p: PathBuf) {
        let Some(h) = &self.hosting else { return };
        if h.file.as_ref().is_some_and(|f| f.canonicalize().ok() == p.canonicalize().ok() && p.exists()) { return self.toast("지금 쓰고 있는 세션 파일입니다. 다른 이름으로 저장해 주세요.".into()); }
        self.session.job = Some((true, p.clone(), h.host.export(p)));
    }

    /// 덮어쓰기 전에 확인하는 창을 연다.
    pub fn ask_load(&mut self, p: PathBuf) {
        if self.hosting.is_none() { return self.toast("세션 파일은 방을 연 GM만 불러올 수 있습니다".into()); }
        (self.session.file, self.session.show) = (Some(p), Some(Show::Load));
    }

    fn poll_jobs(&mut self, ctx: &Context) {
        if let Some((save, r)) = &self.session.picking {
            match r.try_recv() {
                Ok(p) => { let save = *save; self.session.picking = None; if let Some(p) = p { if save { self.export(p) } else { self.ask_load(p) } } }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.session.picking = None,
                _ => {}
            }
        }
        let Some((save, path, r)) = &self.session.job else { return };
        ctx.request_repaint_after(Duration::from_millis(100));
        let res = match r.try_recv() { Ok(r) => r, Err(std::sync::mpsc::TryRecvError::Empty) => return, Err(_) => Err("작업이 끝나기 전에 멈췄습니다".into()) };
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let save = *save;
        self.session.job = None;
        match (save, res) {
            (true, Ok(0)) => self.toast(format!("저장했습니다: {name}")),
            (true, Ok(n)) => self.toast(format!("저장했습니다: {name} (원본을 찾지 못한 자료 {n}개는 빠졌습니다)")),
            (true, Err(e)) => self.toast(format!("저장하지 못했습니다. {e}")),
            (false, Ok(n)) => { self.toast(format!("불러왔습니다: {name}")); self.session.show = (n > 0).then_some(Show::Missing); }
            (false, Err(e)) => { self.toast(format!("불러오지 못했습니다. 지금 세션은 그대로입니다. {e}")); self.session.show = None; }
        }
    }

    fn load_form(&mut self, ui: &mut Ui) {
        let Some(p) = self.session.file.clone() else { self.session.show = None; return };
        ui.label(format!("'{}'의 내용으로 지금 세션을 바꿉니다.", p.file_name().unwrap_or_default().to_string_lossy()));
        ui.label("참가자는 나가지 않고 새 내용을 이어서 봅니다.");
        let back = self.hosting.as_ref().and_then(|h| h.file.as_ref()).is_some();
        ui.label(muted(if back { "지금 세션은 저장 파일 옆의 백업 폴더에 먼저 남깁니다. 파일에 문제가 있으면 아무것도 바꾸지 않습니다." } else { "이 방은 저장 파일이 없어 백업을 남길 수 없습니다. 필요하면 세션 메뉴의 저장을 먼저 쓰세요." }));
        ui.add_space(8.0);
        if self.session.job.is_some() { ui.horizontal(|ui| { ui.spinner(); ui.label("파일을 확인하는 중입니다"); }); return; }
        ui.horizontal(|ui| {
            if ui.add(primary("불러오기")).clicked() { if let Some(h) = &self.hosting { self.session.job = Some((false, p.clone(), h.host.load(p.clone()))); } }
            if ui.add(Button::new("취소").min_size(vec2(0.0, 36.0))).clicked() { self.session.show = None; }
        });
    }

    fn missing_form(&mut self, ui: &mut Ui) {
        if self.gm.missing.is_empty() { ui.label("빠진 자료가 없습니다."); return; }
        ui.label(muted("원본을 찾을 수 없는 자료입니다. 같은 그림이나 소리를 골라 다시 등록하면 쓰던 자리에 모두 들어갑니다."));
        for (h, at) in self.gm.missing.clone() {
            ui.horizontal(|ui| {
                ui.label(at);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| if ui.button("다시 등록").clicked() { self.assets.pick(ui.ctx(), Purpose::Repair(h)); });
            });
        }
    }
}
