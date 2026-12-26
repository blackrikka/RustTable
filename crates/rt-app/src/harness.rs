//! 자동 검증용 입력 재생기 (`--features harness`에서만 빌드된다).
//!
//! 스크립트 한 줄이 명령 하나다: `wait ms`, `click x y`, `rclick x y`, `drag x1 y1 x2 y2`, `hold x1 y1 x2 y2`(놓지 않음),
//! `text ...`, `key Enter`, `drop 경로`, `scroll x y 양`, `shot 경로`, `close`, `quit`.
//! `tap 글자`는 화면에서 그 글자를 찾아 누르고(`tap 글자#2`는 두 번째), `see 글자`는 보일 때까지 기다린다.
//! `clear`는 입력 칸을 비운다.
use crate::lobby::Lobby;
use eframe::egui::{self, *};
use std::{collections::VecDeque, sync::Mutex, time::{Duration, Instant}};

/// 아이콘처럼 글자가 없는 것들의 이름과 자리. 프레임마다 새로 적는다.
pub static NAMED: Mutex<Vec<(String, Pos2)>> = Mutex::new(vec![]);

#[derive(Default)]
pub struct Harness {
    /// 프레임마다 하나씩 넣을 이벤트 묶음과 명령.
    steps: VecDeque<Step>,
    until: Option<Instant>,
    /// 글자를 찾기 시작한 시각.
    since: Option<Instant>,
    shot: Option<String>,
    prefill: Vec<(String, String)>,
}

enum Step { Wait(u64), Events(Vec<egui::Event>), Down(Key, bool), Drop(String), Shot(String), Tap(String, u8), See(String), Close, Quit }

impl Harness {
    /// `--이름 값` 인자는 시작 화면을 채우고, `--script 파일`은 재생할 스크립트다.
    pub fn from_args() -> Self {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let mut h = Harness::default();
        for kv in args.chunks_exact(2) {
            let k = kv[0].trim_start_matches("--").to_string();
            if k == "script" { h.parse(&std::fs::read_to_string(&kv[1]).expect("script")); } else { h.prefill.push((k, kv[1].clone())); }
        }
        h
    }

    pub fn prefill(&self, l: &mut Lobby) {
        // 검증 중에 소리가 나지 않게 한다.
        (l.prefs.music, l.prefs.effect, l.prefs.dice, l.invite) = (0.0, 0.0, 0.0, false);
        for (k, v) in &self.prefill {
            match k.as_str() {
                "name" => l.name = v.clone(),
                "addr" => l.addr = v.clone(),
                "port" => l.port = v.parse().unwrap(),
                "local" => l.local_only = v == "1",
                "invite" => l.invite = v == "1",
                "room" => l.room = v.clone(),
                _ => panic!("모르는 인자: {k}"),
            }
        }
    }

    fn parse(&mut self, src: &str) {
        let ev = |e: Vec<egui::Event>| Step::Events(e);
        let button = |pos, pressed| egui::Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        for line in src.lines().filter(|l| !l.trim().is_empty()) {
            let (cmd, rest) = line.split_once(' ').unwrap_or((line, ""));
            let n: Vec<f32> = rest.split(' ').filter_map(|s| s.parse().ok()).collect();
            let s = &mut self.steps;
            match cmd {
                "wait" => s.push_back(Step::Wait(n[0] as u64)),
                "click" => {
                    let p = pos2(n[0], n[1]);
                    s.extend([ev(vec![egui::Event::PointerMoved(p)]), ev(vec![button(p, true)]), ev(vec![button(p, false)]), Step::Wait(80)]);
                }
                "rclick" => {
                    let p = pos2(n[0], n[1]);
                    let b = |pressed| ev(vec![egui::Event::PointerButton { pos: p, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE }]);
                    s.extend([ev(vec![egui::Event::PointerMoved(p)]), b(true), b(false), Step::Wait(120)]);
                }
                "drag" | "hold" => {
                    let (a, b) = (pos2(n[0], n[1]), pos2(n[2], n[3]));
                    s.extend([ev(vec![egui::Event::PointerMoved(a)]), ev(vec![button(a, true)])]);
                    for i in 1..=20 { s.extend([ev(vec![egui::Event::PointerMoved(a.lerp(b, i as f32 / 20.0))]), Step::Wait(16)]); }
                    if cmd == "drag" { s.push_back(ev(vec![button(b, false)])); }
                }
                "scroll" => s.push_back(ev(vec![egui::Event::PointerMoved(pos2(n[0], n[1])), egui::Event::MouseWheel { unit: MouseWheelUnit::Point, delta: vec2(0.0, n[2]), modifiers: Modifiers::NONE }])),
                "text" => s.push_back(ev(vec![egui::Event::Text(rest.into())])),
                "key" => {
                    let (modifiers, name) = match rest.strip_prefix("Ctrl+") { Some(n) => (Modifiers::COMMAND | Modifiers::CTRL, n), None => (Modifiers::NONE, rest) };
                    let key = Key::from_name(name).expect("key");
                    for pressed in [true, false] {
                        s.push_back(ev(vec![egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers }]));
                    }
                }
                // 누르고 있기: `press W 400`
                "press" => {
                    let (k, ms) = rest.split_once(' ').unwrap();
                    let key = Key::from_name(k).expect("key");
                    s.extend([Step::Down(key, true), Step::Wait(ms.parse().unwrap()), Step::Down(key, false)]);
                }
                "dclick" => {
                    let p = pos2(n[0], n[1]);
                    s.push_back(ev(vec![egui::Event::PointerMoved(p)]));
                    for b in [true, false, true, false] { s.push_back(ev(vec![button(p, b)])); }
                    s.push_back(Step::Wait(100));
                }
                "drop" => s.push_back(Step::Drop(rest.into())),
                "shot" => s.extend([Step::Wait(150), Step::Shot(rest.into()), Step::Wait(150)]),
                // `tap2`는 두 번, `rtap`은 오른쪽으로 누른다.
                "tap" | "tap2" | "rtap" => s.extend([Step::Tap(rest.into(), match cmd { "tap2" => 2, "rtap" => 3, _ => 1 }), Step::Wait(150)]),
                "see" => s.push_back(Step::See(rest.into())),
                "clear" => s.push_back(ev(vec![egui::Event::Key { key: Key::A, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::COMMAND }, egui::Event::Key { key: Key::Backspace, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }])),
                "close" => s.push_back(Step::Close),
                "quit" => s.push_back(Step::Quit),
                _ => panic!("모르는 명령: {line}"),
            }
        }
    }

    pub fn feed(&mut self, raw: &mut RawInput) {
        raw.focused = true;
        // 실제 마우스가 끼어들지 않게 한다.
        raw.events.retain(|e| matches!(e, egui::Event::Screenshot { .. }));
        if self.until.is_some_and(|t| Instant::now() < t) { return; }
        self.until = None;
        match self.steps.front_mut() {
            Some(Step::Wait(ms)) => self.until = Some(Instant::now() + Duration::from_millis(*ms)),
            Some(Step::Events(e)) => raw.events.append(e),
            Some(Step::Down(key, pressed)) => raw.events.push(egui::Event::Key { key: *key, physical_key: None, pressed: *pressed, repeat: false, modifiers: Modifiers::NONE }),
            Some(Step::Drop(p)) => raw.dropped_files.push(DroppedFile { path: Some(std::mem::take(p).into()), ..Default::default() }),
            // 화면에 명령을 내리는 단계는 after_frame에서 처리한다.
            _ => return,
        }
        self.steps.pop_front();
    }

    pub fn after_frame(&mut self, ctx: &egui::Context) {
        ctx.request_repaint();
        let named = std::mem::take(&mut *NAMED.lock().unwrap());
        for e in ctx.input(|i| i.events.clone()) {
            if let (egui::Event::Screenshot { image, .. }, Some(p)) = (e, self.shot.take()) {
                let raw = image.pixels.iter().flat_map(|c| c.to_array()).collect();
                image::RgbaImage::from_raw(image.width() as u32, image.height() as u32, raw).unwrap().save(p).unwrap();
            }
        }
        if self.until.is_some() || self.shot.is_some() { return; }
        if let Some(Step::Tap(s, _) | Step::See(s)) = self.steps.front() {
            let (label, nth) = s.rsplit_once('#').and_then(|(l, n)| Some((l, n.parse::<usize>().ok()?))).unwrap_or((s, 1));
            let since = *self.since.get_or_insert_with(Instant::now);
            let Some(at) = find(ctx, label).into_iter().chain(named.iter().filter(|n| n.0 == label).map(|n| n.1)).nth(nth - 1) else {
                if since.elapsed() > Duration::from_secs(15) { eprintln!("화면에서 찾지 못함: {s}"); std::process::exit(3); }
                return;
            };
            self.since = None;
            if let Some(Step::Tap(_, how)) = self.steps.pop_front() {
                let button = |pressed| egui::Event::PointerButton { pos: at, button: if how == 3 { PointerButton::Secondary } else { PointerButton::Primary }, pressed, modifiers: Modifiers::NONE };
                for _ in 0..how.min(2).max(1) - u8::from(how == 3) { for e in [button(false), button(true)] { self.steps.push_front(Step::Events(vec![e])); } }
                self.steps.push_front(Step::Events(vec![egui::Event::PointerMoved(at)]));
            }
            return;
        }
        match self.steps.front() {
            Some(Step::Shot(p)) => {
                self.shot = Some(p.clone());
                ctx.send_viewport_cmd(ViewportCommand::Screenshot);
            }
            Some(Step::Close) => ctx.send_viewport_cmd(ViewportCommand::Close),
            Some(Step::Quit) => std::process::exit(0),
            _ => return,
        }
        self.steps.pop_front();
    }
}

/// 화면에 그려진 글자의 가운데 위치들. 위에 있는 층이 먼저다.
fn find(ctx: &egui::Context, label: &str) -> Vec<Pos2> {
    fn walk(s: &Shape, clip: Rect, label: &str, out: &mut Vec<Pos2>) {
        match s {
            Shape::Vec(v) => for s in v { walk(s, clip, label, out) },
            Shape::Text(t) if t.galley.text() == label => {
                let c = t.galley.rect.translate(t.pos.to_vec2()).center();
                if clip.contains(c) { out.push(c); }
            }
            _ => {}
        }
    }
    let layers: Vec<LayerId> = ctx.memory(|m| m.layer_ids().collect());
    let mut out = vec![];
    ctx.graphics(|g| for l in layers.iter().rev() {
        for e in g.get(*l).into_iter().flat_map(|l| l.all_entries()) { walk(&e.shape, e.clip_rect, label, &mut out); }
    });
    out
}
