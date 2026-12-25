//! 채팅과 주사위.
use crate::{table::Table, theme::*};
use eframe::egui::{text::LayoutJob, *};
use rt_core::{dice::{Grade, Outcome, Roll}, table::{ItemId, Player}};
use rt_net::proto::*;

#[derive(Default)]
pub struct Chat {
    input: String,
    pub secret: bool,
    /// 주사위 버튼에 붙는 개수와 보정치.
    extra: u32,
    bonus: i32,
    pub focus: bool,
    /// 이 시트의 캐릭터로 말한다. 없으면 참가자 이름으로 말한다.
    pub speaker: Option<ItemId>,
    /// 접어 둔 동안 온 메시지 수.
    pub unread: usize,
}

impl Table {
    pub fn show_chat(&mut self, ui: &mut Ui, me: &Player) {
        TopBottomPanel::bottom("chat_input").frame(Frame::none().inner_margin(Margin { top: 8.0, ..Margin::ZERO })).show_separator_line(false).show_inside(ui, |ui| {
            // 글자를 치지 않고 2d6+3 같은 굴림을 만들 수 있게 한다.
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let step = |ui: &mut Ui, s: &str| ui.add_sized([28.0, 28.0], Button::new(RichText::new(s).font(bold(15.0)))).clicked();
                let show = |ui: &mut Ui, s: String| ui.add_sized([30.0, 28.0], Label::new(RichText::new(s).font(bold(15.0)).color(AMBER)));
                ui.label(muted("개수"));
                if step(ui, "−") { self.chat.extra = self.chat.extra.saturating_sub(1); }
                show(ui, (self.chat.extra + 1).to_string());
                if step(ui, "+") { self.chat.extra = (self.chat.extra + 1).min(19); }
                ui.add_space(4.0);
                ui.label(muted("보정"));
                if step(ui, "− ") { self.chat.bonus = (self.chat.bonus - 1).max(-99); }
                show(ui, format!("{:+}", self.chat.bonus));
                if step(ui, "+ ") { self.chat.bonus = (self.chat.bonus + 1).min(99); }
            });
            let w = (ui.available_width() - 3.0 * 4.0) / 4.0;
            for row in [[4, 6, 8, 10], [12, 20, 100, 0]] {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    for d in row {
                        if d == 0 {
                            let last = self.last_roll();
                            if ui.add_enabled(last.is_some(), Button::new(RichText::new("다시").font(bold(16.0))).min_size(vec2(w, 40.0))).on_hover_text("내 마지막 굴림을 그대로 다시 굴립니다 (R)").clicked() { self.reroll(); }
                        } else if ui.add_sized([w, 40.0], Button::new(RichText::new(format!("d{d}")).font(bold(17.0)))).clicked() {
                            let mut expr = format!("{}d{d}", self.chat.extra + 1);
                            if self.chat.bonus != 0 { expr += &format!("{:+}", self.chat.bonus); }
                            let secret = self.chat.secret;
                            self.speak(ClientMsg::Roll { label: String::new(), expr, secret });
                        }
                    }
                });
            }
            ui.horizontal(|ui| {
                ui.checkbox(&mut self.chat.secret, if me.gm { "비밀 굴림 (나만 보기)" } else { "비밀 굴림 (GM만 보기)" });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.checkbox(&mut self.prefs.dice_3d, "3D"));
            });
            if self.chat.speaker.is_some_and(|id| !self.sheets.iter().any(|s| s.id == id)) { self.chat.speaker = None; }
            ui.horizontal(|ui| {
                ui.label(muted("말하는 사람"));
                let own = format!("{} (나)", me.name);
                let now = self.sheets.iter().find(|s| Some(s.id) == self.chat.speaker).map_or(own.clone(), |s| s.name.clone());
                ComboBox::from_id_salt("speaker").width(ui.available_width()).selected_text(RichText::new(now).font(bold(14.0)).color(if self.chat.speaker.is_some() { AMBER } else { TEXT })).show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.chat.speaker, None, own);
                    for s in &self.sheets { ui.selectable_value(&mut self.chat.speaker, Some(s.id), &s.name); }
                });
            });
            let r = ui.add(TextEdit::singleline(&mut self.chat.input).hint_text("메시지 또는 /r 2d6+3").desired_width(f32::INFINITY).margin(Margin::symmetric(8.0, 8.0)))
                .on_hover_text("/r 2d20kh1  유리\n/r 1d10!  폭발\n/r 5d10>=8  성공 개수\ncc<=65  CoC 판정, cc(1)<=65 보너스, cc(-1)<=65 페널티\n/gr 1d20  비밀 굴림\n/w 이름 할 말  귓속말");
            if std::mem::take(&mut self.chat.focus) { r.request_focus(); }
            if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                r.request_focus();
                self.submit();
            }
        });
        CentralPanel::default().frame(Frame::none()).show_inside(ui, |ui| {
            ScrollArea::vertical().auto_shrink(false).stick_to_bottom(true).show(ui, |ui| {
                for e in &self.log {
                    // 3D 주사위가 멈추기 전에는 결과를 미리 알려 주지 않는다.
                    let rolling = matches!(&e.body, ChatBody::Roll { seed, .. } if self.throws.iter().any(|t| t.0 == *seed && !t.1.settled()));
                    entry(ui, e, me, rolling);
                }
            });
        });
    }

    /// 고른 캐릭터가 있으면 그 캐릭터의 말과 굴림으로 바꿔 보낸다.
    fn speak(&self, m: ClientMsg) {
        self.send(match (m, self.chat.speaker) {
            (ClientMsg::Say(t), Some(id)) => ClientMsg::SayAs(id, t),
            (ClientMsg::Roll { label, expr, secret }, Some(sheet)) => ClientMsg::RollAs { sheet, label, expr, secret },
            (m, _) => m,
        });
    }

    fn last_roll(&self) -> Option<(String, String)> {
        let me = self.my_name()?;
        self.log.iter().rev().find_map(|e| match &e.body { ChatBody::Roll { label, roll, .. } if e.from == me => Some((label.clone(), roll.expr.clone())), _ => None })
    }
    pub fn reroll(&mut self) {
        if let Some((label, expr)) = self.last_roll() { self.speak(ClientMsg::Roll { label, expr, secret: self.chat.secret }); }
    }

    fn submit(&mut self) {
        let text = self.chat.input.trim().to_string();
        if text.is_empty() { return; }
        match parse_input(&text, &self.players, self.chat.secret) {
            Ok(m) => { self.speak(m); self.chat.input.clear(); }
            // 고쳐서 다시 보낼 수 있게 입력은 그대로 둔다.
            Err(e) => self.toast(e),
        }
    }
}

fn entry(ui: &mut Ui, e: &ChatEntry, me: &Player, rolling: bool) {
    if let ChatBody::System(s) = &e.body {
        ui.label(muted(s));
        return;
    }
    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        let ink = if e.gm { RED_TEXT } else { GREEN_TEXT };
        ui.label(RichText::new(if e.speaker.is_empty() { &e.from } else { &e.speaker }).font(bold(14.0)).color(ink));
        if !e.speaker.is_empty() && e.speaker != e.from { ui.label(muted(&e.from)); }
        match &e.body {
            ChatBody::Whisper { to, .. } => { ui.label(RichText::new(format!("{to}에게 귓속말")).size(12.5).color(VIOLET_TEXT)); }
            ChatBody::Roll { label, secret, .. } => {
                if !label.is_empty() { ui.label(label); }
                if *secret { ui.label(RichText::new(if me.gm && !e.gm { "비밀 굴림" } else { "비밀 굴림 · 다른 사람은 못 봅니다" }).size(12.5).color(VIOLET_TEXT)); }
            }
            _ => {}
        }
    });
    match &e.body {
        ChatBody::Say(s) => { ui.add(Label::new(s).wrap()); }
        ChatBody::Whisper { text, .. } => { ui.add(Label::new(RichText::new(text).color(VIOLET_TEXT)).wrap()); }
        ChatBody::Roll { roll, .. } => roll_card(ui, roll, rolling),
        ChatBody::System(_) => {}
    }
}

fn roll_card(ui: &mut Ui, r: &Roll, rolling: bool) {
    Frame::none().fill(INK).rounding(2.0).inner_margin(Margin::symmetric(10.0, 7.0)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            let (tail, color) = match r.outcome {
                _ if rolling => ("굴리는 중", MUTED),
                Outcome::Sum => ("", TEXT),
                Outcome::Successes => ("개 성공", if r.total > 0 { GREEN_TEXT } else { RED_TEXT }),
                Outcome::Check(true) => ("성공", GREEN_TEXT),
                Outcome::Check(false) => ("실패", RED_TEXT),
                Outcome::Level(g) => (g.name(), match g { Grade::Critical => AMBER, Grade::Fumble => RED, Grade::Fail => RED_TEXT, _ => GREEN_TEXT }),
            };
            let total = if rolling { "?".to_string() } else { r.total.to_string() };
            ui.label(RichText::new(total).font(bold(26.0)).color(color));
            if !tail.is_empty() { ui.label(RichText::new(tail).font(bold(14.0)).color(color)); }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.add(Label::new(muted(&r.expr)).truncate()));
        });
        if rolling { ui.label(muted(" ")); return; }
        // 주사위를 아주 많이 굴리면 앞부분만 보여 준다.
        let cut: String = r.detail.chars().take(240).collect();
        let mut job = LayoutJob::default();
        // 제외한 눈은 괄호로 묶어 흐리게, 계산에 들어간 눈은 밝게 보여 준다.
        for (i, part) in cut.split('~').enumerate() {
            let dropped = i % 2 == 1;
            let text = if dropped { format!("({part})") } else { part.to_string() };
            job.append(&text, 0.0, TextFormat::simple(FontId::proportional(13.0), if dropped { MUTED.gamma_multiply(0.8) } else { TEXT }));
        }
        if cut.len() < r.detail.len() { job.append(" …", 0.0, TextFormat::simple(FontId::proportional(13.0), MUTED)); }
        ui.add(Label::new(job).wrap());
    });
}

/// 채팅 입력을 메시지로 바꾼다. 모르는 명령은 스크립트일 수 있으므로 호스트에 넘긴다.
fn parse_input(text: &str, players: &[Player], secret: bool) -> Result<ClientMsg, String> {
    // 코코포리아처럼 CC<=65 관찰력 이라고 바로 써도 굴린다.
    if let Some((head, rest)) = text.split_once("<=").filter(|(h, _)| h.get(..2).is_some_and(|h| h.eq_ignore_ascii_case("cc")) && h[2..].chars().all(|c| "()-+ 0123456789".contains(c))) {
        let (n, label) = rest.trim_start().split_once(char::is_whitespace).unwrap_or((rest.trim_start(), ""));
        return Ok(ClientMsg::Roll { label: label.trim().chars().take(40).collect(), expr: format!("{}<={n}", head.trim()), secret });
    }
    let Some(cmd) = text.strip_prefix('/') else { return Ok(ClientMsg::Say(text.into())) };
    let (word, rest) = cmd.split_once(char::is_whitespace).unwrap_or((cmd, ""));
    let rest = rest.trim();
    let roll = |secret| Ok(ClientMsg::Roll { label: String::new(), expr: rest.into(), secret });
    match word {
        "" => Err("명령 이름을 적어 주세요. 예: /r 2d6+3".into()),
        "r" | "roll" | "굴림" => roll(secret),
        "gr" | "비밀" => roll(true),
        "w" | "귓" | "귓속말" => {
            // 이름에 공백이 있을 수 있으므로 참가자 이름 중 가장 길게 맞는 것을 고른다.
            let hit = players.iter().filter_map(|p| {
                let t = rest.strip_prefix(p.name.as_str())?;
                (t.is_empty() || t.starts_with(char::is_whitespace)).then(|| (p, t.trim()))
            }).max_by_key(|(p, _)| p.name.len());
            match hit {
                Some((_, "")) => Err("보낼 내용이 없습니다".into()),
                Some((p, t)) => Ok(ClientMsg::Whisper { to: p.name.clone(), text: t.into() }),
                None => Err("귓속말은 /w 이름 할 말 로 보냅니다. 방에 있는 이름을 적어 주세요.".into()),
            }
        }
        _ => Ok(ClientMsg::Command { name: word.into(), args: rest.into() }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chat_commands() {
        let ps: Vec<Player> = ["리아", "리아 2세"].iter().enumerate().map(|(i, n)| Player { id: i as u32, name: n.to_string(), gm: false }).collect();
        let p = |s: &str, sec| parse_input(s, &ps, sec).map(|m| format!("{m:?}"));
        assert_eq!(p("안녕", false).unwrap(), r#"Say("안녕")"#);
        assert_eq!(p("/r 2d6 + 3", false).unwrap(), r#"Roll { label: "", expr: "2d6 + 3", secret: false }"#);
        assert_eq!(p("/굴림 d20", true).unwrap(), r#"Roll { label: "", expr: "d20", secret: true }"#);
        assert_eq!(p("/gr d20", false).unwrap(), r#"Roll { label: "", expr: "d20", secret: true }"#);
        assert_eq!(p("/w 리아 2세 조심해", false).unwrap(), r#"Whisper { to: "리아 2세", text: "조심해" }"#);
        assert_eq!(p("/w 리아 조심해", false).unwrap(), r#"Whisper { to: "리아", text: "조심해" }"#);
        assert_eq!(p("/공격 고블린 2", false).unwrap(), r#"Command { name: "공격", args: "고블린 2" }"#);
        assert_eq!(p("CC(1)<=65 관찰력", false).unwrap(), r#"Roll { label: "관찰력", expr: "CC(1)<=65", secret: false }"#);
        assert_eq!(p("cc 참조: a<=b", false).unwrap(), r#"Say("cc 참조: a<=b")"#);
        for bad in ["/w 리아", "/w 없음 안녕", "/"] { assert!(p(bad, false).is_err(), "{bad}"); }
    }
}
