//! 느린 회선, 바쁜 디스크, 큰 세션에서도 채팅과 핑이 밀리지 않는지 잰다.
use rt_core::{draw::*, table::*};
use rt_net::{client::*, proto::*, server::*};
use std::{io::{ErrorKind, Read, Write}, net::{TcpListener, TcpStream}, sync::{atomic::{AtomicBool, Ordering::Relaxed}, mpsc, Arc, Mutex}, thread, time::{Duration, Instant}};

struct Temp(std::path::PathBuf);
impl Temp { fn new(n: &str) -> Temp { let p = std::env::temp_dir().join(format!("rusttable-lat-{n}-{}", std::process::id())); std::fs::create_dir_all(&p).unwrap(); Temp(p) } }
impl Drop for Temp { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); } }

fn host(dir: Option<&Temp>) -> Host {
    Host::start(HostConfig { room: "시험방".into(), port: 0, password: "".into(), max_players: 4, local_only: true, file: dir.map(|d| d.0.join("방.rtable")), invite: false, library: dir.map(|d| d.0.join(rt_net::library::FILE)) }).unwrap()
}
fn login(h: &Host, port: u16, name: &str, gm: bool) -> Client {
    let c = Client::connect(Login { addr: format!("127.0.0.1:{port}"), name: name.into(), password: "".into(), gm_key: gm.then(|| h.gm_key.clone()) }, || {}).unwrap();
    until(&c, |e| matches!(e, Event::Msg(ServerMsg::Welcome { .. })));
    c
}
fn until(c: &Client, mut f: impl FnMut(&Event) -> bool) {
    let end = Instant::now() + Duration::from_secs(40);
    loop {
        let e = c.events.recv_timeout(end.saturating_duration_since(Instant::now())).expect("시간 초과");
        if let Event::Closed(w) = &e { panic!("끊김: {w}"); }
        if f(&e) { return; }
    }
}

/// 켜고 끌 수 있는 회선. `Cut`은 끊고, `Freeze`는 끊긴 줄 모르게 아무것도 흐르지 않게 한다.
#[derive(Clone, Copy, PartialEq)]
enum Line { Open, Cut, Freeze }

fn switchable_link(to: u16) -> (u16, Arc<Mutex<Line>>) {
    let (l, line) = (TcpListener::bind("127.0.0.1:0").unwrap(), Arc::new(Mutex::new(Line::Open)));
    let (port, state) = (l.local_addr().unwrap().port(), line.clone());
    thread::spawn(move || for a in l.incoming().flatten() {
        if *state.lock().unwrap() != Line::Open { continue; }
        let b = TcpStream::connect(("127.0.0.1", to)).unwrap();
        // 얼어붙었던 연결은 회선이 돌아와도 다시 흐르지 않는다.
        let dead = Arc::new(AtomicBool::new(false));
        for (mut r, mut w) in [(a.try_clone().unwrap(), b.try_clone().unwrap()), (b, a)] {
            r.set_read_timeout(Some(Duration::from_millis(20))).unwrap();
            let (state, dead) = (state.clone(), dead.clone());
            thread::spawn(move || {
                let mut buf = [0u8; 4096];
                loop {
                    match *state.lock().unwrap() {
                        Line::Cut => { let _ = w.shutdown(std::net::Shutdown::Both); let _ = r.shutdown(std::net::Shutdown::Both); return }
                        Line::Freeze => dead.store(true, Relaxed),
                        Line::Open => {}
                    }
                    match r.read(&mut buf) {
                        // 얼어붙은 회선은 끊겼다는 것도 전하지 못한다.
                        Ok(0) if dead.load(Relaxed) => { thread::sleep(Duration::from_secs(20)); return }
                        Ok(0) => { let _ = w.shutdown(std::net::Shutdown::Both); return }
                        Ok(n) => if !dead.load(Relaxed) && w.write_all(&buf[..n]).is_err() { return },
                        Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
                        Err(_) => return,
                    }
                }
            });
        }
    });
    (port, line)
}

#[test]
fn a_broken_link_comes_back_by_itself() {
    let h = host(None);
    let gm = login(&h, h.port, "마스터", true);
    let (port, line) = switchable_link(h.port);
    let a = login(&h, port, "리아", false);
    let missing = noise(300_000);
    let hash = rt_net::hash_asset(&missing);
    a.send(ClientMsg::WantAsset(hash));
    a.send(ClientMsg::Say("앞".into()));
    until(&a, |e| matches!(e, Event::Msg(ServerMsg::Chat(ChatEntry { body: ChatBody::Say(s), .. })) if s == "앞"));
    *line.lock().unwrap() = Line::Cut;
    until(&a, |e| matches!(e, Event::Lost));
    gm.send(ClientMsg::Say("끊긴 사이".into()));
    let file = a.upload(Arc::new(noise(100_000)));
    a.send(ClientMsg::Say("밀린 말".into()));
    thread::sleep(Duration::from_millis(500));
    *line.lock().unwrap() = Line::Open;
    let mut log = vec![];
    until(&a, |e| if let Event::Msg(ServerMsg::Welcome { view, .. }) = e { log = view.log.clone(); true } else { false });
    assert!(log.iter().any(|e| e.body == ChatBody::Say("끊긴 사이".into())), "끊긴 동안의 채팅이 있어야 한다");
    until(&gm, |e| matches!(e, Event::Msg(ServerMsg::Chat(ChatEntry { body: ChatBody::Say(s), .. })) if s == "밀린 말"));
    // 끊기기 전에 부탁한 에셋과 끊긴 동안 올린 에셋도 도착한다.
    gm.send(ClientMsg::WantAsset(file));
    until(&gm, |e| matches!(e, Event::Asset(x, _) if *x == file));
    gm.upload(Arc::new(missing));
    until(&a, |e| matches!(e, Event::Asset(x, _) if *x == hash));
}

#[test]
fn an_upload_cut_in_the_middle_is_sent_again() {
    let h = host(None);
    let gm = login(&h, h.port, "마스터", true);
    let (port, line) = switchable_link(h.port);
    let a = login(&h, port, "리아", false);
    let file = a.upload(Arc::new(noise(15_000_000)));
    thread::sleep(Duration::from_millis(60));
    *line.lock().unwrap() = Line::Cut;
    until(&a, |e| matches!(e, Event::Lost));
    *line.lock().unwrap() = Line::Open;
    gm.send(ClientMsg::WantAsset(file));
    until(&gm, |e| matches!(e, Event::Asset(x, b) if *x == file && b.len() == 15_000_000));
}

#[test]
fn a_silent_link_is_replaced_without_waiting_for_the_host_to_notice() {
    let h = host(None);
    let gm = login(&h, h.port, "마스터", true);
    let (port, line) = switchable_link(h.port);
    let a = login(&h, port, "리아", false);
    let t = Instant::now();
    *line.lock().unwrap() = Line::Freeze;
    thread::sleep(Duration::from_millis(300));
    *line.lock().unwrap() = Line::Open;
    until(&a, |e| matches!(e, Event::Lost));
    until(&a, |e| matches!(e, Event::Msg(ServerMsg::Welcome { .. })));
    assert!(t.elapsed() < Duration::from_secs(14), "{:?}", t.elapsed());
    let mut said = String::new();
    until(&gm, |e| if let Event::Msg(ServerMsg::Chat(ChatEntry { body: ChatBody::System(s), .. })) = e { said = s.clone(); s.contains("다시") || s.contains("나갔") } else { false });
    assert!(said.contains("다시 연결"), "{said}");
    // 표가 없는 사람은 같은 이름으로 남의 자리를 빼앗지 못한다.
    let c = Client::connect(Login { addr: format!("127.0.0.1:{}", h.port), name: "리아".into(), password: "".into(), gm_key: None }, || {}).unwrap();
    assert!(matches!(c.events.recv_timeout(Duration::from_secs(5)), Ok(Event::Closed(w)) if w.contains("같은 이름")));
}

#[test]
fn closing_the_room_is_told_and_not_retried() {
    let h = host(None);
    let a = login(&h, h.port, "리아", false);
    let t = Instant::now();
    drop(h);
    loop { match a.events.recv_timeout(Duration::from_secs(5)).unwrap() { Event::Lost => panic!("다시 연결하려 함"), Event::Closed(w) => { assert!(w.contains("닫았"), "{w}"); break } _ => {} } }
    assert!(t.elapsed() < Duration::from_secs(2));
}

/// 윈도우의 짧은 잠은 15ms까지 늘어나므로 마지막은 깨어서 기다린다. 그러지 않으면 한가한 회선일수록 느려진다.
fn rest_until(at: Instant) {
    let left = at.saturating_duration_since(Instant::now());
    if left > Duration::from_millis(20) { thread::sleep(left - Duration::from_millis(18)); }
    while Instant::now() < at { thread::yield_now(); }
}

/// 한쪽 지연과 초당 바이트를 정한 회선. 공유기처럼 앞선 것이 다 나가야 다음 것이 나간다.
fn slow_link(to: u16, rate: f64, delay: Duration) -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    fn pipe(mut r: TcpStream, mut w: TcpStream, rate: f64, delay: Duration) {
        let (tx, rx) = mpsc::sync_channel::<(Instant, Vec<u8>)>(256);
        thread::spawn(move || {
            let (mut buf, mut free) = ([0u8; 4096], Instant::now());
            while let Ok(n) = r.read(&mut buf) {
                if n == 0 { break }
                free = free.max(Instant::now()) + Duration::from_secs_f64(n as f64 / rate);
                if tx.send((free + delay, buf[..n].to_vec())).is_err() { break }
            }
        });
        thread::spawn(move || {
            for (at, b) in rx { rest_until(at); if w.write_all(&b).is_err() { break } }
            let _ = w.shutdown(std::net::Shutdown::Both);
        });
    }
    thread::spawn(move || for a in l.incoming().flatten() {
        let Ok(b) = TcpStream::connect(("127.0.0.1", to)) else { continue };
        for s in [&a, &b] { s.set_nodelay(true).unwrap(); }
        pipe(a.try_clone().unwrap(), b.try_clone().unwrap(), rate, delay);
        pipe(b, a, rate, delay);
    });
    port
}

/// `busy`가 끝날 때까지 채팅을 보내고, 보낸 것이 자기에게 돌아온 시간을 모은다.
fn probe(c: &Client, mut busy: impl FnMut(Option<&Event>) -> bool) -> Vec<f64> {
    let (start, mut sent, mut n, mut out, mut done) = (Instant::now(), vec![], 0, vec![], false);
    let mut next = Instant::now();
    while !done || out.len() < n {
        assert!(start.elapsed() < Duration::from_secs(50), "답이 오지 않음: {}/{n}", out.len());
        if !done && Instant::now() >= next { next += Duration::from_millis(50); c.send(ClientMsg::Say(format!("p{n}"))); sent.push(Instant::now()); n += 1; }
        match c.events.recv_timeout(Duration::from_millis(5)) {
            Ok(Event::Closed(w)) => panic!("끊김: {w}"),
            Ok(Event::Msg(ServerMsg::Chat(ChatEntry { body: ChatBody::Say(s), .. }))) if s.starts_with('p') => out.push(sent[s[1..].parse::<usize>().unwrap()].elapsed().as_secs_f64() * 1000.0),
            Ok(e) => done |= !busy(Some(&e)),
            Err(_) => done |= !busy(None),
        }
    }
    out
}
fn worst(what: &str, mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    let at = |q: f64| v[((v.len() - 1) as f64 * q) as usize];
    println!("{what}: {}번, 중간 {:.0}ms, 95% {:.0}ms, 최고 {:.0}ms", v.len(), at(0.5), at(0.95), at(1.0));
    at(1.0)
}
fn noise(n: usize) -> Vec<u8> { let mut x = 1u32; (0..n).map(|_| { x ^= x << 13; x ^= x >> 17; x ^= x << 5; x as u8 }).collect() }

#[test]
fn chat_stays_quick_while_downloading_on_a_slow_link() {
    let h = host(None);
    let gm = login(&h, h.port, "마스터", true);
    let a = login(&h, slow_link(h.port, 1_000_000.0, Duration::from_millis(15)), "리아", false);
    worst("쉬는 회선", { let end = Instant::now() + Duration::from_secs(1); probe(&a, |_| Instant::now() < end) });
    let hash = gm.upload(Arc::new(noise(6_000_000)));
    a.send(ClientMsg::WantAsset(hash));
    let t = Instant::now();
    let w = worst("내려받는 중", probe(&a, |e| !matches!(e, Some(Event::Asset(..)))));
    println!("  6MB를 {:.1}초에 받음", t.elapsed().as_secs_f64());
    assert!(w < 300.0, "{w}");
    assert!(t.elapsed().as_secs_f64() < 12.0);
}

#[test]
fn chat_stays_quick_while_uploading_on_a_slow_link() {
    let h = host(None);
    let gm = login(&h, h.port, "마스터", true);
    let a = login(&h, slow_link(h.port, 1_000_000.0, Duration::from_millis(15)), "리아", false);
    let hash = a.upload(Arc::new(noise(5_000_000)));
    gm.send(ClientMsg::WantAsset(hash));
    let w = worst("올리는 중", probe(&a, |_| !gm.events.try_iter().any(|e| matches!(e, Event::Asset(..)))));
    assert!(w < 300.0, "{w}");
}

#[test]
fn chat_stays_quick_while_the_library_is_locked() {
    let d = Temp::new("lock");
    let h = host(Some(&d));
    let gm = login(&h, h.port, "마스터", true);
    let path = d.0.join(rt_net::library::FILE);
    let t = thread::spawn(move || {
        let db = rusqlite::Connection::open(path).unwrap();
        db.busy_timeout(Duration::from_secs(5)).unwrap();
        db.execute_batch("BEGIN EXCLUSIVE").unwrap();
        thread::sleep(Duration::from_secs(4));
        db.execute_batch("COMMIT").unwrap();
    });
    let w = worst("다른 창이 저장소를 쓰는 중", probe(&gm, |_| !t.is_finished()));
    assert!(w < 150.0, "{w}");
}

/// 그림이 아주 많은 세션.
fn heavy(gm: &Client) {
    for i in 0..900 {
        let points = (0..500).map(|k| [i as f32 + k as f32 * 0.37, (k as f32 * 0.1).sin() * 90.0]).collect();
        gm.send(ClientMsg::Draw(0, Drawing::new(Shape::Free(points), [9, 9, 9])));
        if i % 100 == 99 { thread::sleep(Duration::from_millis(300)); }
    }
}

#[test]
fn chat_stays_quick_while_saving_a_big_session_and_moving_tokens() {
    let d = Temp::new("save");
    let h = host(Some(&d));
    let gm = login(&h, h.port, "마스터", true);
    let a = login(&h, h.port, "리아", false);
    heavy(&gm);
    gm.send(ClientMsg::PutToken(Token { name: "말".into(), pos: [100.0, 100.0], ..Default::default() }));
    let mut id = 0;
    until(&gm, |e| if let Event::Msg(ServerMsg::TokenSet(t)) = e { id = t.id; true } else { false });
    let up = gm.upload(Arc::new(noise(30_000_000)));
    let _ = up;
    let (start, mut n) = (Instant::now(), 0);
    let w = worst("큰 세션 저장, 토큰 끌기", probe(&a, |_| {
        while n < start.elapsed().as_millis() / 40 { n += 1; gm.send(ClientMsg::MoveToken { id, pos: [100.0 + n as f32, 100.0], done: false }); }
        start.elapsed() < Duration::from_secs(22)
    }));
    println!("  파일 {:.1}MB", std::fs::metadata(d.0.join("방.rtable")).unwrap().len() as f64 / 1e6);
    assert!(w < 150.0, "{w}");
}
