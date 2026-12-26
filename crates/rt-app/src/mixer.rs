//! 소리 서랍: 지금 나는 소리와 음원 목록.
use crate::{assets::Purpose, props::clock, sound::{Cmd, Play}, table::Table, theme::*};
use eframe::egui::{self, *};
use rt_core::{campaign::Track, table::{AssetHash, Player}};
use rt_net::proto::*;
use std::time::{Duration, Instant};

/// 음량을 끄는 동안의 상태. 호스트의 응답이 손잡이를 되돌리지 않게 한다.
pub struct Mixing { pub asset: AssetHash, sent: Instant, moved: Instant, waiting: bool }
impl Mixing { pub fn holds(&self, h: AssetHash) -> bool { self.asset == h && self.moved.elapsed() < Duration::from_millis(600) } }

/// 받은 뒤로 흐른 시간까지 더한 재생 위치.
pub fn position(p: &Playing, since: Instant) -> f32 {
    let t = if p.paused { p.at } else { p.at + since.elapsed().as_secs_f32() };
    if p.repeat && p.secs > 0.0 { t % p.secs } else { t.min(p.secs) }
}

/// 파형. 누르거나 끌면 옮길 자리(0~1)를 돌려준다.
fn wave(ui: &mut Ui, size: Vec2, peaks: &[f32], at: f32, can: bool) -> Option<f32> {
    let (r, resp) = ui.allocate_exact_size(size, if can { Sense::click_and_drag() } else { Sense::hover() });
    named(ui, "파형", r);
    let held = (resp.dragged() || resp.drag_stopped() || resp.clicked()).then(|| resp.interact_pointer_pos()).flatten().map(|p| ((p.x - r.min.x) / r.width()).clamp(0.0, 1.0));
    let now = held.unwrap_or(at);
    let p = ui.painter();
    p.rect_filled(r, 2.0, INK);
    let n = (r.width() / 3.0) as usize;
    for i in 0..n {
        let k = i as f32 / n as f32;
        let v = if peaks.is_empty() { 0.08 } else { peaks[(k * peaks.len() as f32) as usize].max(0.05) };
        let x = r.min.x + (i as f32 + 0.5) * 3.0;
        p.vline(x, Rangef::new(r.center().y - v * r.height() * 0.45, r.center().y + v * r.height() * 0.45), Stroke::new(2.0_f32, if k <= now { AMBER } else { EDGE }));
    }
    p.vline(r.min.x + now * r.width(), r.y_range(), Stroke::new(1.5_f32, TEXT));
    if can && resp.hovered() { ui.ctx().set_cursor_icon(CursorIcon::PointingHand); }
    if resp.clicked() || resp.drag_stopped() { held } else { None }
}

/// 좁은 음량 막대.
fn volume(ui: &mut Ui, v: &mut f32, w: f32, name: &str) -> Response {
    ui.spacing_mut().slider_width = w;
    let r = ui.add(Slider::new(v, 0.0..=1.0).show_value(false));
    named(ui, name, r.rect);
    r.on_hover_text("볼륨 조절")
}

impl Table {
    /// 지금 나야 하는 소리를 재생 스레드에 알린다.
    pub fn sync_sound(&mut self, ctx: &egui::Context) {
        let list = self.playing.clone();
        let v = list.into_iter().filter_map(|(p, since)| Some(Play { hash: p.asset, bytes: self.sound_bytes(ctx, p.asset)?, at: p.at, since, secs: p.secs, paused: p.paused, effect: p.effect, repeat: p.repeat, volume: p.volume })).collect();
        self.sound.send(Cmd::Sync(v));
    }

    fn mix(&mut self, ctx: &egui::Context, h: AssetHash, v: f32) {
        if let Some(t) = self.gm.tracks.iter_mut().find(|t| t.asset == h) { t.volume = v; }
        if let Some((p, _)) = self.playing.iter_mut().find(|p| p.0.asset == h) { p.volume = v; }
        let sent = self.mixing.as_ref().filter(|m| m.asset == h).map(|m| m.sent).unwrap_or_else(|| Instant::now() - Duration::from_secs(1));
        self.mixing = Some(Mixing { asset: h, sent, moved: Instant::now(), waiting: true });
        self.sync_sound(ctx);
    }
    /// 끄는 동안에는 가끔씩만, 손을 떼면 마지막 값을 보낸다.
    pub fn flush_mix(&mut self, ctx: &egui::Context) {
        let Some(m) = self.mixing.as_mut().filter(|m| m.waiting) else { return };
        if m.sent.elapsed() < Duration::from_millis(90) { return ctx.request_repaint_after(Duration::from_millis(90)); }
        (m.sent, m.waiting) = (Instant::now(), false);
        let t = self.gm.tracks.iter().find(|t| t.asset == m.asset).cloned();
        if let Some(t) = t { self.send(ClientMsg::SetTrack(t)); }
    }

    pub fn sound_tab(&mut self, ui: &mut Ui, me: &Player) {
        ui.spacing_mut().item_spacing.y = 4.0;
        for effect in [false, true] {
            if effect { ui.add_space(12.0); }
            self.now_playing(ui, me, effect);
            if me.gm { self.track_list(ui, effect); }
        }
        ui.add_space(8.0);
        section(ui, "내 화면과 소리");
        let before = self.prefs;
        for (v, n) in [(&mut self.prefs.music, "음악"), (&mut self.prefs.effect, "효과음"), (&mut self.prefs.dice, "주사위")] {
            ui.horizontal(|ui| {
                ui.add_sized([44.0, 20.0], Label::new(n));
                volume(ui, v, 150.0, n);
                ui.label(muted(format!("{:.0}%", *v * 100.0)));
                if n == "주사위" {
                    let mute = &mut self.prefs.dice_mute;
                    if icon_button(ui, if *mute { Icon::Mute } else { Icon::Speaker }, if *mute { "주사위 소리 켜기" } else { "주사위 음소거" }, *mute).clicked() { *mute = !*mute; }
                }
            });
        }
        ui.horizontal(|ui| {
            ui.add_sized([44.0, 20.0], Label::new("진하기"));
            ui.spacing_mut().slider_width = 150.0;
            ui.add(Slider::new(&mut self.prefs.glass, 0.3..=1.0).show_value(false)).on_hover_text("낮추면 메뉴와 창 뒤로 맵이 더 비칩니다");
            ui.label(muted(format!("{:.0}%", self.prefs.glass * 100.0)));
        });
        ui.checkbox(&mut self.prefs.weather, "날씨 효과 보기");
        ui.label(muted("여기 있는 것은 내 PC에만 적용됩니다."));
        if self.prefs != before { self.sound.send(self.prefs.volume()); }
    }

    fn now_playing(&mut self, ui: &mut Ui, me: &Player, effect: bool) {
        title(ui, if effect { "지금 나는 효과음" } else { "지금 재생 중" });
        let list: Vec<(Playing, Instant)> = self.playing.iter().filter(|p| p.0.effect == effect).cloned().collect();
        if list.is_empty() { ui.label(muted(if effect { "없음" } else { "재생 중인 음악이 없습니다" })); }
        for (p, since) in list {
            ui.push_id(("now", p.asset), |ui| {
                ui.allocate_ui_with_layout(vec2(ui.available_width(), 26.0), Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    if me.gm {
                        if icon_button(ui, Icon::Close, "정지", false).clicked() { self.send(ClientMsg::Sound(p.asset, SoundCmd::Stop)); }
                        let mut v = p.volume;
                        if volume(ui, &mut v, 84.0, "지금 음량").changed() { self.mix(ui.ctx(), p.asset, v); }
                        let (r, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
                        icon(ui.painter(), r, Icon::Speaker, MUTED);
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| ui.add(Label::new(RichText::new(&p.name).font(bold(13.5)).color(TEXT)).truncate()));
                });
                let at = position(&p, since);
                let bytes = self.sound_bytes(ui.ctx(), p.asset);
                ui.horizontal(|ui| {
                    let w = (ui.available_width() - 92.0).max(80.0);
                    let peaks = self.assets.wave(ui.ctx(), p.asset, bytes);
                    let to = wave(ui, vec2(w, 34.0), peaks, if p.secs > 0.0 { at / p.secs } else { 0.0 }, me.gm);
                    if let Some(k) = to { self.send(ClientMsg::Sound(p.asset, SoundCmd::Seek(k * p.secs))); }
                    ui.label(RichText::new(format!("{} / {}", time(at), time(p.secs))).size(12.0).color(if p.paused { MUTED } else { TEXT }));
                });
            });
            if !p.paused { ui.ctx().request_repaint_after(Duration::from_millis(100)); }
        }
    }

    fn track_list(&mut self, ui: &mut Ui, effect: bool) {
        ui.add_space(4.0);
        ui.allocate_ui_with_layout(vec2(ui.available_width(), 26.0), Layout::right_to_left(Align::Center), |ui| {
            let what = if effect { "효과음 추가" } else { "음악 추가" };
            if icon_button(ui, Icon::Plus, what, false).on_hover_text("mp3, ogg, wav, flac, m4a").clicked() { self.assets.pick(ui.ctx(), Purpose::Audio { effect: Some(effect) }); }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| ui.label(muted(if effect { "효과음 목록" } else { "음악 목록" })));
        });
        let tracks: Vec<Track> = self.gm.tracks.iter().filter(|t| t.effect == effect).cloned().collect();
        if tracks.is_empty() { ui.label(muted("오른쪽 +를 누르거나 파일을 끌어다 놓으세요.")); }
        for t in tracks {
            let now = self.playing.iter().find(|p| p.0.asset == t.asset).map(|p| p.0.clone());
            let r = Frame::none().inner_margin(Margin { left: 9.0, right: 0.0, top: 4.0, bottom: 4.0 }).show(ui, |ui| ui.push_id(t.asset, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing = vec2(3.0, 1.0);
                ui.add(Label::new(RichText::new(&t.name).size(13.5).color(if now.is_some() { TEXT } else { MUTED })).truncate());
                ui.horizontal(|ui| {
                    let on = now.is_some();
                    if icon_button(ui, if on { Icon::Stop } else { Icon::Play }, if on { "정지" } else { "재생" }, on).clicked() { self.send(ClientMsg::Sound(t.asset, if on { SoundCmd::Stop } else { SoundCmd::Play })); }
                    if icon_button(ui, Icon::Loop, if t.repeats() { "반복 해제" } else { "반복 재생" }, t.repeats()).clicked() { self.send(ClientMsg::SetTrack(Track { repeat: Some(!t.repeats()), ..t.clone() })); }
                    let mut v = t.volume;
                    let w = (ui.available_width() - 40.0).max(60.0);
                    if volume(ui, &mut v, w, &format!("{} 음량", t.name)).changed() { self.mix(ui.ctx(), t.asset, v); }
                    let b = icon_button(ui, Icon::Dots, "추가 설정", false);
                    let id = ui.make_persistent_id("more");
                    if b.clicked() { ui.memory_mut(|m| m.toggle_popup(id)); }
                    popup_below_widget(ui, id, &b, PopupCloseBehavior::CloseOnClickOutside, |ui| {
                        ui.set_min_width(170.0);
                        let mut done = false;
                        if let Some(n) = &now {
                            if ui.button(if n.paused { "이어서 재생" } else { "잠시 멈춤" }).clicked() { self.send(ClientMsg::Sound(t.asset, if n.paused { SoundCmd::Resume } else { SoundCmd::Pause })); done = true; }
                            if ui.button("처음부터").clicked() { self.send(ClientMsg::Sound(t.asset, SoundCmd::Seek(0.0))); done = true; }
                        }
                        ui.horizontal(|ui| {
                            ui.label("이름");
                            let (h, n) = self.side.track_name.get_or_insert_with(|| (t.asset, t.name.clone()));
                            if *h != t.asset { (*h, *n) = (t.asset, t.name.clone()); }
                            if ui.add(TextEdit::singleline(n).char_limit(80).desired_width(120.0)).lost_focus() && !n.trim().is_empty() && *n != t.name { let name = n.clone(); self.send(ClientMsg::SetTrack(Track { name, ..t.clone() })); }
                        });
                        if ui.button(if effect { "음악으로 옮기기" } else { "효과음으로 옮기기" }).clicked() { self.send(ClientMsg::SetTrack(Track { effect: !effect, repeat: None, ..t.clone() })); done = true; }
                        if danger(ui, "삭제").clicked() { self.send(ClientMsg::RemoveTrack(t.asset)); done = true; }
                        if done { ui.memory_mut(|m| m.close_popup()); }
                    });
                });
            })).response.rect;
            if now.is_some() { ui.painter().rect_filled(Rect::from_min_size(r.min, vec2(3.0, r.height())), 0.0, AMBER); }
            ui.painter().hline(r.x_range(), r.max.y + 1.0, Stroke::new(1.0_f32, EDGE));
        }
    }
}

fn time(s: f32) -> String { clock(s.floor()).trim_start_matches('0').replacen(':', if s < 60.0 { "0:" } else { ":" }, 1) }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_read_naturally() {
        assert_eq!([0.4, 9.0, 61.5, 600.0, 3661.0].map(time), ["0:00", "0:09", "1:01", "10:00", "1:01:01"]);
        let p = Playing { asset: [0; 32], name: String::new(), effect: false, secs: 10.0, at: 9.0, paused: false, repeat: true, volume: 1.0 };
        let ago = Instant::now() - Duration::from_secs(2);
        assert!((0.9..1.3).contains(&position(&p, ago)) && position(&Playing { repeat: false, ..p.clone() }, ago) == 10.0 && position(&Playing { paused: true, ..p }, ago) == 9.0);
    }
}
