//! 토큰 설정 창. 저장을 누르기 전에는 판에 반영하지 않는다.
use crate::{assets::{Img, Purpose}, board::bar, library::Slot, side::control_box, table::Table, theme::*};
use eframe::egui::*;
use rt_core::{prop::Shelf, sheet::{Sheet, Value}, table::{AssetHash, Player, Share, Token, TokenId}};
use rt_net::proto::{clean_name, ClientMsg};

pub struct TokenWin { pub id: TokenId, /** 창을 열 때의 값. 바꾼 항목만 저장하려고 남겨 둔다 */ opened: Token, pub t: Token, memo: bool }

/// 상태 바에 이을 수 있는 칸들.
///
/// 상태 바에 거는 것은 대개 체력처럼 최댓값이 있는 칸이라 그것을 먼저 보여 준다.
fn numbers(s: &Sheet) -> Vec<String> {
    let mut v: Vec<_> = s.sections.iter().flat_map(|x| &x.fields).filter(|f| matches!(f.value, Value::Number(_) | Value::Pool(..)) && !f.label.is_empty()).collect();
    v.sort_by_key(|f| !matches!(f.value, Value::Pool(..)));
    v.into_iter().map(|f| f.label.clone()).collect()
}

fn share_box(ui: &mut Ui, id: impl std::hash::Hash, v: &mut Share) {
    const ALL: [(Share, &str); 3] = [(Share::Gm, "GM만"), (Share::Owner, "조작하는 사람"), (Share::All, "모두")];
    ComboBox::from_id_salt(id).width(104.0).selected_text(ALL.iter().find(|s| s.0 == *v).unwrap().1).show_ui(ui, |ui| for (s, n) in ALL { ui.selectable_value(v, s, n); });
}

impl TokenWin { pub fn dirty(&self) -> bool { self.t != self.opened } }

impl Table {
    pub fn open_token(&mut self, id: TokenId) {
        let Some(t) = self.scene.tokens.get(&id) else { return };
        self.board.pick_token(id);
        self.token_win = Some(TokenWin { id, opened: t.clone(), t: t.clone(), memo: false });
    }
    /// 창에서 고른 그림. 저장할 때까지는 창 안에서만 보인다.
    pub fn token_image(&mut self, id: TokenId, h: AssetHash) {
        if let Some(w) = self.token_win.as_mut().filter(|w| w.id == id) { w.t.image = Some(h); return; }
        if let Some(t) = self.scene.tokens.get(&id) { self.send(ClientMsg::PutToken(Token { image: Some(h), ..t.clone() })); }
    }

    pub fn token_window(&mut self, ctx: &Context, me: &Player) {
        let Some(mut w) = self.token_win.take().filter(|w| self.scene.tokens.get(&w.id).is_some_and(|t| t.editable_by(me))) else { return };
        let (mut close, mut save) = (false, false);
        let free = self.board.free();
        Window::new("토큰 설정").id(Id::new("token_settings")).title_bar(false).resizable(false).pivot(Align2::CENTER_CENTER).default_pos(free.center()).frame(Frame::window(&ctx.style()).fill(PANEL).inner_margin(16.0)).show(ctx, |ui| {
            ui.set_width(470.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("토큰 설정").font(bold(19.0)).color(TEXT));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| close = icon_button_sized(ui, Icon::Close, "닫기", false, 28.0).clicked());
            });
            if me.gm { ui.horizontal(|ui| for (m, n) in [(false, "세부 정보"), (true, "GM용 메모")] { if tile(ui, vec2(110.0, 30.0), n, "", w.memo == m).clicked() { w.memo = m; } }); }
            ui.add_space(4.0);
            let h = (ctx.screen_rect().height() - 230.0).clamp(240.0, 520.0);
            ScrollArea::vertical().id_salt(w.memo).max_height(h).min_scrolled_height(h).auto_shrink([false, true]).show(ui, |ui| {
                if w.memo {
                    ui.label(muted("GM에게만 보이고, 플레이어의 컴퓨터로는 보내지 않습니다."));
                    ui.add(TextEdit::multiline(&mut w.t.note).id_salt("gm_note").desired_rows(16).desired_width(f32::INFINITY).char_limit(4000));
                } else { self.token_form(ui, &mut w, me); }
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.add(primary("변경사항 저장")).clicked() { save = true; }
                if ui.add(Button::new("취소").min_size(vec2(0.0, 36.0))).clicked() { close = true; }
                if w.dirty() { ui.label(muted("아직 저장하지 않은 변경이 있습니다")); }
            });
        });
        if save && self.save_token(&w, me) { close = true; }
        if !close { self.token_win = Some(w); }
    }

    /// 창을 연 뒤에 다른 사람이 바꾼 항목은 건드리지 않고, 내가 바꾼 것만 보낸다.
    fn save_token(&mut self, w: &TokenWin, me: &Player) -> bool {
        if let Err(e) = clean_name(&w.t.name) { self.toast(e); return false; }
        let Some(cur) = self.scene.tokens.get(&w.id) else { return true };
        let mut t = cur.clone();
        t.shift(&w.opened, &w.t);
        if !me.gm {
            // 플레이어는 값만 고칠 수 있으므로 바마다 따로 보낸다.
            for (i, (n, o)) in w.t.bars.iter().zip(&w.opened.bars).enumerate() { if (n.now, n.max) != (o.now, o.max) { self.send(ClientMsg::SetBar { token: w.id, bar: i as u8, now: n.now, max: n.max }); } }
            t.bars = cur.bars.clone();
        }
        if t != *cur { self.send(ClientMsg::PutToken(t)); }
        true
    }

    fn token_form(&mut self, ui: &mut Ui, w: &mut TokenWin, me: &Player) {
        let id = w.id;
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(Vec2::splat(92.0), Sense::hover());
            let p = ui.painter().clone();
            let t = &w.t;
            let shade = t.tint.map_or(Color32::WHITE, |c| Color32::from_rgb(c[0], c[1], c[2])).gamma_multiply(t.opacity);
            p.rect(r, 2.0, INK, Stroke::new(1.0_f32, EDGE));
            match t.image.map(|h| self.assets.thumb(ui.ctx(), h)) {
                Some(Img::Ready(x)) => { let s = x.size_vec2(); p.image(x.id(), Rect::from_center_size(r.center(), s * (84.0 / s.max_elem())), Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), shade); }
                Some(Img::Loading(_)) => { p.text(r.center(), Align2::CENTER_CENTER, "받는 중", FontId::proportional(12.0), MUTED); }
                Some(Img::Failed) => { p.text(r.center(), Align2::CENTER_CENTER, "그림 없음", FontId::proportional(12.0), MUTED); }
                None => { p.circle_filled(r.center(), 34.0, Color32::from_rgb(t.color[0], t.color[1], t.color[2]).gamma_multiply(t.opacity)); }
            }
            ui.vertical(|ui| {
                let r = field(ui, "토큰 이름", &mut w.t.name, "", false);
                named(ui, "토큰 이름 칸", r.rect);
                ui.horizontal(|ui| {
                    if ui.button("이미지 바꾸기").clicked() { self.assets.pick(ui.ctx(), Purpose::TokenImage(id)); }
                    if ui.button("에셋에서").on_hover_text("공용 라이브러리에서 고릅니다").clicked() { self.open_library(Shelf::Character, Slot::Token(id)); }
                    if w.t.image.is_some() && ui.button("이미지 빼기").clicked() { w.t.image = None; }
                });
            });
        });
        let t = &mut w.t;
        if me.gm {
            switch(ui, &mut t.show_name, "이름 표시", "끄면 다른 플레이어에게 이름을 보내지 않습니다");
            Grid::new("token_who").num_columns(2).spacing(vec2(10.0, 6.0)).show(ui, |ui| {
                ui.label(muted("조작 권한")).on_hover_text("이 토큰을 옮기고 고치는 사람. 시야를 가리는 맵에서는 이 토큰의 눈으로 봅니다.");
                control_box(ui, "token_control", &mut t.control, &self.players);
                ui.end_row();
                ui.label(muted("캐릭터 시트"));
                ui.horizontal(|ui| {
                    let name = t.sheet.and_then(|i| self.sheets.iter().find(|s| s.id == i)).map_or("연결 안 함".to_string(), |s| s.name.clone());
                    ComboBox::from_id_salt("token_sheet").width(170.0).selected_text(name).show_ui(ui, |ui| {
                        ui.selectable_value(&mut t.sheet, None, "연결 안 함");
                        for s in &self.sheets { ui.selectable_value(&mut t.sheet, Some(s.id), &s.name); }
                    });
                });
                ui.end_row();
            });
        }
        let sheet = t.sheet.and_then(|i| self.sheets.iter().find(|s| s.id == i)).cloned();
        if t.sheet.is_none() { for b in &mut t.bars { b.field = None; } }
        ui.horizontal(|ui| {
            if ui.add_enabled(sheet.is_some(), Button::new("시트 열기")).clicked() { self.docs.open_sheet(sheet.as_ref().unwrap().id); }
            if ui.add_enabled(sheet.is_some(), Button::new("기본 토큰 정보 업데이트")).on_hover_text("지금 설정을 저장하고, 이 시트로 새 토큰을 놓을 때 쓰는 기본값으로 삼습니다").clicked() && self.save_token(w, me) {
                self.send(ClientMsg::KeepToken(id));
                w.opened = w.t.clone();
            }
        });

        section(ui, "상태 바");
        for i in 0..3 { self.bar_form(ui, w, i, sheet.as_ref(), me); }

        let t = &mut w.t;
        section(ui, "모양");
        ui.horizontal(|ui| {
            ui.label(muted("크기"));
            ui.add(DragValue::new(&mut t.cells).range(0.25..=20.0).speed(0.05).max_decimals(2).suffix("칸"));
            ui.label(muted("각도"));
            ui.add(DragValue::new(&mut t.angle).range(-360.0..=360.0).speed(1.0).max_decimals(0).suffix("°"));
            ui.label(muted("테두리"));
            ui.color_edit_button_srgb(&mut t.color);
        });
        ui.horizontal(|ui| {
            let mut on = t.tint.is_some();
            if switch(ui, &mut on, "색조", "그림에 색을 입힙니다") { t.tint = on.then_some([255, 150, 130]); }
            if let Some(c) = &mut t.tint { ui.color_edit_button_srgb(c); }
            ui.add_space(10.0);
            ui.label(muted("불투명도"));
            let mut o = t.opacity * 100.0;
            if ui.add(Slider::new(&mut o, 5.0..=100.0).max_decimals(0).suffix("%")).changed() { t.opacity = (o / 100.0).clamp(0.05, 1.0); }
        });

        section(ui, "툴팁");
        ui.add(TextEdit::multiline(&mut t.tip).id_salt("tip").hint_text("마우스를 올리면 보이는 설명").desired_rows(2).desired_width(f32::INFINITY).char_limit(200));
        if me.gm { ui.horizontal(|ui| { ui.label(muted("공개 범위")); share_box(ui, "tip_view", &mut t.tip_view); }); }

        section(ui, "시야와 빛");
        ui.horizontal(|ui| {
            switch(ui, &mut t.sees, "시야", "조작하는 사람의 화면이 이 토큰의 시야만큼 열립니다");
            ui.add_space(6.0);
            ui.label(muted("암시야"));
            ui.add(DragValue::new(&mut t.darkvision).range(0.0..=200.0).speed(0.1).max_decimals(1).suffix("칸"));
            ui.label(muted("빛"));
            ui.add(DragValue::new(&mut t.light).range(0.0..=200.0).speed(0.1).max_decimals(1).suffix("칸"));
        });
    }

    fn bar_form(&mut self, ui: &mut Ui, w: &mut TokenWin, i: usize, sheet: Option<&Sheet>, me: &Player) {
        let own = me.gm || w.t.owned_by(me);
        let b = &mut w.t.bars[i];
        if !me.gm && !(b.on && b.view.allows(me, own)) { return; }
        ui.push_id(("bar", i), |ui| Frame::none().fill(INK).stroke(Stroke::new(1.0_f32, EDGE)).rounding(2.0).inner_margin(8.0).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                if me.gm { switch(ui, &mut b.on, &format!("상태 바 {}", i + 1), "토큰 위에 표시합니다"); } else { ui.label(format!("상태 바 {}", i + 1)); }
                let (r, _) = ui.allocate_exact_size(vec2(150.0, 16.0), Sense::hover());
                bar(ui.painter(), r, b, if b.on { 1.0 } else { 0.4 });
                if me.gm { ui.color_edit_button_srgb(&mut b.color); }
            });
            ui.horizontal(|ui| {
                let live = b.edit.allows(me, own);
                ui.label(muted("현재"));
                ui.add_enabled(live, DragValue::new(&mut b.now).range(-1_000_000..=1_000_000).speed(0.1));
                let mut has = b.max.is_some();
                // 시트의 숫자 칸은 최댓값이 없으므로 바에서 따로 정한다.
                if ui.add_enabled(me.gm, Checkbox::new(&mut has, "최대")).changed() { b.max = has.then_some(b.now.max(1)); }
                if let Some(m) = &mut b.max { ui.add_enabled(live, DragValue::new(m).range(0..=1_000_000).speed(0.1)); }
                if me.gm {
                    ui.label(muted("시트 칸"));
                    let list = sheet.map(numbers).unwrap_or_default();
                    ui.add_enabled_ui(!list.is_empty(), |ui| ComboBox::from_id_salt("field").width(110.0).truncate().selected_text(b.field.clone().unwrap_or("연결 안 함".into())).show_ui(ui, |ui| {
                        if ui.selectable_label(b.field.is_none(), "연결 안 함").clicked() { b.field = None; }
                        for n in list { if ui.selectable_label(b.field.as_ref() == Some(&n), &n).clicked() {
                            match sheet.and_then(|s| s.field(&n)).map(|f| &f.value) { Some(Value::Pool(a, m)) => (b.now, b.max) = (*a, Some(*m)), Some(Value::Number(a)) => b.now = *a, _ => {} }
                            (b.field, b.on) = (Some(n), true);
                        } }
                    }));
                }
            });
            if me.gm {
                ui.horizontal(|ui| {
                    ui.label(muted("보는 사람"));
                    share_box(ui, "view", &mut b.view);
                    ui.label(muted("고치는 사람"));
                    share_box(ui, "edit", &mut b.edit);
                });
            }
        }));
    }
}
