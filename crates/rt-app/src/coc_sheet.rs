//! 크툴루의 부름 7판 탐사자 시트와 JSON 가져오기 창.
use crate::{assets::Purpose, side::control_box, table::Table, theme::*};
use eframe::egui::*;
use rt_core::{coc::{self, Import}, sheet::{Field, Section, Sheet, Value, Weapon}, table::{ItemId, Player}};
use rt_net::proto::ClientMsg;
use std::time::Instant;

#[derive(Clone, Copy, Default, PartialEq)]
enum Page { #[default] Skills, Gear, Story }

/// 시트 창마다 따로 기억하는 것.
pub struct CocUi { page: Page, bonus: i32, find: String, loss: (String, String), skill: String }
impl Default for CocUi { fn default() -> Self { CocUi { page: Page::Skills, bonus: 0, find: String::new(), loss: ("0".into(), "1d6".into()), skill: String::new() } } }

#[derive(Default)]
pub struct Importing { pub text: String, seen: String, result: Option<Result<Import, String>> }

/// 시트를 그리는 동안 모은 변경.
struct Edits { id: ItemId, msgs: Vec<ClientMsg>, whole: bool, error: Option<String>, secret: bool }

fn at(s: &Sheet, label: &str) -> Option<(usize, usize)> { s.sections.iter().enumerate().find_map(|(a, x)| Some((a, x.fields.iter().position(|f| f.label == label)?))) }

impl Edits {
    fn put(&mut self, s: &Sheet, label: &str) {
        if let Some((a, b)) = at(s, label) { self.msgs.push(ClientMsg::EditField { sheet: self.id, section: a as u32, field: b as u32, value: s.sections[a].fields[b].value.clone() }); }
    }
    fn number(&mut self, ui: &mut Ui, s: &mut Sheet, label: &str, size: Vec2) {
        let Some(Value::Number(n)) = s.field_mut(label).map(|f| &mut f.value) else { return };
        if ui.add_sized(size, DragValue::new(n).range(-99..=999).speed(0.2)).changed() { self.put(s, label); }
    }
    fn text(&mut self, ui: &mut Ui, s: &mut Sheet, label: &str, rows: usize, width: f32) {
        let Some(Value::Text(t)) = s.field_mut(label).map(|f| &mut f.value) else { return };
        let e = if rows > 1 { TextEdit::multiline(t).desired_rows(rows) } else { TextEdit::singleline(t) };
        if ui.add(e.desired_width(width).min_size(vec2(width, 0.0)).char_limit(4000)).changed() { self.put(s, label); }
    }
    fn check(&mut self, s: &Sheet, label: &str, bonus: i32) {
        self.roll(label.into(), format!("{}<={}", if bonus == 0 { "cc".into() } else { format!("cc({bonus})") }, coc::number(s, label)));
    }
    fn roll(&mut self, label: String, expr: String) { self.msgs.push(ClientMsg::RollAs { sheet: self.id, label: label.chars().take(40).collect(), expr, secret: self.secret }); }
}

const LINE: Stroke = Stroke { width: 1.0, color: EDGE };

impl Table {
    pub fn coc_window(&mut self, ctx: &Context, i: usize, me: &Player) {
        let id = self.sheets[i].id;
        let mut s = self.sheets[i].clone();
        let mut view = self.docs.coc.remove(&id).unwrap_or_default();
        let mut e = Edits { id, msgs: vec![], whole: false, error: None, secret: self.chat.secret };
        let mut open = true;
        let mut tools = None;
        let speaking = self.chat.speaker == Some(id);
        let title = if s.name.trim().is_empty() { "이름 없음" } else { &s.name }.to_string();
        let tall = (ctx.screen_rect().height() - 180.0).clamp(420.0, 760.0);
        Window::new(title).id(Id::new(("sheet", id))).open(&mut open).default_size([700.0, tall]).min_width(640.0).default_pos([336.0, 58.0]).show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(muted("캐릭터 이름"));
                if ui.add(TextEdit::singleline(&mut s.name).font(bold(17.0)).char_limit(40).desired_width(190.0)).changed() { e.whole = true; }
                if ui.add(Button::new(if speaking { "이 캐릭터로 말하는 중" } else { "이 캐릭터로 말하기" }).selected(speaking)).clicked() { tools = Some(Tool::Speak); }
                ui.menu_button("더보기", |ui| {
                    for (t, n) in [(Tool::Layout, "칸 구성 고치기"), (Tool::Export, "JSON으로 내보내기"), (Tool::Copy, "복제")] { if ui.button(n).clicked() { tools = Some(t); ui.close_menu(); } }
                });
                if me.gm { ui.label(muted("주인")); if control_box(ui, &format!("owner{id}"), &mut s.control, &self.players) { e.whole = true; } }
            });
            ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                section(ui, "특성치");
                bonus_row(ui, &mut view, &mut e, &mut self.chat.secret);
                stats(ui, &mut s, &mut e, view.bonus);
                section(ui, "상태");
                status(ui, &mut s, &mut e, &mut view);
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    for (p, n) in [(Page::Skills, "기능"), (Page::Gear, "무기와 소지품"), (Page::Story, "인적사항과 배경")] {
                        if tile(ui, vec2(150.0, 32.0), n, "", view.page == p).clicked() { view.page = p; }
                    }
                });
                ui.add_space(6.0);
                match view.page {
                    Page::Skills => skills(ui, &mut s, &mut e, &mut view),
                    Page::Gear => gear(ui, &mut s, &mut e, &view),
                    Page::Story => {
                        person(ui, &mut s, &mut e);
                        ui.add_space(8.0);
                        let labels = labels(&s, "배경").unwrap_or_default();
                        Grid::new("story").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| for l in labels { ui.label(&l); e.text(ui, &mut s, &l, 2, 480.0); ui.end_row(); });
                    }
                }
            });
        });
        self.docs.coc.insert(id, view);
        if !open { self.docs.close_sheet(id); }
        if e.whole && s.check().is_ok() { e.msgs.push(ClientMsg::PutSheet(s.clone())); }
        if e.whole || e.msgs.iter().any(|m| matches!(m, ClientMsg::EditField { .. })) {
            self.docs.typed = Some((id, Instant::now()));
            self.sheets[i] = s.clone();
        }
        match tools {
            Some(Tool::Speak) => self.chat.speaker = (!speaking).then_some(id),
            Some(Tool::Layout) => self.docs.layout = Some(s),
            Some(Tool::Export) => self.assets.export(ctx, &s.name, "json", s.to_json()),
            Some(Tool::Copy) => { self.docs.expect_new = true; e.msgs.push(ClientMsg::PutSheet(Sheet { id: 0, name: format!("{} 사본", s.name).chars().take(40).collect(), ..s })); }
            None => {}
        }
        for m in e.msgs { self.send(m); }
        if let Some(x) = e.error { self.toast(x); }
    }

    /// 구글 시트나 코코포리아에서 만든 JSON을 붙여 넣는 창.
    pub fn import_window(&mut self, ctx: &Context) {
        let Some(mut im) = self.docs.importing.take() else { return };
        let (mut open, mut done) = (true, false);
        let mut note = None;
        Window::new("캐릭터 JSON 가져오기").open(&mut open).default_size([600.0, 620.0]).default_pos([425.0, 58.0]).show(ctx, |ui| {
            ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                if im.text.trim().is_empty() {
                title(ui, "구글 시트에서 JSON 만들기");
                for (n, t) in [
                    ("1", "내 시트를 구글 시트에서 엽니다. 받은 시트라면 먼저 '파일 > 사본 만들기'를 합니다."),
                    ("2", "위쪽 메뉴의 '확장 프로그램 > Apps Script'를 누릅니다."),
                    ("3", "아래 버튼으로 복사한 스크립트를, 편집기에 있던 내용을 모두 지우고 붙여 넣은 뒤 저장합니다."),
                    ("4", "구글 시트 탭을 새로고침하면 위쪽에 'RustTable' 메뉴가 생깁니다. 캐릭터 탭을 연 채 'RustTable > 캐릭터 JSON 만들기'를 누릅니다."),
                    ("5", "처음 한 번은 구글이 권한을 묻습니다. 본인 계정을 고르고 허용합니다. 이 스크립트는 그 문서만 읽습니다."),
                    ("6", "나온 글을 복사해서 아래 칸에 붙여 넣습니다."),
                ] {
                    ui.horizontal_top(|ui| { ui.add_sized([18.0, 18.0], Label::new(RichText::new(n).font(bold(14.0)).color(AMBER))); ui.add(Label::new(t).wrap()); });
                }
                ui.horizontal(|ui| {
                    if ui.add(primary("스크립트 복사")).clicked() { ui.output_mut(|o| o.copied_text = coc::apps_script()); note = Some("구글 시트용 스크립트를 복사했습니다"); }
                    if ui.add(Button::new("JSON 예시 복사").min_size(vec2(0.0, 36.0))).on_hover_text("손으로 적거나 다른 도구로 바꿀 때 참고하세요").clicked() { ui.output_mut(|o| o.copied_text = coc::EXAMPLE.into()); note = Some("JSON 예시를 복사했습니다"); }
                });
                ui.label(muted("값이 잘못 읽히면 시트에 'RustTable' 탭을 만들어 A열에 항목, B열에 값을 적으세요. 그 값을 먼저 씁니다."));
                }
                section(ui, "JSON 붙여 넣기");
                ui.label(muted("코코포리아 캐릭터 말의 클립보드 데이터와, 이 프로그램에서 내보낸 시트도 넣을 수 있습니다."));
                ScrollArea::vertical().id_salt("json").max_height(170.0).show(ui, |ui| ui.add(TextEdit::multiline(&mut im.text).code_editor().hint_text("{ \"이름\": … }").desired_rows(8).desired_width(f32::INFINITY)));
                ui.horizontal(|ui| {
                    if ui.button("파일 열기").clicked() { self.assets.pick(ui.ctx(), Purpose::Sheet); }
                    if !im.text.is_empty() && ui.button("비우기").on_hover_text("비우면 만드는 방법이 다시 나옵니다").clicked() { im.text.clear(); }
                });
                if im.text != im.seen { im.seen = im.text.clone(); im.result = (!im.text.trim().is_empty()).then(|| coc::import(&im.text)); }
                match &im.result {
                    None => {}
                    Some(Err(e)) => { ui.add(Label::new(RichText::new(e).color(RED_TEXT)).wrap()); }
                    Some(Ok(r)) => {
                        ui.separator();
                        ui.label(heading(format!("{} · {}개 항목을 읽었습니다", r.sheet.name, r.read)));
                        let v = |l: &str| r.sheet.field(l).map(|f| match &f.value { Value::Number(n) => n.to_string(), Value::Pool(a, b) => format!("{a}/{b}"), Value::Text(t) => t.clone(), Value::Check(c) => c.to_string() });
                        let line = |l: &[&str]| l.iter().filter_map(|l| Some(format!("{l} {}", v(l)?))).collect::<Vec<_>>().join("   ");
                        ui.label(line(&coc::STATS.map(|s| s.0)));
                        ui.label(line(&["체력", "이성", "마력", "행운", "이동력", "피해 보너스", "체격"]));
                        if !r.skipped.is_empty() { ui.add(Label::new(muted(format!("넣을 곳을 몰라 건너뛴 항목: {}", r.skipped.join(", ")))).wrap()); }
                        if ui.add(primary("이 캐릭터로 시트 만들기")).clicked() {
                            self.docs.expect_new = true;
                            self.send(ClientMsg::PutSheet(Sheet { id: 0, ..r.sheet.clone() }));
                            done = true;
                        }
                    }
                }
            });
        });
        if let Some(n) = note { self.toast(n.into()); }
        if open && !done { self.docs.importing = Some(im); }
    }
}

enum Tool { Speak, Layout, Export, Copy }

fn labels(s: &Sheet, title: &str) -> Option<Vec<String>> { Some(s.sections.iter().find(|x| x.title == title)?.fields.iter().map(|f| f.label.clone()).collect()) }

fn person(ui: &mut Ui, s: &mut Sheet, e: &mut Edits) {
    let Some(l) = labels(s, "인적사항") else { return };
    ui.add_space(4.0);
    Grid::new("person").num_columns(6).spacing([8.0, 6.0]).show(ui, |ui| for (i, l) in l.iter().enumerate() {
        ui.label(muted(l));
        e.text(ui, s, l, 1, 140.0);
        if i % 3 == 2 { ui.end_row(); }
    });
}

fn bonus_row(ui: &mut Ui, view: &mut CocUi, e: &mut Edits, secret: &mut bool) {
    ui.horizontal(|ui| {
        ui.label(muted("이름을 누르면 굴립니다"));
        ui.add_space(6.0);
        ui.spacing_mut().item_spacing.x = 3.0;
        for (b, n) in [(-2, "페널티 2"), (-1, "페널티 1"), (0, "보통"), (1, "보너스 1"), (2, "보너스 2")] { ui.selectable_value(&mut view.bonus, b, n); }
        ui.add_space(8.0);
        ui.checkbox(secret, "비밀");
        e.secret = *secret;
    });
}

fn stats(ui: &mut Ui, s: &mut Sheet, e: &mut Edits, bonus: i32) {
    let w = ((ui.available_width() - 3.0 * 6.0) / 4.0).floor();
    for row in coc::STATS.chunks(4) {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            for (l, en) in row {
                Frame::none().fill(INK).stroke(LINE).inner_margin(6.0).show(ui, |ui| {
                    ui.set_width(w - 14.0);
                    ui.horizontal(|ui| {
                        if ui.add_sized([72.0, 34.0], Button::new(RichText::new(format!("{l} {en}")).font(bold(13.0)))).clicked() { e.check(s, l, bonus); }
                        e.number(ui, s, l, vec2(40.0, 34.0));
                        let n = coc::number(s, l);
                        ui.label(muted(format!("{}\n{}", n / 2, n / 5))).on_hover_text("절반(어려움)과 5분의 1(극단)");
                    });
                });
            }
        });
    }
}

fn status(ui: &mut Ui, s: &mut Sheet, e: &mut Edits, view: &mut CocUi) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let w = ((ui.available_width() - 2.0 * 6.0) / 3.0).floor();
        for (l, c) in [("체력", RED), ("이성", Color32::from_rgb(0x7d, 0x6b, 0xb8)), ("마력", Color32::from_rgb(0x3e, 0x7c, 0xb1))] {
            let Some(Value::Pool(n, max)) = s.field_mut(l).map(|f| &mut f.value) else { continue };
            let old = (*n, *max);
            Frame::none().fill(INK).stroke(LINE).inner_margin(6.0).show(ui, |ui| {
                ui.set_width(w - 14.0);
                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        ui.label(RichText::new(l).font(bold(14.0)));
                        if ui.add_sized([24.0, 26.0], Button::new("−")).clicked() { *n -= 1; }
                        ui.add_sized([38.0, 26.0], DragValue::new(n).range(-99..=999).speed(0.1));
                        if ui.add_sized([24.0, 26.0], Button::new("+")).clicked() { *n = (*n + 1).min((*max).max(*n)); }
                        ui.label(muted("/"));
                        ui.add_sized([34.0, 26.0], DragValue::new(max).range(0..=999).speed(0.1));
                    });
                    let (r, _) = ui.allocate_exact_size(vec2(w - 14.0, 6.0), Sense::hover());
                    ui.painter().rect_filled(r, 0.0, PANEL);
                    ui.painter().rect_filled(Rect::from_min_size(r.min, vec2(r.width() * (*n as f32 / (*max).max(1) as f32).clamp(0.0, 1.0), r.height())), 0.0, c);
                });
            });
            if old != (*n, *max) { e.put(s, l); }
        }
    });
    ui.horizontal(|ui| {
        if ui.button(RichText::new("행운").font(bold(13.5))).on_hover_text("행운 판정").clicked() { e.check(s, "행운", view.bonus); }
        e.number(ui, s, "행운", vec2(40.0, 26.0));
        ui.add_space(6.0);
        ui.label(muted("이동력"));
        e.number(ui, s, "이동력", vec2(34.0, 26.0));
        ui.label(muted("피해 보너스"));
        e.text(ui, s, "피해 보너스", 1, 52.0);
        ui.label(muted("체격"));
        e.number(ui, s, "체격", vec2(34.0, 26.0));
        if ui.button("특성치로 다시 계산").on_hover_text("체력, 마력, 이성의 최댓값과 이동력, 피해 보너스, 체격, 회피, 모국어를 규칙대로 채웁니다.\n깎인 체력과 이성, 이미 올린 기능은 그대로 둡니다.").clicked() { coc::recalculate(s); e.whole = true; }
    });
    ui.horizontal(|ui| {
        ui.label(muted("이성을 잃는 양  성공"));
        ui.add(TextEdit::singleline(&mut view.loss.0).desired_width(48.0).char_limit(20));
        ui.label(muted("실패"));
        ui.add(TextEdit::singleline(&mut view.loss.1).desired_width(56.0).char_limit(20));
        if ui.button(RichText::new("이성 판정").font(bold(13.5))).on_hover_text("굴린 결과만큼 이성이 바로 줄어듭니다. 대실패하면 가장 많은 양을 잃습니다.").clicked() {
            let or0 = |t: &str| if t.trim().is_empty() { "0".to_string() } else { t.trim().to_string() };
            e.msgs.push(ClientMsg::Sanity { sheet: e.id, bonus: view.bonus, pass: or0(&view.loss.0), fail: or0(&view.loss.1), secret: e.secret });
        }
    });
}

fn skills(ui: &mut Ui, s: &mut Sheet, e: &mut Edits, view: &mut CocUi) {
    let Some(a) = s.sections.iter().position(|x| x.title == "기능") else { return };
    let marked = s.sections[a].fields.iter().filter(|f| f.mark).count();
    ui.horizontal(|ui| {
        ui.add(TextEdit::singleline(&mut view.find).hint_text("기능 찾기").desired_width(130.0));
        if ui.add_enabled(marked > 0, Button::new(format!("성장 판정 ({marked}개)"))).on_hover_text("체크한 기능을 한꺼번에 성장 판정합니다. 성공한 기능은 1d10만큼 오르고 체크는 지워집니다.").clicked() { e.msgs.push(ClientMsg::Grow(e.id)); }
        ui.add_space(8.0);
        ui.add(TextEdit::singleline(&mut view.skill).hint_text("새 기능 이름").char_limit(40).desired_width(130.0));
        let name = view.skill.trim().to_string();
        if ui.add_enabled(!name.is_empty(), Button::new("기능 추가")).clicked() {
            if name.contains(['{', '}']) || s.field(&name).is_some() { e.error = Some("이미 있거나 쓸 수 없는 이름입니다".into()); } else {
                s.sections[a].fields.push(Field::new(&name, Value::Number(1), &format!("cc<={{{name}}}")));
                view.skill.clear();
                e.whole = true;
            }
        }
    });
    ui.label(muted("왼쪽 네모는 성장 표시입니다. 판정에 성공한 기능에 체크해 두세요."));
    let find = view.find.trim().to_lowercase();
    let list: Vec<usize> = (0..s.sections[a].fields.len()).filter(|b| s.sections[a].fields[*b].label.to_lowercase().contains(&find)).collect();
    // 세로로 읽어 내려가도록 세 단으로 나눈다.
    let rows = list.len().div_ceil(3).max(1);
    ui.columns(3, |cols| for (k, b) in list.iter().enumerate() {
        let ui = &mut cols[k / rows];
        let label = s.sections[a].fields[*b].label.clone();
        ui.push_id(*b, |ui| ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            ui.set_height(26.0);
            let f = &mut s.sections[a].fields[*b];
            if ui.add_enabled(coc::can_grow(&label), Checkbox::without_text(&mut f.mark)).changed() { e.whole = true; }
            let n = coc::number(s, &label);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_sized([36.0, 20.0], Label::new(muted(format!("{}/{}", n / 2, n / 5))));
                e.number(ui, s, &label, vec2(34.0, 24.0));
                let w = ui.available_width();
                if ui.add_sized([w, 24.0], Button::new(&label).truncate()).on_hover_text(format!("{label} 판정")).clicked() { e.check(s, &label, view.bonus); }
            });
        }));
    });
}

fn gear(ui: &mut Ui, s: &mut Sheet, e: &mut Edits, view: &CocUi) {
    title(ui, "무기");
    let names = labels(s, "기능").unwrap_or_default();
    let whole = s.clone();
    let mut remove = None;
    Grid::new("weapons").num_columns(9).spacing([5.0, 6.0]).show(ui, |ui| {
        for h in ["", "이름", "기능", "피해", "", "사거리", "횟수", "장탄", "고장"] { ui.label(muted(h)); }
        ui.end_row();
        for (i, w) in s.weapons.iter_mut().enumerate() {
            if ui.button("명중").clicked() {
                if whole.field(&w.skill).is_some() { e.roll(format!("{} ({})", w.name, w.skill), format!("{}<={}", if view.bonus == 0 { "cc".into() } else { format!("cc({})", view.bonus) }, coc::number(&whole, &w.skill))); } else { e.error = Some("명중에 쓸 기능을 먼저 골라 주세요".into()); }
            }
            let mut edit = |ui: &mut Ui, t: &mut String, width| if ui.add(TextEdit::singleline(t).desired_width(width).min_size(vec2(width, 0.0)).char_limit(60)).changed() { e.whole = true; };
            edit(ui, &mut w.name, 105.0);
            ComboBox::from_id_salt(("skill", i)).width(118.0).selected_text(&w.skill).truncate().show_ui(ui, |ui| for n in &names { if ui.selectable_label(w.skill == *n, n).clicked() { w.skill = n.clone(); e.whole = true; } });
            let mut edit = |ui: &mut Ui, t: &mut String, width| if ui.add(TextEdit::singleline(t).desired_width(width).min_size(vec2(width, 0.0)).char_limit(60)).changed() { e.whole = true; };
            edit(ui, &mut w.damage, 72.0);
            if ui.button("피해").on_hover_text(coc::damage(&whole, w)).clicked() { e.roll(format!("{} 피해", w.name), coc::damage(&whole, w)); }
            let mut edit = |ui: &mut Ui, t: &mut String, width| if ui.add(TextEdit::singleline(t).desired_width(width).min_size(vec2(width, 0.0)).char_limit(60)).changed() { e.whole = true; };
            for t in [&mut w.range, &mut w.uses, &mut w.ammo, &mut w.malfunction] { edit(ui, t, 42.0); }
            if ui.small_button("×").on_hover_text("무기 빼기").clicked() { remove = Some(i); }
            ui.end_row();
        }
    });
    if let Some(i) = remove { s.weapons.remove(i); e.whole = true; }
    ui.horizontal(|ui| {
        if ui.button("무기 추가").clicked() { s.weapons.push(Weapon { name: "새 무기".into(), damage: "1d6".into(), ..Default::default() }); e.whole = true; }
        ui.label(muted("피해에 DB라고 쓰면 피해 보너스가 들어갑니다. 예: 1d8+DB"));
    });
    section(ui, "소지품");
    let list: Vec<String> = s.sections.iter().filter(|x| x.title == "소지품").flat_map(|x: &Section| &x.fields).map(|f| f.label.clone()).collect();
    Grid::new("goods").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| for l in list { ui.label(&l); let rows = if l == "소지품" || l == "메모" { 4 } else { 1 }; e.text(ui, s, &l, rows, 480.0); ui.end_row(); });
}
