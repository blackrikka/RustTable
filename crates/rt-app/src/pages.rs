//! 페이지 관리. GM이 페이지를 준비하고, 누가 무엇을 보는지 정한다.
use crate::{assets::{Img, Purpose}, table::Table, theme::*};
use eframe::egui::*;
use rt_core::table::{ItemId, Player, Scene};
use rt_net::proto::ClientMsg;

pub fn page_name(n: &str) -> &str { if n.is_empty() { "이름 없는 페이지" } else { n } }

impl Table {
    pub fn pages_tab(&mut self, ui: &mut Ui, me: &Player) {
        let pages = self.gm.pages.clone();
        ui.horizontal(|ui| {
            if ui.button("새 페이지").on_hover_text("만들면 나만 먼저 옮겨 가서 준비합니다").clicked() { self.send(ClientMsg::AddPage(Box::new(Scene::named(&format!("페이지 {}", pages.len() + 1))))); }
            if ui.button("dd2vtt 가져오기").on_hover_text("Dungeondraft 등에서 내보낸 맵을 벽, 문, 조명까지 불러옵니다").clicked() { self.assets.pick(ui.ctx(), Purpose::Vtt); }
        });
        ui.label(muted("카드를 누르면 나만 그 페이지로 갑니다."));
        for pg in &pages {
            let here: Vec<&Player> = self.players.iter().filter(|p| self.gm.places.get(&p.name) == Some(&pg.id)).collect();
            let mine = pg.id == self.page;
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 76.0), Sense::click());
            resp.widget_info(|| WidgetInfo::selected(WidgetType::Button, true, mine, page_name(&pg.name)));
            let p = ui.painter().clone();
            p.rect(r, 2.0, if mine { RAISED } else { glass(INK) }, Stroke::new(1.0_f32, if mine { AMBER } else if resp.hovered() { MUTED } else { EDGE }));
            let pic = Rect::from_min_size(r.min + vec2(6.0, 6.0), vec2(84.0, 64.0));
            p.rect_filled(pic, 1.0, FIELD);
            if let Some(h) = pg.image {
                if let Img::Ready(t) = self.assets.thumb(ui.ctx(), h) {
                    let s = t.size_vec2();
                    let k = (pic.width() / s.x).max(pic.height() / s.y);
                    p.image(t.id(), pic, Rect::from_center_size(pos2(0.5, 0.5), vec2(pic.width() / (s.x * k), pic.height() / (s.y * k))), Color32::WHITE);
                }
            }
            let clip = p.with_clip_rect(Rect::from_min_max(r.min, pos2(r.max.x - 34.0, r.max.y)));
            clip.text(pos2(pic.max.x + 10.0, r.min.y + 7.0), Align2::LEFT_TOP, page_name(&pg.name), bold(14.5), TEXT);
            // 이 페이지를 보고 있는 사람들.
            let mut x = pic.max.x + 10.0;
            for q in &here {
                let g = p.layout_no_wrap(q.name.clone(), FontId::proportional(11.5), if q.gm { INK } else { TEXT });
                let b = Rect::from_min_size(pos2(x, r.min.y + 28.0), g.size() + vec2(10.0, 3.0));
                p.with_clip_rect(r).rect_filled(b, 7.0, if q.gm { AMBER } else { Color32::from_rgb(0x2f, 0x5b, 0x50) });
                p.with_clip_rect(r).galley(b.min + vec2(5.0, 1.0), g, TEXT);
                x = b.max.x + 4.0;
            }
            if here.is_empty() { clip.text(pos2(x, r.min.y + 28.0), Align2::LEFT_TOP, "보는 사람 없음", FontId::proportional(11.5), MUTED); }
            let mut inner = ui.new_child(UiBuilder::new().id_salt(("page", pg.id)).max_rect(Rect::from_min_max(pos2(pic.max.x + 8.0, r.max.y - 27.0), r.max - vec2(34.0, 4.0))).layout(Layout::left_to_right(Align::Center)));
            if self.gm.active == pg.id && self.players.iter().all(|q| self.gm.places.get(&q.name) == Some(&pg.id)) { inner.label(RichText::new("모두 여기에 있음").size(12.0).color(GREEN_TEXT)); }
            else if inner.add(Button::new(RichText::new("모두 이리로").size(12.5))).on_hover_text("나와 플레이어가 모두 이 페이지를 봅니다").clicked() { self.send(ClientMsg::AllPage(pg.id)); }
            let mut dots = ui.new_child(UiBuilder::new().id_salt(("page_more", pg.id)).max_rect(Rect::from_min_size(pos2(r.max.x - 31.0, r.min.y + 4.0), Vec2::splat(26.0))));
            let b = icon_button(&mut dots, Icon::Dots, &format!("{} 메뉴", page_name(&pg.name)), false);
            let id = dots.id().with("more");
            if b.clicked() { dots.memory_mut(|m| m.toggle_popup(id)); }
            popup_below_widget(&dots, id, &b, PopupCloseBehavior::CloseOnClick, |ui| {
                ui.set_min_width(110.0);
                if ui.button("복제").clicked() { self.send(ClientMsg::CopyPage(pg.id)); }
                if pages.len() > 1 && ui.button(RichText::new("삭제").color(RED_TEXT)).on_hover_text("되돌리기로 살릴 수 있습니다").clicked() { self.send(ClientMsg::RemovePage(pg.id)); }
            });
            if resp.clicked() && !mine { self.send(ClientMsg::LookPage(pg.id)); }
        }

        section(ui, "지금 보는 페이지");
        if self.side.page_name.as_ref().map(|n| n.0) != Some(self.page) { self.side.page_name = Some((self.page, self.scene.name.clone())); }
        let n = &mut self.side.page_name.as_mut().unwrap().1;
        if ui.add(TextEdit::singleline(n).hint_text("페이지 이름").char_limit(40).desired_width(f32::INFINITY)).changed() {
            let n = n.clone();
            self.scene.name = n.clone();
            self.send(ClientMsg::RenamePage(self.page, n));
        }

        section(ui, "플레이어가 보는 페이지");
        let mut names: Vec<(String, bool)> = self.players.iter().filter(|p| !p.gm).map(|p| (p.name.clone(), true)).collect();
        for n in &self.gm.roster { if !names.iter().any(|x| x.0 == *n) && *n != me.name { names.push((n.clone(), false)); } }
        if names.is_empty() { ui.label(muted("아직 들어온 플레이어가 없습니다.")); }
        for (name, online) in names {
            let at = self.gm.places.get(&name).copied().unwrap_or(self.gm.active);
            ui.allocate_ui_with_layout(vec2(ui.available_width(), 28.0), Layout::right_to_left(Align::Center), |ui| {
                let label = |id: ItemId| pages.iter().find(|p| p.id == id).map_or("?", |p| page_name(&p.name)).to_string();
                ComboBox::from_id_salt(("place", &name)).width(130.0).truncate().selected_text(label(at)).show_ui(ui, |ui| for p in &pages {
                    if ui.selectable_label(p.id == at, page_name(&p.name)).clicked() && p.id != at { self.send(ClientMsg::SendPage(name.clone(), Some(p.id))); }
                });
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.add(Label::new(RichText::new(&name).color(if online { TEXT } else { MUTED })).truncate());
                    if !online { ui.label(muted("나감")); }
                });
            });
        }
    }
}
