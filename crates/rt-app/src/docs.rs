//! 떠 있는 창: 캐릭터 시트, 시트 양식 편집, 핸드아웃.
use crate::{assets::{Img, Purpose}, coc_sheet::{CocUi, Importing}, side::control_box, table::Table, theme::*};
use eframe::egui::*;
use rt_core::{campaign::Handout, sheet::{Field, Section, Sheet, System, Value}, table::{AssetHash, ItemId, Player}};
use rt_net::proto::ClientMsg;
use std::{collections::{BTreeMap, BTreeSet, HashMap}, time::{Duration, Instant}};

#[derive(Default)]
pub struct Docs {
    pub handouts: BTreeMap<ItemId, Handout>,
    open_handouts: BTreeSet<ItemId>,
    open_sheets: BTreeSet<ItemId>,
    /// GM이 고치고 있는 핸드아웃.
    draft: Option<Handout>,
    /// 양식을 고치고 있는 시트.
    pub layout: Option<Sheet>,
    /// 이름을 고치고 있는 핸드아웃.
    rename: Option<(ItemId, String)>,
    pub coc: HashMap<ItemId, CocUi>,
    pub importing: Option<Importing>,
    pub typed: Option<(ItemId, Instant)>,
    /// 입력 중에 도착해 나중에 적용할 시트.
    pub later: HashMap<ItemId, Sheet>,
    /// 방금 만든 시트가 도착하면 바로 연다.
    pub expect_new: bool,
}

impl Docs {
    /// 지금 치고 있는 글자를 늦게 온 응답이 되돌리지 않게 한다.
    pub fn typing_in(&self, id: ItemId) -> bool { self.typed.is_some_and(|(i, t)| i == id && t.elapsed() < Duration::from_millis(1200)) }
    pub fn is_open(&self, id: ItemId) -> bool { self.open_sheets.contains(&id) }
    pub fn open_sheet(&mut self, id: ItemId) { self.open_sheets.insert(id); }
    pub fn close_sheet(&mut self, id: ItemId) { self.open_sheets.remove(&id); }
    pub fn toggle_sheet(&mut self, id: ItemId) { if !self.open_sheets.remove(&id) { self.open_sheets.insert(id); } }
    /// 열려 있는 핸드아웃에 필요한 그림들.
    pub fn images(&self) -> impl Iterator<Item = AssetHash> + '_ {
        self.open_handouts.iter().filter_map(|i| self.handouts.get(i)?.image).chain(self.draft.iter().filter_map(|d| d.image))
    }
    pub fn set_image(&mut self, h: AssetHash) { if let Some(d) = &mut self.draft { d.image = Some(h); } }
    pub fn receive(&mut self, h: Handout, popup: bool, gm: bool) {
        if popup { self.open_handouts.insert(h.id); }
        // 새로 저장한 초안에 번호를 붙여, 다시 저장할 때 또 생기지 않게 한다.
        if let Some(d) = self.draft.as_mut().filter(|d| gm && d.id == 0 && d.title == h.title) { d.id = h.id; }
        self.handouts.insert(h.id, h);
    }
}

fn picture(ui: &mut Ui, img: Option<&Img>) {
    match img {
        Some(Img::Ready(t)) => {
            let s = t.size_vec2();
            let k = (ui.available_width() / s.x).min(420.0 / s.y).min(1.0);
            ui.image((t.id(), s * k));
        }
        Some(Img::Failed) => { ui.label(muted("그림을 읽을 수 없습니다")); }
        _ => { ui.spinner(); }
    }
}

impl Table {
    pub fn docs_tab(&mut self, ui: &mut Ui, me: &Player) {
        if me.gm && ui.button("새 핸드아웃").clicked() {
            self.docs.draft = Some(Handout { id: 0, title: "새 핸드아웃".into(), text: String::new(), image: None, shared: false, to: Default::default(), notes: Default::default() });
        }
        if self.docs.handouts.is_empty() { ui.label(muted(if me.gm { "편지, 지도, 단서를 만들어 플레이어에게 보여 주세요." } else { "GM이 보여 준 자료가 여기에 모입니다." })); }
        if me.gm && !self.docs.handouts.is_empty() { ui.label(muted("초록색 이름이 그 내용을 아는 사람입니다. 이름을 누르면 공개하거나 거둡니다.")); }
        let mut put = vec![];
        for h in self.docs.handouts.values() {
            Frame::none().fill(INK).stroke(Stroke::new(1.0_f32, EDGE)).inner_margin(8.0).show(ui, |ui| {
                ui.set_width(ui.available_width());
                if ui.add(SelectableLabel::new(self.docs.open_handouts.contains(&h.id), RichText::new(&h.title).font(bold(14.5)))).clicked() && !self.docs.open_handouts.remove(&h.id) { self.docs.open_handouts.insert(h.id); }
                if me.gm {
                    let mut n = h.clone();
                    if audience(ui, &mut n, &self.players, &self.gm.roster) { put.push(n); }
                } else { ui.label(muted(if h.shared { "모두에게 공개된 자료" } else { "내게 따로 공개된 자료" })); }
            });
        }
        for h in put { self.put_handout(h); }
    }

    fn put_handout(&mut self, h: Handout) {
        self.docs.handouts.insert(h.id, h.clone());
        self.send(ClientMsg::PutHandout(h));
    }

    pub fn show_docs(&mut self, ctx: &Context, me: &Player) {
        let ready: Vec<_> = self.docs.later.keys().copied().filter(|i| !self.docs.typing_in(*i)).collect();
        for id in ready {
            let s = self.docs.later.remove(&id).unwrap();
            if let Some(x) = self.sheets.iter_mut().find(|x| x.id == id) { *x = s; }
        }
        if !self.docs.later.is_empty() { ctx.request_repaint_after(Duration::from_millis(300)); }
        for id in self.docs.open_sheets.clone() { self.sheet_window(ctx, id, me); }
        for id in self.docs.open_handouts.clone() { self.handout_window(ctx, id, me); }
        self.handout_editor(ctx);
        self.layout_editor(ctx, me);
        self.import_window(ctx);
    }

    fn sheet_window(&mut self, ctx: &Context, id: ItemId, me: &Player) {
        let Some(i) = self.sheets.iter().position(|s| s.id == id) else { return };
        if self.sheets[i].system == System::Coc7 { return self.coc_window(ctx, i, me); }
        let mut open = true;
        let mut msgs = vec![];
        let mut error = None;
        let s = &mut self.sheets[i];
        Window::new(&s.name).id(Id::new(("sheet", id))).open(&mut open).default_size([390.0, 560.0]).default_pos([440.0, 90.0]).vscroll(true).show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(muted("캐릭터 이름"));
                if ui.add(TextEdit::singleline(&mut s.name).char_limit(40).desired_width(170.0)).changed() && !s.name.trim().is_empty() {
                    self.docs.typed = Some((id, Instant::now()));
                    msgs.push(ClientMsg::PutSheet(s.clone()));
                }
                let on = self.chat.speaker == Some(id);
                if ui.add(Button::new("이 캐릭터로 말하기").selected(on)).clicked() { self.chat.speaker = (!on).then_some(id); }
            });
            let values = s.clone();
            ui.horizontal(|ui| {
                if ui.button("양식 고치기").clicked() { self.docs.layout = Some(values.clone()); }
                if ui.button("내보내기").clicked() { self.assets.export(ctx, &values.name, "json", values.to_json()); }
                if ui.button("복제").clicked() { self.docs.expect_new = true; msgs.push(ClientMsg::PutSheet(Sheet { id: 0, name: format!("{} 사본", values.name).chars().take(40).collect(), ..values.clone() })); }
            });
            ui.separator();
            for (a, sec) in s.sections.iter_mut().enumerate() {
                title(ui, &sec.title);
                Grid::new((id, a)).num_columns(3).min_col_width(70.0).spacing([10.0, 6.0]).show(ui, |ui| {
                    for (b, f) in sec.fields.iter_mut().enumerate() {
                        ui.label(&f.label);
                        let old = f.value.clone();
                        ui.horizontal(|ui| match &mut f.value {
                            Value::Number(n) => { ui.add(DragValue::new(n).range(-1_000_000..=1_000_000).speed(0.1)); }
                            Value::Pool(n, max) => {
                                ui.add(DragValue::new(n).range(-1_000_000..=1_000_000).speed(0.1));
                                ui.label(muted("/"));
                                ui.add(DragValue::new(max).range(0..=1_000_000).speed(0.1));
                                let (r, _) = ui.allocate_exact_size(vec2(80.0, 10.0), Sense::hover());
                                ui.painter().rect_filled(r, 3.0, INK);
                                let k = (*n as f32 / (*max).max(1) as f32).clamp(0.0, 1.0);
                                ui.painter().rect_filled(Rect::from_min_size(r.min, vec2(r.width() * k, r.height())), 3.0, if k > 0.3 { Color32::from_rgb(96, 150, 84) } else { RED });
                            }
                            Value::Text(t) => { ui.add(TextEdit::multiline(t).desired_rows(1).desired_width(210.0).char_limit(4000)); }
                            Value::Check(c) => { ui.checkbox(c, ""); }
                        });
                        if f.value != old {
                            self.docs.typed = Some((id, Instant::now()));
                            msgs.push(ClientMsg::EditField { sheet: id, section: a as u32, field: b as u32, value: f.value.clone() });
                        }
                        if !f.roll.is_empty() && ui.button("굴림").on_hover_text(&f.roll).clicked() {
                            match values.fill(&f.roll) {
                                Ok(expr) => msgs.push(ClientMsg::RollAs { sheet: id, label: f.label.clone(), expr, secret: self.chat.secret }),
                                Err(e) => error = Some(e),
                            }
                        }
                        ui.end_row();
                    }
                });
                ui.add_space(6.0);
            }
        });
        if !open { self.docs.open_sheets.remove(&id); }
        for m in msgs { self.send(m); }
        if let Some(e) = error { self.toast(e); }
    }

    /// 칸과 묶음을 자유롭게 짜는 시트 편집기.
    fn layout_editor(&mut self, ctx: &Context, me: &Player) {
        let Some(mut s) = self.docs.layout.take() else { return };
        let (mut open, mut close) = (true, false);
        Window::new("시트 양식 고치기").open(&mut open).default_size([600.0, 520.0]).default_pos([350.0, 120.0]).show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(muted("시트 이름"));
                ui.add(TextEdit::singleline(&mut s.name).char_limit(40).desired_width(160.0));
                if ui.add(primary("저장")).clicked() {
                    match s.check() { Ok(()) => { self.send(ClientMsg::PutSheet(s.clone())); close = true; } Err(e) => self.toast(e) }
                }
                if danger(ui, "시트 삭제").clicked() {
                    if me.gm { self.send(ClientMsg::RemoveSheet(s.id)); close = true; } else { self.toast("시트는 GM만 지울 수 있습니다".into()); }
                }
            });
            if me.gm { ui.horizontal(|ui| { ui.label(muted("볼 수 있고 고칠 수 있는 사람")); control_box(ui, "sheet_control", &mut s.control, &self.players); }); }
            ui.label(muted("굴림에는 {칸 이름}을 쓸 수 있습니다. 예: 1d20+({근력}-10)/2"));
            ui.separator();
            ScrollArea::vertical().show(ui, |ui| {
                let mut section_act = None;
                let count = s.sections.len();
                for (a, sec) in s.sections.iter_mut().enumerate() {
                    ui.push_id(a, |ui| {
                        ui.horizontal(|ui| {
                            ui.add(TextEdit::singleline(&mut sec.title).font(bold(15.0)).char_limit(40).desired_width(160.0));
                            row_buttons(ui, a, count, &mut section_act);
                        });
                        let mut act = None;
                        let n = sec.fields.len();
                        for (b, f) in sec.fields.iter_mut().enumerate() {
                            ui.push_id(b, |ui| ui.horizontal(|ui| {
                                ui.add(TextEdit::singleline(&mut f.label).char_limit(40).desired_width(110.0));
                                let name = |v: &Value| match v { Value::Number(_) => "숫자", Value::Pool(..) => "현재/최대", Value::Text(_) => "글", Value::Check(_) => "체크" };
                                ComboBox::from_id_salt("kind").width(90.0).selected_text(name(&f.value)).show_ui(ui, |ui| {
                                    for v in [Value::Number(0), Value::Pool(10, 10), Value::Text(String::new()), Value::Check(false)] {
                                        // 같은 종류를 다시 고르면 적어 둔 값을 지키고, 다른 종류일 때만 바꾼다.
                                        if ui.selectable_label(f.value.same_kind(&v), name(&v)).clicked() && !f.value.same_kind(&v) { f.value = v; }
                                    }
                                });
                                ui.add(TextEdit::singleline(&mut f.roll).hint_text("굴림식").char_limit(200).desired_width(150.0));
                                row_buttons(ui, b, n, &mut act);
                            }));
                        }
                        apply(&mut sec.fields, act);
                        if ui.button("칸 추가").clicked() { sec.fields.push(Field::new("새 칸", Value::Number(0), "")); }
                        ui.add_space(8.0);
                    });
                }
                apply(&mut s.sections, section_act);
                if ui.button("묶음 추가").clicked() { s.sections.push(Section { title: "새 묶음".into(), fields: vec![] }); }
            });
        });
        if open && !close { self.docs.layout = Some(s); }
    }

    fn handout_window(&mut self, ctx: &Context, id: ItemId, me: &Player) {
        let Some(mut h) = self.docs.handouts.get(&id).cloned() else { return };
        let mut open = true;
        let mut msgs = vec![];
        let (mut edit, mut put) = (false, false);
        Window::new(&h.title).id(Id::new(("handout", id))).open(&mut open).default_size([400.0, if h.image.is_some() { 560.0 } else { 300.0 }]).default_pos([440.0, 130.0]).vscroll(true).show(ctx, |ui| {
            if me.gm {
                ui.horizontal(|ui| {
                    ui.label(muted("이름"));
                    let mut name = self.docs.rename.take().filter(|r| r.0 == id).map_or_else(|| h.title.clone(), |r| r.1);
                    let r = ui.add(TextEdit::singleline(&mut name).char_limit(60).desired_width(f32::INFINITY));
                    if r.has_focus() { self.docs.rename = Some((id, name)); }
                    // 다 쓰고 나갈 때 한 번에 바꾼다. 비워 두면 원래 이름으로 돌아간다.
                    else if r.lost_focus() && !name.trim().is_empty() && name != h.title { h.title = name.trim().into(); put = true; }
                });
            }
            if let Some(i) = h.image { picture(ui, self.assets.images.get(&i)); }
            if !h.text.is_empty() { ui.add(Label::new(RichText::new(&h.text).size(15.0)).wrap()); }
            ui.separator();
            if me.gm {
                ui.label(muted("아는 사람 (초록색). 눌러서 공개하거나 거둡니다"));
                put |= audience(ui, &mut h, &self.players, &self.gm.roster);
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if ui.button("내용 고치기").clicked() { edit = true; }
                    if danger(ui, "삭제").clicked() { msgs.push(ClientMsg::RemoveHandout(id)); }
                });
                for (who, n) in h.notes.iter().filter(|(_, n)| !n.is_empty()) { ui.label(RichText::new(format!("{who}의 메모")).font(bold(13.0)).color(GREEN_TEXT)); ui.add(Label::new(n).wrap()); }
            } else {
                ui.label(muted(if h.shared { "모두에게 공개된 자료입니다" } else { "내게 따로 공개된 자료입니다" }));
                ui.label(muted("내 메모 (GM도 볼 수 있습니다)"));
                let n = h.notes.entry(me.name.clone()).or_default();
                if ui.add(TextEdit::multiline(n).desired_rows(3).desired_width(f32::INFINITY).char_limit(4000)).changed() {
                    msgs.push(ClientMsg::Note { handout: id, text: n.clone() });
                    self.docs.handouts.insert(id, h.clone());
                }
            }
        });
        if edit { self.docs.draft = Some(h.clone()); }
        if put { self.put_handout(h); }
        if !open { self.docs.open_handouts.remove(&id); }
        for m in msgs { self.send(m); }
    }

    fn handout_editor(&mut self, ctx: &Context) {
        let Some(mut d) = self.docs.draft.take() else { return };
        let (mut open, mut close) = (true, false);
        Window::new("핸드아웃 쓰기").open(&mut open).default_width(420.0).default_pos([440.0, 110.0]).show(ctx, |ui| {
            field(ui, "이름", &mut d.title, "예: 불탄 편지", false);
            ui.label(muted("내용"));
            ui.add(TextEdit::multiline(&mut d.text).hint_text("플레이어에게 보여 줄 글").desired_rows(8).desired_width(f32::INFINITY).char_limit(20_000));
            if let Some(i) = d.image { picture(ui, self.assets.images.get(&i)); }
            ui.horizontal(|ui| {
                if ui.button("그림 넣기").clicked() { self.assets.pick(ctx, Purpose::Handout); }
                if d.image.is_some() && ui.button("그림 빼기").clicked() { d.image = None; }
            });
            ui.add_space(4.0);
            ui.label(muted("누구에게 공개할까요? 아무도 고르지 않으면 GM만 봅니다."));
            audience(ui, &mut d, &self.players, &self.gm.roster);
            ui.add_space(4.0);
            if ui.add(primary("저장")).clicked() {
                if d.title.trim().is_empty() { self.toast("핸드아웃 이름을 적어 주세요".into()); }
                else if d.title.chars().count() > 60 { self.toast("핸드아웃 이름은 60자까지 쓸 수 있습니다".into()); }
                else { self.send(ClientMsg::PutHandout(d.clone())); close = true; }
            }
        });
        if open && !close { self.docs.draft = Some(d); }
    }
}

/// 누가 아는지 보여 주고, 누르면 바꾼다. 바뀌었으면 참.
fn audience(ui: &mut Ui, h: &mut Handout, players: &[Player], roster: &[String]) -> bool {
    let here = |n: &str| players.iter().any(|p| !p.gm && p.name == n);
    let names: BTreeSet<String> = roster.iter().cloned().chain(players.iter().filter(|p| !p.gm).map(|p| p.name.clone())).chain(h.to.iter().cloned()).collect();
    let mut changed = false;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(5.0, 5.0);
        let chip = |ui: &mut Ui, s: &str, on: bool, away: bool| {
            let ink = if on { GREEN_TEXT } else { MUTED };
            let b = Button::new(RichText::new(s).font(bold(13.0)).color(if away { ink.gamma_multiply(0.75) } else { ink }));
            ui.add(b.fill(if on { Color32::from_rgb(0x1d, 0x45, 0x3d) } else { PANEL }).stroke(Stroke::new(1.0_f32, if on { GREEN_TEXT } else { EDGE })))
        };
        if chip(ui, "전체 공개", h.shared, false).on_hover_text(if h.shared { "누르면 전체 공개를 거두고, 따로 고른 사람만 압니다" } else { "지금 없는 사람과 나중에 들어올 사람도 모두 봅니다" }).clicked() { h.shared = !h.shared; changed = true; }
        for n in &names {
            let on = h.known_to(n);
            let away = !here(n);
            let tip = format!("{}{}", if on { "알고 있음. 누르면 거둡니다" } else { "모름. 누르면 이 사람에게 공개합니다" }, if away { "\n지금은 방에 없습니다" } else { "" });
            if chip(ui, &if away { format!("{n} (없음)") } else { n.clone() }, on, away).on_hover_text(tip).clicked() {
                // 전체 공개 중에 한 사람만 빼면 나머지는 계속 알게 둔다.
                if h.shared { h.shared = false; h.to = names.clone(); }
                if on { h.to.remove(n); } else { h.to.insert(n.clone()); }
                changed = true;
            }
        }
        if names.is_empty() { ui.label(muted("플레이어가 들어오면 이름이 나옵니다")); }
    });
    changed
}

#[derive(Clone, Copy)]
enum Act { Up(usize), Down(usize), Remove(usize) }

fn row_buttons(ui: &mut Ui, i: usize, n: usize, act: &mut Option<Act>) {
    if ui.add_enabled(i > 0, Button::new("▲").small()).clicked() { *act = Some(Act::Up(i)); }
    if ui.add_enabled(i + 1 < n, Button::new("▼").small()).clicked() { *act = Some(Act::Down(i)); }
    if ui.small_button("×").clicked() { *act = Some(Act::Remove(i)); }
}

fn apply<T>(v: &mut Vec<T>, act: Option<Act>) {
    match act {
        Some(Act::Up(i)) => v.swap(i - 1, i),
        Some(Act::Down(i)) => v.swap(i, i + 1),
        Some(Act::Remove(i)) => { v.remove(i); }
        None => {}
    }
}
