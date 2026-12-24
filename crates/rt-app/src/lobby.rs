//! 시작 화면: 방 열기와 참가하기.
use crate::{assets::file_name, dice3d, table::{Hosting, Prefs, Table}, theme::*};
use eframe::egui::{self, *};
use rt_net::{client::{Client, Login}, proto::{clean_name, DEFAULT_PORT}, server::{Host, HostConfig}};
use std::path::PathBuf;

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Lobby {
    pub name: String,
    pub room: String,
    pub port: u16,
    pub max_players: usize,
    pub local_only: bool,
    pub addr: String,
    pub invite: bool,
    pub prefs: Prefs,
    /// 이어서 할 캠페인. 없으면 새로 만든다.
    #[serde(skip)]
    file: Option<PathBuf>,
    #[serde(skip)]
    files: Option<Vec<PathBuf>>,
    #[serde(skip)]
    picking: Option<std::sync::mpsc::Receiver<Option<PathBuf>>>,
    #[serde(skip)]
    joining: Option<bool>,
    /// 새 버전 확인. 앱을 켤 때 한 번만 하고, 실패하면 조용히 넘어간다.
    #[serde(skip)]
    checking: Option<std::sync::mpsc::Receiver<String>>,
    #[serde(skip)]
    newer: Option<String>,
    // 비밀번호는 디스크에 남기지 않는다.
    #[serde(skip)]
    pub host_password: String,
    #[serde(skip)]
    pub join_password: String,
    #[serde(skip)]
    pub error: Option<String>,
}

impl Default for Lobby {
    fn default() -> Self {
        Lobby {
            name: String::new(), room: "새 모험".into(), port: DEFAULT_PORT, max_players: 6, local_only: false,
            addr: String::new(), invite: true, prefs: Prefs::default(), file: None, files: None, picking: None, joining: None, checking: None, newer: None, host_password: String::new(), join_password: String::new(), error: None,
        }
    }
}

pub enum Start {
    Host(HostConfig, String, Prefs),
    Join(Login, Prefs),
}

impl Start {
    pub fn open(self, ctx: &egui::Context) -> Result<Table, String> {
        let (host, login, prefs) = match self {
            Start::Host(cfg, name, prefs) => {
                let (local_only, file) = (cfg.local_only, cfg.file.clone());
                let h = Host::start(cfg)?;
                let l = Login { addr: format!("127.0.0.1:{}", h.port), name, password: String::new(), gm_key: Some(h.gm_key.clone()) };
                (Some(Hosting { host: h, local_only, file }), l, prefs)
            }
            Start::Join(l, prefs) => (None, l, prefs),
        };
        let c = ctx.clone();
        let client = Client::connect(login.clone(), move || c.request_repaint())?;
        Ok(Table::new(client, host, login, prefs))
    }
}

impl Lobby {
    pub fn update(&mut self, ctx: &egui::Context) -> Option<Start> {
        if let Some(Ok(v)) = self.checking.as_ref().map(|r| r.try_recv()) { self.newer = Some(v); }
        let mut start = None;
        TopBottomPanel::top("lobby_top").frame(Frame::none().fill(INK)).show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.set_height(56.0);
                let (r, _) = ui.allocate_exact_size(vec2(210.0, 56.0), Sense::hover());
                ui.painter().add(Shape::convex_polygon(vec![r.left_top(), r.right_top(), r.right_bottom() - vec2(26.0, 0.0), r.left_bottom()], AMBER, Stroke::NONE));
                ui.painter().text(r.left_center() + vec2(18.0, 0.0), Align2::LEFT_CENTER, "RustTable", bold(26.0), INK);
                let l = ui.label(muted("내 이름"));
                ui.add(TextEdit::singleline(&mut self.name).hint_text("채팅에 보일 이름").desired_width(220.0).margin(Margin::symmetric(8.0, 7.0))).labelled_by(l.id);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add_space(12.0);
                    cell(ui, "버전", env!("CARGO_PKG_VERSION"));
                    cell(ui, "캠페인", &self.campaigns().len().to_string());
                    if let (Some(v), Some((_, repo))) = (&self.newer, release_source()) {
                        let page = format!("https://github.com/{repo}/releases/latest");
                        if ui.add(primary(&format!("새 버전 {v} 나옴"))).on_hover_text(format!("내려받기 페이지를 엽니다. 받은 파일로 직접 바꿔 주세요.\n{page}")).clicked() { ui.ctx().open_url(OpenUrl::new_tab(page)); }
                    }
                });
            });
        });
        CentralPanel::default().frame(Frame::none().fill(FIELD)).show(ctx, |ui| {
            let full = ui.max_rect();
            backdrop(ui, full);
            let joining = self.joining.unwrap_or(!self.addr.is_empty());
            // 오른쪽에는 큰 메뉴 타일, 그 왼쪽에는 고른 메뉴의 내용을 둔다.
            let menu = Rect::from_min_max(pos2(full.max.x - 312.0, full.min.y + 28.0), full.max - vec2(24.0, 24.0));
            ui.allocate_new_ui(UiBuilder::new().max_rect(menu), |ui| {
                ui.spacing_mut().item_spacing.y = 12.0;
                let (w, h) = (ui.available_width(), (ui.available_height() - 24.0).min(600.0));
                if tile(ui, vec2(w, h * 0.36), "방 만들기", "HOST  ·  내가 GM이 됩니다", !joining && self.file.is_none()).clicked() { (self.joining, self.file) = (Some(false), None); }
                let last = self.campaigns().first().cloned();
                let caption = last.as_ref().map_or("저장된 캠페인이 없습니다".into(), |p| format!("CONTINUE  ·  {}", stem(p)));
                ui.add_enabled_ui(last.is_some(), |ui| {
                    if tile(ui, vec2(w, h * 0.28), "이어하기", &caption, !joining && self.file.is_some()).clicked() { (self.joining, self.file) = (Some(false), last); }
                });
                if tile(ui, vec2(w, h * 0.36), "참가", "JOIN  ·  초대 코드나 주소로 들어갑니다", joining).clicked() { self.joining = Some(true); }
            });
            let left = (menu.min.x - 24.0 - 380.0).max(full.min.x + 24.0);
            let form = Rect::from_min_max(pos2(left, menu.min.y), pos2(menu.min.x - 24.0, menu.max.y));
            ui.allocate_new_ui(UiBuilder::new().max_rect(form), |ui| {
                ScrollArea::vertical().show(ui, |ui| {
                    Frame::none().fill(PANEL.gamma_multiply(0.97)).stroke(Stroke::new(1.0_f32, EDGE)).inner_margin(20.0).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        if let Some(e) = &self.error {
                            Frame::none().fill(INK).stroke(Stroke::new(1.0_f32, RED)).inner_margin(10.0).show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.label(RichText::new(e).color(RED_TEXT));
                            });
                            ui.add_space(6.0);
                        }
                        if joining { self.join_form(ui, &mut start) } else { self.host_form(ui, &mut start) }
                    });
                });
            });
        });
        start
    }

    pub fn look_for_update(&mut self, ctx: &egui::Context) {
        let Some((api, repo)) = release_source() else { return };
        let (tx, rx) = std::sync::mpsc::channel();
        self.checking = Some(rx);
        let ctx = ctx.clone();
        std::thread::spawn(move || if let Ok(Some(v)) = rt_net::update::check(&api, &repo, env!("CARGO_PKG_VERSION")) {
            let _ = tx.send(v);
            ctx.request_repaint();
        });
    }

    fn host_form(&mut self, ui: &mut Ui, start: &mut Option<Start>) {
        ui.heading("방 설정");
        ui.add_space(8.0);
        self.campaign_box(ui);
        if self.file.is_none() { field(ui, "캠페인 이름", &mut self.room, "", false); }
        field(ui, "비밀번호", &mut self.host_password, "비워 두면 누구나 들어옵니다", true);
        ui.horizontal(|ui| {
            ui.label(muted("최대 인원"));
            ui.add(DragValue::new(&mut self.max_players).range(1..=32).suffix("명"));
            ui.add_space(8.0);
            ui.label(muted("포트"));
            ui.add(DragValue::new(&mut self.port).range(1024..=65535).custom_formatter(|n, _| format!("{n:.0}")));
        });
        ui.checkbox(&mut self.local_only, "혼자 준비 (외부 접속 막기)");
        ui.add_enabled(!self.local_only, Checkbox::new(&mut self.invite, "초대 코드 만들기 (인터넷 너머에서 접속)"))
            .on_hover_text("포트포워딩 없이 접속할 수 있게 Iroh의 공개 릴레이 서버를 이용합니다.\n내용은 끝에서 끝까지 암호화됩니다.");
        ui.add_space(10.0);
        if ui.add_sized([ui.available_width(), 46.0], primary("방 열기")).clicked() { self.host(start); }
    }

    fn join_form(&mut self, ui: &mut Ui, start: &mut Option<Start>) {
        ui.heading("접속 정보");
        ui.add_space(8.0);
        let a = field(ui, "주소 또는 초대 코드", &mut self.addr, "예: 192.168.0.5:7777", false);
        let p = field(ui, "비밀번호", &mut self.join_password, "없으면 비워 두세요", true);
        ui.add_space(10.0);
        // 주소를 치는 동안 화면이 다른 메뉴로 넘어가지 않게 고정한다.
        if a.changed() { self.joining = Some(true); }
        let enter = (a.lost_focus() || p.lost_focus()) && ui.input(|i| i.key_pressed(Key::Enter));
        if ui.add_sized([ui.available_width(), 46.0], primary("참가하기")).clicked() || enter { self.join(start); }
    }

    /// 저장된 캠페인. 최근에 쓴 것이 먼저다.
    fn campaigns(&mut self) -> &Vec<PathBuf> {
        self.files.get_or_insert_with(|| {
            let list = folder().and_then(|d| std::fs::read_dir(d).ok()).into_iter().flatten().flatten().map(|f| f.path()).filter(|p| p.extension().is_some_and(|e| e == "rtable"));
            let mut v: Vec<_> = list.map(|p| (std::fs::metadata(&p).and_then(|m| m.modified()).ok(), p)).collect();
            v.sort_by(|a, b| b.0.cmp(&a.0));
            v.into_iter().map(|x| x.1).collect()
        })
    }

    /// 방에서 돌아왔을 때 캠페인 목록을 새로 읽게 한다.
    pub fn refresh(&mut self) { self.files = None; }

    fn campaign_box(&mut self, ui: &mut Ui) {
        if let Some(Ok(p)) = self.picking.as_ref().map(|r| r.try_recv()) {
            self.picking = None;
            if p.is_some() { self.file = p; }
        }
        let files = self.campaigns().clone();
        ui.label(muted("캠페인"));
        ui.horizontal(|ui| {
            ComboBox::from_id_salt("campaign").width(ui.available_width() - 90.0).selected_text(self.file.as_ref().map_or("새로 만들기".into(), stem)).show_ui(ui, |ui| {
                ui.selectable_value(&mut self.file, None, "새로 만들기");
                for f in files.iter() { ui.selectable_value(&mut self.file, Some(f.clone()), stem(f)); }
            });
            if ui.button("파일 열기").clicked() {
                let (tx, rx) = std::sync::mpsc::channel();
                self.picking = Some(rx);
                let dialog = rfd::FileDialog::new().add_filter("RustTable 캠페인", &["rtable"]);
                #[cfg(target_os = "macos")]
                let _ = tx.send(dialog.pick_file());
                #[cfg(not(target_os = "macos"))]
                {
                    let ctx = ui.ctx().clone();
                    std::thread::spawn(move || { let _ = tx.send(dialog.pick_file()); ctx.request_repaint(); });
                }
            }
        });
        ui.add_space(6.0);
    }

    fn checked_name(&mut self) -> Option<String> {
        clean_name(&self.name).map_err(|e| self.error = Some(e)).ok()
    }

    pub fn host(&mut self, start: &mut Option<Start>) {
        let Some(name) = self.checked_name() else { return };
        let room = clean_name(&self.room).unwrap_or_else(|_| "새 모험".into());
        let file = self.file.clone().or_else(|| folder().map(|d| fresh(&d, &room)));
        *start = Some(Start::Host(
            HostConfig { room, port: self.port, password: self.host_password.clone(), max_players: self.max_players, local_only: self.local_only, file, invite: self.invite },
            name,
            self.prefs,
        ));
    }

    pub fn join(&mut self, start: &mut Option<Start>) {
        let Some(name) = self.checked_name() else { return };
        if self.addr.trim().is_empty() {
            self.error = Some("접속할 주소를 입력하세요".into());
            return;
        }
        *start = Some(Start::Join(Login { addr: self.addr.clone(), name, password: self.join_password.clone(), gm_key: None }, self.prefs));
    }
}

/// (API 주소, 저장소). 자동 검증은 가짜 서버를 쓴다.
fn release_source() -> Option<(String, String)> {
    #[cfg(feature = "harness")]
    return std::env::var("RUSTTABLE_API").ok().map(|a| (a, "example/RustTable".into()));
    #[cfg(not(feature = "harness"))]
    rt_net::update::REPO.map(|r| ("https://api.github.com".into(), r.into()))
}

fn stem(p: &PathBuf) -> String { p.file_stem().unwrap_or_default().to_string_lossy().into_owned() }

/// 작전 지도 같은 배경과 도는 이십면체.
fn backdrop(ui: &Ui, r: Rect) {
    let p = ui.painter();
    let line = Stroke::new(1.0_f32, Color32::from_white_alpha(7));
    for i in 0..=(r.width() / 48.0) as i32 { p.vline(r.min.x + i as f32 * 48.0, r.y_range(), line); }
    for i in 0..=(r.height() / 48.0) as i32 { p.hline(r.x_range(), r.min.y + i as f32 * 48.0, line); }
    let x = r.max.x - 420.0;
    p.add(Shape::convex_polygon(vec![pos2(x, r.min.y), r.right_top(), r.right_bottom(), pos2(x - 190.0, r.max.y)], Color32::from_black_alpha(70), Stroke::NONE));
    hatch(p, Rect::from_min_max(pos2(r.min.x, r.max.y - 12.0), r.max), AMBER.gamma_multiply(0.55));
    let free = r.width() - 740.0;
    if free > 160.0 {
        let c = pos2(r.min.x + free / 2.0, r.center().y - 10.0);
        let radius = (free * 0.4).min(r.height() * 0.36);
        for k in [1.12, 1.2] { p.circle_stroke(c, radius * k, Stroke::new(1.0_f32, AMBER.gamma_multiply(0.25))); }
        dice3d::emblem(p, c, radius, ui.input(|i| i.time) as f32);
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(33));
    }
}

/// 캠페인을 모아 두는 폴더. 자동 검증은 사용자의 폴더를 건드리지 않는다.
fn folder() -> Option<PathBuf> {
    #[cfg(feature = "harness")]
    return std::env::var_os("RUSTTABLE_DIR").map(PathBuf::from);
    #[cfg(not(feature = "harness"))]
    dirs::document_dir().map(|d| d.join("RustTable"))
}

/// 이미 있는 캠페인을 덮어쓰지 않을 파일 이름.
fn fresh(dir: &std::path::Path, name: &str) -> PathBuf {
    let base = file_name(name);
    std::iter::once(base.clone()).chain((2..).map(|i| format!("{base} {i}"))).map(|n| dir.join(format!("{n}.rtable"))).find(|p| !p.exists()).unwrap()
}
