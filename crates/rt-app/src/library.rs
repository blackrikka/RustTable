//! 에셋 라이브러리와 맵 설정 창. 둘 다 판 위에 떠서 필요할 때만 열린다.
use crate::{assets::{Img, Purpose}, table::Table, theme::*};
use eframe::egui::*;
use rt_core::{prop::{Card, Picture, PropAct, PropKind, Shelf}, campaign::Track, table::{GridKind, ItemId, MapImage, Player, Pt, Setup}};
use rt_net::proto::ClientMsg;

/// 고른 그림을 어디에 쓸지.
#[derive(Clone, Copy, PartialEq, Default)]
pub enum Slot { /** 분류에 맞게 판에 놓는다 */ #[default] Free, /** 이 토큰의 그림으로 쓴다 */ Token(ItemId), Front, Back, Screen, Marker, Deck(ItemId), DeckBack(ItemId), CardFront(ItemId), CardBack(ItemId) }

#[derive(Default)]
pub struct Library {
    pub open: bool,
    pub shelf: Shelf,
    pub slot: Slot,
    picked: Option<ItemId>,
    name: Option<(ItemId, String)>,
    drag: Option<Picture>,
    /// 마지막으로 누른 그림과 시각. 다른 그림을 잇달아 눌러도 더블 클릭을 바로 알아본다.
    last: Option<(ItemId, std::time::Instant)>,
    /// 맵 설정 창을 열 때의 값과 고치고 있는 값. 적용하기 전에는 판에 반영하지 않는다.
    pub setup: Option<(Setup, Setup)>,
}

const CELL: Vec2 = vec2(104.0, 118.0);

impl Table {
    pub fn open_library(&mut self, shelf: Shelf, slot: Slot) {
        let l = &mut self.library;
        (l.open, l.shelf, l.slot, l.picked) = (true, shelf, slot, None);
    }

    pub fn toggle_library(&mut self) { if self.library.open { self.library.open = false } else { self.open_library(self.library.shelf, Slot::Free) } }

    pub fn show_library(&mut self, ctx: &Context, me: &Player) {
        if !self.library.open { return; }
        let mut open = true;
        let hint = match self.library.slot {
            Slot::Free if self.library.shelf.audio() => "더블 클릭하면 이 세션의 소리 목록에 넣습니다",
            Slot::Free if !me.gm => "내 토큰을 고른 뒤 캐릭터 그림을 더블 클릭하면 토큰의 그림이 바뀝니다",
            Slot::Free => "더블 클릭하거나 끌어서 판에 놓습니다",
            Slot::Token(_) => "토큰의 그림으로 쓸 것을 더블 클릭하세요",
            Slot::Front => "맵의 전경으로 쓸 그림을 더블 클릭하세요",
            Slot::Back => "화면의 배경으로 쓸 그림을 더블 클릭하세요",
            Slot::Screen => "스크린 패널로 놓을 그림을 더블 클릭하거나 끌어 놓으세요",
            Slot::Marker => "마커 패널로 놓을 그림을 더블 클릭하거나 끌어 놓으세요",
            Slot::Deck(_) => "더블 클릭할 때마다 덱에 카드가 들어갑니다",
            Slot::DeckBack(_) | Slot::CardBack(_) => "뒷면으로 쓸 그림을 더블 클릭하세요",
            Slot::CardFront(_) => "앞면으로 쓸 그림을 더블 클릭하세요",
        };
        let r = Window::new("에셋 라이브러리").open(&mut open).collapsible(false).frame(Frame::window(&ctx.style()).fill(PANEL.gamma_multiply(self.prefs.shelf))).default_size([760.0, 450.0]).min_size([420.0, 280.0]).default_pos([330.0, 110.0]).show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                for (s, name) in Shelf::ALL {
                    let on = self.library.shelf == s;
                    let g = ui.painter().layout_no_wrap(name.into(), bold(14.0), if on { TEXT } else { MUTED });
                    let (r, resp) = ui.allocate_exact_size(vec2(g.size().x + 18.0, 32.0), Sense::click());
                    resp.widget_info(|| WidgetInfo::selected(WidgetType::Button, true, on, name));
                    if resp.hovered() { ui.painter().rect_filled(r, 2.0, glass(EDGE)); }
                    ui.painter().galley(r.center() - g.size() / 2.0, g, TEXT);
                    if on { ui.painter().rect_filled(Rect::from_min_max(pos2(r.min.x, r.max.y - 3.0), r.max), 0.0, AMBER); }
                    if resp.clicked() { (self.library.shelf, self.library.picked) = (s, None); }
                }
            });
            ui.horizontal(|ui| {
                let can = me.gm || self.rules.upload;
                let up = ui.add_enabled(can, Button::new("올리기")).on_hover_text("여러 개를 한 번에 고를 수 있습니다. 창에 끌어다 놓아도 됩니다.").on_disabled_hover_text("GM이 플레이어의 업로드를 막아 두었습니다");
                if up.clicked() { self.assets.pick(ui.ctx(), Purpose::Library(self.library.shelf)); }
                let (r, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
                icon(ui.painter(), r, Icon::Share, AMBER);
                ui.label(RichText::new("올린 자료는 이 서버에 들어오는 모두가 보고 쓸 수 있습니다").size(12.5).color(TEXT));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(muted(format!("{:.0}%", self.prefs.shelf * 100.0)));
                    ui.spacing_mut().slider_width = 80.0;
                    let r = ui.add(Slider::new(&mut self.prefs.shelf, 0.15..=1.0).show_value(false)).on_hover_text("창 배경의 불투명도. 그림과 글자는 흐려지지 않습니다.");
                    named(ui, "배경 불투명도", r.rect);
                    ui.label(muted("배경"));
                });
            });
            ui.separator();
            TopBottomPanel::bottom("library_foot").frame(Frame::none().inner_margin(Margin { top: 6.0, ..Margin::ZERO })).show_separator_line(false).show_inside(ui, |ui| self.library_foot(ui, hint, me));
            CentralPanel::default().frame(Frame::none()).show_inside(ui, |ui| self.library_grid(ui, me));
        });
        if let Some(pic) = self.library.drag.clone() {
            let window = r.map(|r| r.response.rect);
            let (at, down) = ctx.input(|i| (i.pointer.latest_pos(), i.pointer.primary_down()));
            let Some(at) = at else { return };
            if down {
                let p = ctx.layer_painter(LayerId::new(Order::Tooltip, Id::new("library_drag")));
                if let Img::Ready(t) = self.assets.thumb(ctx, pic.asset) {
                    let s = t.size_vec2() * (72.0 / t.size_vec2().max_elem());
                    p.image(t.id(), Rect::from_center_size(at, s), Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::from_white_alpha(200));
                }
                ctx.set_cursor_icon(CursorIcon::Grabbing);
            } else {
                self.library.drag = None;
                if !window.is_some_and(|w| w.contains(at)) { let m = self.board.map_at(at); self.use_picture(&pic, Some(m)); }
            }
        }
        if !open { self.library.open = false; }
    }

    fn library_foot(&mut self, ui: &mut Ui, hint: &str, me: &Player) {
        let pic = self.library.picked.and_then(|i| self.pictures.get(&i)).cloned();
        ui.horizontal(|ui| {
            let Some(pic) = pic else { ui.label(muted(hint)); return };
            self.rename_box(ui, &pic, me, 180.0);
            if ui.button("적용").on_hover_text(hint).clicked() { self.use_picture(&pic, None); }
            ui.label(muted(if pic.shelf.audio() { crate::props::clock(pic.secs) } else if pic.size[0] > 0 { format!("{}×{}", pic.size[0], pic.size[1]) } else { String::new() }));
            if !pic.owner.is_empty() { ui.label(muted(format!("올린 사람 {}", pic.owner))); }
            if !pic.shared && pic.owned_by(me) && ui.button("모두와 공유").on_hover_text("예전 세션에서 옮겨 온 자료라 아직 GM에게만 보입니다").clicked() { self.send(ClientMsg::PutPicture(Picture { shared: true, ..pic.clone() })); }
        });
    }
    /// 올린 사람과 GM만 이름을 바꾼다.
    fn rename_box(&mut self, ui: &mut Ui, pic: &Picture, me: &Player, w: f32) {
        if !pic.owned_by(me) { ui.add(Label::new(&pic.name).truncate()); return; }
        if self.library.name.as_ref().map(|n| n.0) != Some(pic.id) { self.library.name = Some((pic.id, pic.name.clone())); }
        let n = &mut self.library.name.as_mut().unwrap().1;
        ui.label(muted("이름"));
        let r = ui.add(TextEdit::singleline(n).char_limit(60).desired_width(w));
        if r.lost_focus() && *n != pic.name && !n.trim().is_empty() { let name = n.clone(); self.send(ClientMsg::PutPicture(Picture { name, ..pic.clone() })); }
    }

    fn library_grid(&mut self, ui: &mut Ui, me: &Player) {
        let shelf = self.library.shelf;
        let list: Vec<Picture> = self.pictures.values().filter(|p| p.shelf == shelf).cloned().collect();
        if list.is_empty() {
            ui.centered_and_justified(|ui| ui.label(muted(format!("'{}'에 올린 자료가 없습니다. {}을 이 창에 끌어다 놓으세요.", shelf.name(), if shelf.audio() { "음원" } else { "그림" }))));
            return;
        }
        ScrollArea::vertical().id_salt(shelf.name()).auto_shrink(false).show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
            let n = ((ui.available_width() + 6.0) / (CELL.x + 6.0)).floor().max(1.0) as usize;
            for line in list.chunks(n) {
                ui.horizontal(|ui| for pic in line { self.library_cell(ui, pic, me) });
            }
        });
    }

    fn library_cell(&mut self, ui: &mut Ui, pic: &Picture, me: &Player) {
        let (r, resp) = ui.allocate_exact_size(CELL, Sense::click_and_drag());
        if !ui.is_rect_visible(r) { return; }
        resp.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, &pic.name));
        let on = self.library.picked == Some(pic.id);
        let frame = Rect::from_min_size(r.min, Vec2::splat(CELL.x)).shrink2(vec2(0.0, 4.0));
        let p = ui.painter().clone();
        p.rect(frame, 2.0, INK, Stroke::new(if on { 2.5_f32 } else { 1.0 }, if on { AMBER } else if resp.hovered() { MUTED } else { EDGE }));
        if pic.shelf.audio() {
            icon(&p, Rect::from_center_size(frame.center() - vec2(0.0, 8.0), Vec2::splat(34.0)), Icon::Speaker, if on { AMBER } else { MUTED });
            p.text(frame.center_bottom() - vec2(0.0, 6.0), Align2::CENTER_BOTTOM, crate::props::clock(pic.secs), FontId::proportional(12.0), MUTED);
        } else { match self.assets.thumb(ui.ctx(), pic.asset) {
            Img::Ready(t) => {
                let room = frame.shrink(4.0);
                let s = t.size_vec2() * (room.width() / t.size_vec2().x).min(room.height() / t.size_vec2().y);
                p.image(t.id(), Rect::from_center_size(room.center(), s), Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
            }
            Img::Failed => { p.text(frame.center(), Align2::CENTER_CENTER, "NO IMAGE", bold(12.0), MUTED); }
            Img::Loading(_) => { p.text(frame.center(), Align2::CENTER_CENTER, "…", bold(14.0), MUTED); }
        } }
        if !pic.shared { icon(&p, Rect::from_min_size(frame.min + vec2(4.0, 4.0), Vec2::splat(14.0)), Icon::Lock, AMBER); }
        let mut job = text::LayoutJob::simple_singleline(pic.name.clone(), FontId::proportional(12.0), if on { TEXT } else { MUTED });
        job.wrap = text::TextWrapping::truncate_at_width(CELL.x);
        let g = ui.fonts(|f| f.layout_job(job));
        p.galley(pos2(r.center().x - g.size().x / 2.0, r.max.y - 16.0), g, TEXT);

        if resp.clicked() || resp.secondary_clicked() { self.library.picked = Some(pic.id); }
        if resp.clicked() {
            let twice = self.library.last.take().is_some_and(|(i, t)| i == pic.id && t.elapsed().as_millis() < 450);
            if twice { self.use_picture(pic, None); } else { self.library.last = Some((pic.id, std::time::Instant::now())); }
        }
        if resp.drag_started_by(PointerButton::Primary) { self.library.drag = Some(pic.clone()); }
        resp.context_menu(|ui| {
            menu_style(ui, 190.0);
            if ui.add(item(Icon::Check, "적용")).clicked() { self.use_picture(pic, None); ui.close_menu(); }
            if !pic.owned_by(me) { ui.label(muted("고치고 지우는 일은 올린 사람과 GM만 할 수 있습니다")); return; }
            if !pic.shared && ui.add(item(Icon::Share, "모두와 공유")).clicked() { self.send(ClientMsg::PutPicture(Picture { shared: true, ..pic.clone() })); ui.close_menu(); }
            sub_menu(ui, Icon::Layers, "다른 분류로 옮기기", |ui| for (s, n) in Shelf::ALL.iter().filter(|s| s.0 != pic.shelf && s.0.audio() == pic.shelf.audio()) {
                if ui.button(*n).clicked() { self.send(ClientMsg::PutPicture(Picture { shelf: *s, ..pic.clone() })); ui.close_menu(); }
            });
            ui.horizontal(|ui| self.rename_box(ui, pic, me, 120.0));
            rule(ui);
            if ui.add(item(Icon::Trash, "삭제").red()).on_hover_text("목록에서만 사라지고, 어느 세션에서든 이미 쓰고 있는 자료는 그대로 남습니다").clicked() { self.ask(format!("'{}'을(를) 공용 에셋에서 지울까요?", pic.name), ClientMsg::RemovePicture(pic.id)); ui.close_menu(); }
        });
    }

    /// 그림을 지금 고르는 자리나 판에 쓴다. `at`은 끌어다 놓은 맵 좌표.
    fn use_picture(&mut self, pic: &Picture, at: Option<Pt>) {
        // 플레이어는 자기 토큰의 그림만 바꿀 수 있다.
        if !self.is_gm() {
            let id = match self.library.slot { Slot::Token(id) => Some(id), _ => self.board.selected };
            match id { Some(id) if !pic.shelf.audio() => { self.token_image(id, pic.asset); self.library.open = false; } _ => self.toast("내 토큰을 먼저 고른 뒤 그림을 적용하세요".into()) }
            return;
        }
        if pic.shelf.audio() {
            if self.gm.tracks.iter().any(|t| t.asset == pic.asset) { return self.toast(format!("이미 소리 목록에 있습니다: {}", pic.name)); }
            self.send(ClientMsg::AddTrack(Track { asset: pic.asset, name: pic.name.clone(), effect: pic.shelf == Shelf::Sound, secs: pic.secs, volume: 0.8, repeat: None }));
            return self.toast(format!("소리 목록에 넣었습니다: {}", pic.name));
        }
        let image = MapImage { asset: pic.asset, name: pic.name.clone(), size: pic.size.map(|s| s.max(1)) };
        let slot = match self.library.slot {
            Slot::Free => match self.library.shelf { Shelf::Front => Slot::Front, Shelf::Back => Slot::Back, Shelf::Screen => Slot::Screen, Shelf::Marker => Slot::Marker, _ => Slot::Free },
            s => s,
        };
        let edit = |t: &mut Table, id: ItemId, f: &dyn Fn(&mut PropKind)| if let Some(mut p) = t.props.get(&id).map(|x| x.prop.clone()) { f(&mut p.kind); t.put_prop(p); };
        match slot {
            Slot::Front | Slot::Back => {
                let put = |s: &mut Setup| if slot == Slot::Front { s.map = Some(image.clone()) } else { s.background = Some(image.clone()) };
                // 맵 설정 창을 열어 두었으면 적용을 누를 때까지 기다린다.
                if let Some((_, s)) = &mut self.library.setup { put(s); self.library.open = false; } else {
                    let mut s = self.scene.setup();
                    put(&mut s);
                    self.send(ClientMsg::Setup(Box::new(s)));
                }
            }
            Slot::Screen | Slot::Marker => {
                let u = self.scene.unit;
                let long = u * if slot == Slot::Screen { 8.0 } else { 2.0 };
                let s = if pic.size[0] > 0 { let k = long / pic.size[0].max(pic.size[1]) as f32; pic.size.map(|v| (v as f32 * k).max(8.0)) } else { [long, long] };
                let was = std::mem::replace(&mut self.library.slot, slot);
                self.add_prop(PropKind::Image { front: pic.asset, back: None, up: true, deck: None }, pic.name.clone(), s, false, at);
                self.library.slot = was;
            }
            Slot::Token(id) => { self.token_image(id, pic.asset); self.library.open = false; }
            Slot::Deck(id) => { self.send(ClientMsg::ActProp(id, PropAct::Add(Card { front: pic.asset, name: pic.name.clone() }))); self.toast(format!("덱에 넣었습니다: {}", pic.name)); }
            Slot::DeckBack(id) => { edit(self, id, &|k| if let PropKind::Deck { back, .. } = k { *back = Some(pic.asset) }); self.library.open = false; }
            Slot::CardBack(id) => { edit(self, id, &|k| if let PropKind::Image { back, .. } = k { *back = Some(pic.asset) }); self.library.open = false; }
            Slot::CardFront(id) => { edit(self, id, &|k| if let PropKind::Image { front, up, .. } = k { (*front, *up) = (pic.asset, true) }); self.library.open = false; }
            Slot::Free => match self.library.shelf {
                Shelf::CutIn => { self.send(ClientMsg::CutIn(pic.asset)); self.library.open = false; }
                Shelf::ScreenBack => match self.board.prop.and_then(|i| self.props.get(&i)).map(|x| (x.prop.id, matches!(x.prop.kind, PropKind::Deck { .. }))) {
                    Some((id, deck)) => edit(self, id, &|k| match k { PropKind::Deck { back, .. } if deck => *back = Some(pic.asset), PropKind::Image { back, .. } => *back = Some(pic.asset), _ => {} }),
                    None => self.toast("뒷면을 붙일 패널이나 덱을 먼저 고르세요".into()),
                },
                _ => { let p = at.unwrap_or_else(|| self.free_spot()); self.add_token(pic.name.clone(), p, Some(pic.asset)); }
            },
        }
    }

    pub fn show_setup(&mut self, ctx: &Context) {
        let Some((base, mut s)) = self.library.setup.clone() else { return };
        let (mut close, mut apply) = (false, false);
        let at = self.board.free().center();
        Window::new("맵 설정").title_bar(false).resizable(false).pivot(Align2::CENTER_CENTER).default_pos(at).frame(Frame::window(&ctx.style()).inner_margin(18.0)).show(ctx, |ui| {
            ui.set_width(400.0);
            ui.spacing_mut().item_spacing.y = 8.0;
            ui.horizontal(|ui| {
                ui.label(RichText::new("맵 설정").font(bold(20.0)).color(TEXT));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| close = icon_button_sized(ui, Icon::Close, "닫기", false, 30.0).clicked());
            });
            ui.add_space(4.0);
            ui.columns(2, |c| for (i, (name, v)) in ["폭", "높이"].into_iter().zip(&mut s.size).enumerate() {
                c[i].label(muted(name));
                let w = c[i].available_width();
                big_number(&mut c[i], w, DragValue::new(v).range(1.0..=1000.0).speed(0.1).max_decimals(2));
            });
            let mut show = s.grid.show && s.grid.kind != GridKind::None;
            option(ui, "이미지 자동 트리밍", "이미지의 비율을 바꾸지 않고 표시합니다.", |ui| { toggle(ui, &mut s.trim, "이미지 자동 트리밍 스위치"); });
            option(ui, "전경에 그리드를 표시", "전경 이미지 위에 칸을 표시합니다.", |ui| if toggle(ui, &mut show, "그리드 스위치").changed() {
                s.grid.show = show;
                if show && s.grid.kind == GridKind::None { s.grid.kind = GridKind::Square; }
            });
            option(ui, "그리드 사이즈", "격자 한 칸의 크기입니다.", |ui| {
                ui.add_enabled_ui(show, |ui| {
                    let mut v = s.grid.cell / s.unit;
                    if big_number(ui, 130.0, DragValue::new(&mut v).range(0.1..=100.0).speed(0.02).max_decimals(3)).changed() { s.grid.cell = (v * s.unit).clamp(8.0, 1000.0); }
                });
            });
            ui.separator();
            for (name, about, front) in [("배경 선택", "전체 화면과 패널에 표시되는 이미지를 설정합니다.", false), ("전경 선택", "패널에만 표시되는 이미지를 설정합니다.", true)] {
                let now = if front { &mut s.map } else { &mut s.background };
                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 58.0), Sense::click());
                resp.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, name));
                if resp.hovered() { ui.painter().rect_filled(r, 3.0, EDGE); }
                let pic = Rect::from_min_size(r.right_top() + vec2(-96.0, 5.0), vec2(84.0, 48.0));
                let p = ui.painter().clone();
                p.text(r.min + vec2(4.0, 9.0), Align2::LEFT_TOP, name, bold(14.5), TEXT);
                p.text(r.min + vec2(4.0, 32.0), Align2::LEFT_TOP, about, FontId::proportional(12.0), if resp.hovered() { TEXT } else { MUTED });
                p.rect(pic, 2.0, INK, Stroke::new(1.0_f32, EDGE));
                match now.as_ref().map(|m| self.assets.thumb(ui.ctx(), m.asset)) {
                    Some(Img::Ready(t)) => { let k = (pic.width() / t.size_vec2().x).min(pic.height() / t.size_vec2().y); p.image(t.id(), Rect::from_center_size(pic.center(), t.size_vec2() * k), Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE); }
                    Some(_) => { p.text(pic.center(), Align2::CENTER_CENTER, "…", bold(14.0), MUTED); }
                    None => { p.text(pic.center(), Align2::CENTER_CENTER, "없음", FontId::proportional(12.0), MUTED); }
                }
                if resp.clicked() { self.open_library(if front { Shelf::Front } else { Shelf::Back }, if front { Slot::Front } else { Slot::Back }); }
                resp.context_menu(|ui| if ui.button("이미지 빼기").clicked() { *now = None; ui.close_menu(); });
            }
            ui.horizontal(|ui| {
                if s.map.is_some() && ui.button("맵 크기를 전경에 맞추기").on_hover_text("전경 그림을 자르거나 늘이지 않는 크기로 바꿉니다").clicked() { s.fit_image(); }
                if (s.map.is_some() || s.background.is_some()) && ui.button("이미지 모두 빼기").clicked() { (s.map, s.background) = (None, None); }
            });
            ui.add_space(4.0);
            ui.vertical_centered(|ui| apply = ui.add(primary("적용").min_size(vec2(150.0, 38.0))).clicked());
        });
        if apply {
            // 창을 열어 둔 사이에 바뀐 날씨나 그리드를 옛 값으로 되돌리지 않게, 이 창에서 바꾼 것만 보낸다.
            let mut now = self.scene.setup();
            macro_rules! take { ($($f:ident).+) => { if s.$($f).+ != base.$($f).+ { now.$($f).+ = s.$($f).+.clone(); } } }
            take!(map); take!(background); take!(size); take!(unit); take!(trim); take!(grid.kind); take!(grid.show); take!(grid.cell);
            self.send(ClientMsg::Setup(Box::new(now)));
        }
        self.library.setup = (!close && !apply).then_some((base, s));
        // 맵 설정에서 연 라이브러리는 함께 닫는다.
        if (close || apply) && matches!(self.library.slot, Slot::Front | Slot::Back) { (self.library.open, self.library.slot) = (false, Slot::Free); }
    }
}

fn big_number(ui: &mut Ui, w: f32, v: DragValue) -> Response {
    ui.scope(|ui| {
        ui.style_mut().text_styles.insert(TextStyle::Button, FontId::proportional(17.0));
        ui.add_sized([w, 36.0], v)
    }).inner
}

/// 이름과 설명을 왼쪽에, 조작을 오른쪽에 둔 한 줄.
fn option(ui: &mut Ui, name: &str, about: &str, add: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            ui.label(RichText::new(name).font(bold(14.5)).color(TEXT));
            ui.label(muted(about));
        });
        ui.with_layout(Layout::right_to_left(Align::Center), add);
    });
}
