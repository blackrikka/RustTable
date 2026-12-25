//! 실제 소켓으로 호스트 한 명과 여러 플레이어를 붙여 본다.
use rt_core::{campaign::*, sheet::*, table::*, tracker::*};
use rt_net::{client::*, proto::*, server::*};
use std::{io::{Read, Write}, sync::Arc, time::{Duration, Instant}};

fn host(password: &str, max: usize) -> Host {
    Host::start(config(password, max)).unwrap()
}

fn config(password: &str, max: usize) -> HostConfig {
    HostConfig { room: "시험방".into(), port: 0, password: password.into(), max_players: max, local_only: true, file: None, invite: false }
}

/// 테스트가 끝나면 지워지는 저장 파일 자리.
struct Temp(std::path::PathBuf);
impl Temp {
    fn new(n: &str) -> Temp { Temp(std::env::temp_dir().join(format!("rusttable-{n}-{}", std::process::id()))) }
    fn file(&self) -> std::path::PathBuf { self.0.join("캠페인.rtable") }
}
impl Drop for Temp { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); } }

fn login(h: &Host, name: &str, pw: &str, gm: bool) -> Client {
    Client::connect(Login { addr: format!("127.0.0.1:{}", h.port), name: name.into(), password: pw.into(), gm_key: gm.then(|| h.gm_key.clone()) }, || {}).unwrap()
}

/// 조건에 맞는 이벤트가 올 때까지 기다린다.
fn wait<T>(c: &Client, what: &str, mut f: impl FnMut(Event) -> Option<T>) -> T {
    let end = Instant::now() + Duration::from_secs(10);
    loop {
        let e = c.events.recv_timeout(end.saturating_duration_since(Instant::now())).unwrap_or_else(|_| panic!("{what}: 시간 초과"));
        if let Some(v) = f(e) { return v; }
    }
}

fn welcome(c: &Client) -> (PlayerId, Scene, Vec<ChatEntry>) {
    wait(c, "welcome", |e| match e {
        Event::Msg(ServerMsg::Welcome { you, view, .. }) => Some((you, view.scene.clone(), view.log.clone())),
        Event::Closed(w) => panic!("거절: {w}"),
        _ => None,
    })
}
fn closed(c: &Client) -> String { wait(c, "closed", |e| if let Event::Closed(w) = e { Some(w) } else { None }) }
fn notice(c: &Client) -> String { wait(c, "notice", |e| if let Event::Msg(ServerMsg::Notice(w)) = e { Some(w) } else { None }) }
fn moved(c: &Client) -> [f32; 2] { wait(c, "moved", |e| if let Event::Msg(ServerMsg::TokenMoved { pos, .. }) = e { Some(pos) } else { None }) }
fn token_set(c: &Client) -> Token { wait(c, "token", |e| if let Event::Msg(ServerMsg::TokenSet(t)) = e { Some(t) } else { None }) }
/// `mark`라는 채팅이 올 때까지의 모든 채팅.
fn chats_until(c: &Client, mark: &str) -> Vec<ChatBody> {
    let mut all = vec![];
    wait(c, mark, |e| {
        if let Event::Msg(ServerMsg::Chat(e)) = e {
            if e.body == ChatBody::Say(mark.into()) { return Some(()); }
            all.push(e.body);
        }
        None
    });
    all
}

fn token(control: Control) -> Token {
    Token { name: "고블린".into(), pos: [100.0, 100.0], control, ..Default::default() }
}

#[test]
fn password_name_and_capacity() {
    let h = host("비밀", 1);
    let gm = login(&h, "마스터", "", true);
    welcome(&gm);
    assert!(closed(&login(&h, "리아", "틀림", false)).contains("비밀번호"));
    assert!(closed(&login(&h, "마스터", "비밀", false)).contains("같은 이름"));
    assert!(closed(&login(&h, "   ", "비밀", false)).contains("이름"));
    let a = login(&h, "리아", "비밀", false);
    welcome(&a);
    assert!(closed(&login(&h, "카일", "비밀", false)).contains("가득"));
    // 나가면 자리가 다시 난다.
    drop(a);
    wait(&gm, "퇴장", |e| matches!(e, Event::Msg(ServerMsg::Players(p)) if p.len() == 1).then_some(()));
    welcome(&login(&h, "카일", "비밀", false));
}

#[test]
fn wrong_gm_key_is_not_gm() {
    let h = host("", 4);
    let c = Client::connect(Login { addr: format!("127.0.0.1:{}", h.port), name: "가짜".into(), password: "".into(), gm_key: Some("x".into()) }, || {}).unwrap();
    welcome(&c);
    c.send(ClientMsg::SetMap(None));
    assert!(notice(&c).contains("GM만"));
}

#[test]
fn tokens_sync_with_permissions_and_late_join() {
    let h = host("", 4);
    let gm = login(&h, "마스터", "", true);
    welcome(&gm);
    let a = login(&h, "리아", "", false);
    welcome(&a);
    let b = login(&h, "카일", "", false);
    welcome(&b);
    gm.send(ClientMsg::PutToken(token(Control::GmOnly)));
    let t = token_set(&a);
    token_set(&b);
    assert_eq!(t.pos, [105.0, 105.0]);

    // 드래그 중에는 그대로, 놓으면 칸에 맞춰진다. 움직인 본인도 확정 위치를 받는다.
    a.send(ClientMsg::MoveToken { id: t.id, pos: [200.0, 201.0], done: false });
    assert_eq!(moved(&b), [200.0, 201.0]);
    a.send(ClientMsg::MoveToken { id: t.id, pos: [220.0, 220.0], done: true });
    assert_eq!(moved(&b), [245.0, 245.0]);
    assert_eq!(moved(&a), [245.0, 245.0]);

    // 토큰 레이어의 토큰은 누구나 고칠 수 있지만, 층과 시야 주인은 그대로 남는다.
    b.send(ClientMsg::PutToken(Token { name: "겁쟁이".into(), layer: Layer::Gm, control: Control::Player("카일".into()), ..t.clone() }));
    let e = token_set(&a);
    assert_eq!((e.name.as_str(), e.layer, e.control), ("겁쟁이", Layer::Token, Control::GmOnly));
    token_set(&b);
    b.send(ClientMsg::PutToken(token(Control::Anyone)));
    assert!(notice(&b).contains("토큰 레이어"));
    b.send(ClientMsg::RemoveToken(t.id));
    assert!(notice(&b).contains("GM만"));

    // 맵 레이어로 옮기면 보기만 하고, 끌어도 원래 위치로 되돌려진다.
    gm.send(ClientMsg::PutToken(Token { layer: Layer::Map, ..t.clone() }));
    (token_set(&a), token_set(&b));
    b.send(ClientMsg::MoveToken { id: t.id, pos: [0.0, 0.0], done: true });
    assert_eq!(moved(&b), [245.0, 245.0]);
    assert!(notice(&b).contains("맵 레이어"));
    b.send(ClientMsg::PutToken(t.clone()));
    assert!(notice(&b).contains("토큰 레이어"));
    gm.send(ClientMsg::PutToken(t.clone()));
    (token_set(&a), token_set(&b));
    a.send(ClientMsg::MoveToken { id: t.id, pos: [f32::NAN, 0.0], done: true });
    assert_eq!(moved(&a), [245.0, 245.0]);

    // 편집은 위치를 건드리지 않는다.
    gm.send(ClientMsg::PutToken(Token { name: "대장".into(), pos: [0.0, 0.0], ..t.clone() }));
    let e = token_set(&b);
    assert_eq!((e.name.as_str(), e.pos), ("대장", [245.0, 245.0]));

    // 늦게 들어와도 같은 장면을 본다.
    let (_, scene, _) = welcome(&login(&h, "늦은이", "", false));
    assert_eq!(scene.tokens[&t.id], e);
}

#[test]
fn secret_messages_stay_secret() {
    let h = host("", 4);
    let gm = login(&h, "마스터", "", true);
    welcome(&gm);
    let a = login(&h, "리아", "", false);
    welcome(&a);
    let b = login(&h, "카일", "", false);
    welcome(&b);
    gm.send(ClientMsg::Roll { label: String::new(), expr: "1d20".into(), secret: true });
    gm.send(ClientMsg::Whisper { to: "리아".into(), text: "문 뒤에 함정".into() });
    gm.send(ClientMsg::Roll { label: String::new(), expr: "2d6+3".into(), secret: false });
    gm.send(ClientMsg::Say("끝".into()));
    let rolls = |v: &[ChatBody]| v.iter().filter_map(|b| if let ChatBody::Roll { roll, secret, .. } = b { Some((roll.clone(), *secret)) } else { None }).collect::<Vec<_>>();
    let whispers = |v: &[ChatBody]| v.iter().filter(|b| matches!(b, ChatBody::Whisper { .. })).count();
    let (g, x, y) = (chats_until(&gm, "끝"), chats_until(&a, "끝"), chats_until(&b, "끝"));
    assert_eq!((rolls(&g).len(), rolls(&x).len(), rolls(&y).len()), (2, 1, 1));
    assert_eq!((whispers(&g), whispers(&x), whispers(&y)), (1, 1, 0));
    // 공개 굴림은 모두에게 같은 값이다.
    assert_eq!(rolls(&g)[1], rolls(&x)[0]);
    assert_eq!(rolls(&x), rolls(&y));
    // 지난 기록에도 새지 않는다.
    let (_, _, log) = welcome(&login(&h, "늦은이", "", false));
    assert!(!log.iter().any(|e| matches!(e.body, ChatBody::Whisper { .. } | ChatBody::Roll { secret: true, .. })));
    b.send(ClientMsg::Roll { label: String::new(), expr: "2d".into(), secret: false });
    assert!(notice(&b).contains("면 수"));
}

#[test]
fn big_map_transfers_without_blocking_chat() {
    let h = host("", 4);
    let gm = login(&h, "마스터", "", true);
    welcome(&gm);
    let a = login(&h, "리아", "", false);
    welcome(&a);
    let bytes: Vec<u8> = (0..40_000_000u32).map(|i| (i.wrapping_mul(2654435761) >> 24) as u8).collect();
    let bytes = Arc::new(bytes);
    // 요청이 업로드와 맵 지정보다 먼저 도착해도 잃어버리지 않아야 한다.
    let hash = rt_net::hash_asset(&bytes);
    a.send(ClientMsg::WantAsset(hash));
    std::thread::sleep(Duration::from_millis(100));
    gm.upload(bytes.clone());
    // 업로드가 끝나기 전에 맵을 걸어도 호스트가 도착을 기다렸다가 보내 준다.
    gm.send(ClientMsg::SetMap(Some(MapImage { asset: hash, name: "성.png".into(), size: [10, 10] })));
    let (mut chat_at, mut progress) = (None, 0);
    let got = wait(&a, "에셋", |e| match e {
        Event::AssetProgress(..) => {
            progress += 1;
            if progress == 1 { gm.send(ClientMsg::Say("전송 중 채팅".into())); }
            None
        }
        Event::Msg(ServerMsg::Chat(e)) if e.body == ChatBody::Say("전송 중 채팅".into()) => { chat_at = Some(progress); None }
        Event::Asset(h, b) => { assert_eq!(h, hash); Some(b) }
        Event::Closed(w) => panic!("{w}"),
        _ => None,
    });
    assert!(got == *bytes);
    assert!(chat_at.is_some_and(|n| n < progress), "채팅이 전송 중간에 와야 한다: {chat_at:?}/{progress}");
}

#[test]
fn garbage_connections_do_not_hurt_the_room() {
    let h = host("", 4);
    let gm = login(&h, "마스터", "", true);
    welcome(&gm);
    for junk in [&b"GET / HTTP/1.1\r\n\r\n"[..], &[0xff; 64], &[3, 0, 0, 0, 9, 9, 9]] {
        let mut s = std::net::TcpStream::connect(("127.0.0.1", h.port)).unwrap();
        s.write_all(junk).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let _ = s.read_to_end(&mut vec![]);
    }
    gm.send(ClientMsg::Say("멀쩡".into()));
    chats_until(&gm, "멀쩡");
}

#[test]
fn host_shutdown_is_reported() {
    let h = host("", 4);
    let a = login(&h, "리아", "", false);
    welcome(&a);
    let addr = format!("127.0.0.1:{}", h.port);
    drop(h);
    assert!(closed(&a).contains("끊어"));
    let again = Client::connect(Login { addr, name: "리아".into(), password: "".into(), gm_key: None }, || {}).unwrap();
    let why = closed(&again);
    assert!(why.contains("열린 방") || why.contains("응답"), "{why}");
}

#[test]
fn port_in_use_is_explained() {
    let h = host("", 4);
    let e = Host::start(HostConfig { port: h.port, ..config("", 1) }).err().unwrap();
    assert!(e.contains("포트"), "{e}");
}

#[test]
fn default_port_is_added() {
    assert_eq!(with_port(" 192.168.0.5 "), "192.168.0.5:7777");
    assert_eq!(with_port("192.168.0.5:9000"), "192.168.0.5:9000");
    assert_eq!(with_port("::1"), "[::1]:7777");
    assert_eq!(with_port("[::1]:80"), "[::1]:80");
}

fn view(c: &Client) -> View {
    wait(c, "view", |e| match e { Event::Msg(ServerMsg::Welcome { view, .. } | ServerMsg::View(view)) => Some(*view), Event::Closed(w) => panic!("{w}"), _ => None })
}
/// 채팅 하나를 왕복시켜 그때까지 온 메시지를 모두 모은다.
fn sync(from: &Client, c: &Client, mark: &str) -> Vec<ServerMsg> {
    from.send(ClientMsg::Say(mark.into()));
    let mut all = vec![];
    wait(c, mark, |e| {
        if let Event::Msg(m) = e {
            if matches!(&m, ServerMsg::Chat(e) if e.body == ChatBody::Say(mark.into())) { return Some(()); }
            all.push(m);
        }
        None
    });
    all
}

#[test]
fn gm_layer_never_reaches_players() {
    let h = host("", 4);
    let gm = login(&h, "마스터", "", true);
    welcome(&gm);
    let a = login(&h, "리아", "", false);
    welcome(&a);
    let hidden = Token { layer: Layer::Gm, name: "매복".into(), ..token(Control::Anyone) };
    gm.send(ClientMsg::PutToken(hidden));
    let t = token_set(&gm);
    gm.send(ClientMsg::MoveToken { id: t.id, pos: [300.0, 300.0], done: true });
    let has = |v: &[ServerMsg]| v.iter().any(|m| matches!(m, ServerMsg::TokenSet(_) | ServerMsg::TokenMoved { .. }));
    assert!(!has(&sync(&gm, &a, "1")));
    assert!(view(&login(&h, "늦은이", "", false)).scene.tokens.is_empty());
    // 드러내면 보이고, 다시 숨기면 사라진다.
    gm.send(ClientMsg::PutToken(Token { layer: Layer::Token, ..t.clone() }));
    assert_eq!(token_set(&a).pos, [315.0, 315.0]);
    gm.send(ClientMsg::PutToken(t));
    assert!(sync(&gm, &a, "2").iter().any(|m| matches!(m, ServerMsg::TokenRemoved(_))));
}

#[test]
fn walls_stop_players_but_not_the_gm() {
    let h = host("", 4);
    let gm = login(&h, "마스터", "", true);
    welcome(&gm);
    let a = login(&h, "리아", "", false);
    welcome(&a);
    gm.send(ClientMsg::PutToken(token(Control::Anyone)));
    let t = token_set(&a);
    let w = Wall { a: [150.0, 0.0], b: [150.0, 500.0], kind: WallKind::Door { open: false } };
    gm.send(ClientMsg::PutWall(0, w));
    let id = wait(&a, "벽", |e| if let Event::Msg(ServerMsg::Wall(id, Some(_))) = e { Some(id) } else { None });
    a.send(ClientMsg::MoveToken { id: t.id, pos: [200.0, 100.0], done: true });
    assert_eq!(moved(&a), [105.0, 105.0]);
    assert!(notice(&a).contains("벽"));
    a.send(ClientMsg::PutWall(id, Wall { kind: WallKind::Door { open: true }, ..w }));
    assert!(notice(&a).contains("GM만"));
    gm.send(ClientMsg::PutWall(id, Wall { kind: WallKind::Door { open: true }, ..w }));
    wait(&a, "문", |e| matches!(e, Event::Msg(ServerMsg::Wall(..))).then_some(()));
    a.send(ClientMsg::MoveToken { id: t.id, pos: [200.0, 100.0], done: true });
    assert_eq!(moved(&a), [175.0, 105.0]);
}

#[test]
fn campaign_survives_restart_and_rolls_back() {
    let dir = Temp::new("save");
    let cfg = || HostConfig { file: Some(dir.file()), ..config("", 4) };
    let image = Arc::new(vec![7u8; 200_000]);
    let (hash, junk);
    {
        let h = Host::start(cfg()).unwrap();
        let gm = login(&h, "마스터", "", true);
        welcome(&gm);
        // 같은 파일을 두 번 열면 서로 덮어쓰므로 막아야 한다.
        assert!(Host::start(cfg()).err().unwrap().contains("다른 창"));
        hash = gm.upload(image.clone());
        junk = gm.upload(Arc::new(vec![1; 10]));
        gm.send(ClientMsg::SetMap(Some(MapImage { asset: hash, name: "성".into(), size: [10, 10] })));
        gm.send(ClientMsg::PutToken(token(Control::Anyone)));
        token_set(&gm);
        gm.send(ClientMsg::Snapshot("전투 전".into()));
        wait(&gm, "스냅샷", |e| matches!(e, Event::Msg(ServerMsg::Gm(g)) if g.snapshots.len() == 1).then_some(()));
        gm.send(ClientMsg::PutToken(token(Control::GmOnly)));
        gm.send(ClientMsg::PutSheet(Sheet::templates().remove(0)));
        sync(&gm, &gm, "기록에 남을 말");
    }
    let h = Host::start(HostConfig { room: "다른 이름".into(), ..cfg() }).unwrap();
    let gm = login(&h, "마스터", "", true);
    let v = view(&gm);
    assert_eq!((v.scene.tokens.len(), v.sheets.len()), (2, 1));
    assert!(v.log.iter().any(|e| e.body == ChatBody::Say("기록에 남을 말".into())));
    let a = login(&h, "리아", "", false);
    view(&a);
    a.send(ClientMsg::WantAsset(hash));
    assert_eq!(wait(&a, "에셋", |e| if let Event::Asset(_, b) = e { Some(b) } else { None }), *image);

    gm.send(ClientMsg::Restore(v.gm.unwrap().snapshots[0].id));
    assert_eq!(view(&a).scene.tokens.len(), 1);
    let v = view(&gm);
    assert_eq!((v.scene.tokens.len(), v.sheets.len()), (1, 0));
    // 되돌리기 직전 상태가 남아 있어 다시 돌아올 수 있다.
    let g = v.gm.unwrap();
    assert_eq!(g.snapshots.len(), 2);
    gm.send(ClientMsg::Restore(g.snapshots[0].id));
    assert_eq!(view(&gm).scene.tokens.len(), 2);
    drop((gm, a, h));
    let (s, _) = rt_net::store::Store::open(&dir.file()).unwrap();
    assert!(s.asset(&hash).is_some() && s.asset(&junk).is_none());
}

#[test]
fn broken_files_are_explained() {
    let dir = Temp::new("bad");
    std::fs::create_dir_all(&dir.0).unwrap();
    std::fs::write(dir.file(), vec![b'x'; 5000]).unwrap();
    let e = Host::start(HostConfig { file: Some(dir.file()), ..config("", 1) }).err().unwrap();
    assert!(e.contains("캠페인 파일이 아닙니다"), "{e}");
    assert_eq!(std::fs::read(dir.file()).unwrap().len(), 5000);
}

#[test]
fn sheets_and_scripts() {
    let h = host("", 4);
    let gm = login(&h, "마스터", "", true);
    welcome(&gm);
    let a = login(&h, "리아", "", false);
    welcome(&a);
    let b = login(&h, "카일", "", false);
    welcome(&b);
    let sheet = |e| if let Event::Msg(ServerMsg::Sheet(s)) = e { Some(s) } else { None };
    a.send(ClientMsg::PutSheet(Sheet { name: "리아".into(), ..Sheet::templates().remove(0) }));
    let s = wait(&a, "시트", sheet);
    assert_eq!(s.control, Control::Player("리아".into()));
    assert!(!sync(&gm, &b, "1").iter().any(|m| matches!(m, ServerMsg::Sheet(_))));
    b.send(ClientMsg::EditField { sheet: s.id, section: 0, field: 0, value: Value::Pool(1, 1) });
    assert!(notice(&b).contains("권한"));
    a.send(ClientMsg::EditField { sheet: s.id, section: 0, field: 0, value: Value::Text("x".into()) });
    assert!(notice(&a).contains("올바르지"));

    let src = r#"rt.command("회복", function(args) local hp, max = rt.get("리아", "체력"); rt.set("리아", "체력", math.min(max, hp + tonumber(args))); rt.roll("1d4", "회복") end)"#;
    a.send(ClientMsg::PutScript(Script { name: "x".into(), source: src.into(), enabled: true }));
    assert!(notice(&a).contains("GM만"));
    a.send(ClientMsg::EditField { sheet: s.id, section: 0, field: 0, value: Value::Pool(3, 10) });
    assert_eq!(wait(&gm, "편집", |e| sheet(e).filter(|s| s.field("체력").unwrap().value == Value::Pool(3, 10))).id, s.id);
    wait(&a, "편집", |e| sheet(e).filter(|s| s.field("체력").unwrap().value == Value::Pool(3, 10)));
    gm.send(ClientMsg::PutScript(Script { name: "회복".into(), source: src.into(), enabled: true }));
    wait(&gm, "스크립트", |e| matches!(e, Event::Msg(ServerMsg::Gm(g)) if g.scripts.len() == 1).then_some(()));
    a.send(ClientMsg::Command { name: "회복".into(), args: "4".into() });
    assert_eq!(wait(&a, "회복", sheet).field("체력").unwrap().value, Value::Pool(7, 10));
    wait(&b, "굴림", |e| matches!(e, Event::Msg(ServerMsg::Chat(ChatEntry { body: ChatBody::Roll { label, .. }, .. })) if label == "회복").then_some(()));
    a.send(ClientMsg::Command { name: "없는것".into(), args: "".into() });
    assert!(notice(&a).contains("명령은 없습니다"));
}

#[test]
fn handouts_tracker_scenes_and_music() {
    let h = host("", 4);
    let gm = login(&h, "마스터", "", true);
    welcome(&gm);
    let a = login(&h, "리아", "", false);
    welcome(&a);
    let b = login(&h, "카일", "", false);
    welcome(&b);
    let hand = |e| if let Event::Msg(ServerMsg::Handout { handout, popup }) = e { Some((handout, popup)) } else { None };
    let letter = Handout { id: 0, title: "편지".into(), text: "자정에 오라".into(), image: None, shared: false, to: Default::default(), notes: Default::default() };
    gm.send(ClientMsg::PutHandout(letter));
    let (mut l, _) = wait(&gm, "핸드아웃", hand);
    assert!(!sync(&gm, &a, "1").iter().any(|m| matches!(m, ServerMsg::Handout { .. })));
    l.shared = true;
    gm.send(ClientMsg::PutHandout(l.clone()));
    assert!(wait(&a, "공개", hand).1);
    a.send(ClientMsg::Note { handout: l.id, text: "함정 같다".into() });
    wait(&gm, "메모", |e| hand(e).filter(|(h, _)| h.notes.get("리아").is_some_and(|n| n == "함정 같다")));
    gm.send(ClientMsg::PutHandout(Handout { text: "고침".into(), ..l }));
    wait(&a, "내 메모", |e| hand(e).filter(|(h, p)| !p && h.text == "고침" && h.notes.len() == 1));
    wait(&b, "남의 메모", |e| hand(e).filter(|(h, _)| h.text == "고침" && h.notes.is_empty()));

    let e = |n: &str, hidden| Entry { name: n.into(), init: 1, token: None, hidden, conditions: vec![] };
    gm.send(ClientMsg::SetTracker(Tracker { entries: vec![e("매복", true), e("리아", false)], round: 1, turn: 1 }));
    let t = wait(&a, "순서", |e| if let Event::Msg(ServerMsg::Tracker(t)) = e { Some(t) } else { None });
    assert_eq!((t.entries.len(), t.current().unwrap().name.as_str()), (1, "리아"));

    let id = gm.upload(Arc::new(vec![1, 2, 3]));
    let id2 = gm.upload(Arc::new(vec![4, 5, 6]));
    for (asset, secs) in [(id, 0.6), (id2, 100.0)] { gm.send(ClientMsg::AddTrack(Track { asset, name: "곡".into(), effect: false, secs })); }
    gm.send(ClientMsg::Music(MusicCmd::Play(id)));
    let music = |c: &Client| wait(c, "음악", |e| if let Event::Msg(ServerMsg::Music(m)) = e { Some(m) } else { None });
    assert_eq!(music(&a).unwrap().asset, id);
    // 곡이 끝나면 다음 곡으로 넘어간다.
    assert_eq!(music(&a).unwrap().asset, id2);
    std::thread::sleep(Duration::from_millis(400));
    // 늦게 들어온 사람도 흐르던 위치부터 듣는다.
    let p = view(&login(&h, "늦은이", "", false)).playing.unwrap();
    assert!(p.asset == id2 && (0.35..2.0).contains(&p.at), "{p:?}");
    gm.send(ClientMsg::Music(MusicCmd::Pause));
    let at = music(&a).unwrap().at;
    std::thread::sleep(Duration::from_millis(300));
    gm.send(ClientMsg::Music(MusicCmd::Resume));
    assert!((music(&a).unwrap().at - at).abs() < 0.1);

    gm.send(ClientMsg::PutToken(token(Control::Anyone)));
    gm.send(ClientMsg::AddScene(Box::new(Scene::named("지하"))));
    let s = wait(&a, "장면", |e| if let Event::Msg(ServerMsg::Scene(s)) = e { Some(s) } else { None });
    assert!(s.name == "지하" && s.tokens.is_empty());
    gm.send(ClientMsg::ShowScene(1));
    assert_eq!(wait(&a, "장면", |e| if let Event::Msg(ServerMsg::Scene(s)) = e { Some(s) } else { None }).tokens.len(), 1);
}

#[test]
fn drawings_belong_to_their_owner() {
    let h = host("", 4);
    let a = login(&h, "리아", "", false);
    welcome(&a);
    let b = login(&h, "카일", "", false);
    welcome(&b);
    a.send(ClientMsg::Draw { color: [1, 2, 3], shape: Shape::Line { from: [0.0; 2], to: [9.0; 2] } });
    let id = wait(&b, "그림", |e| if let Event::Msg(ServerMsg::Drawing(id, Some(_))) = e { Some(id) } else { None });
    b.send(ClientMsg::Erase(Some(id)));
    assert!(notice(&b).contains("다른 사람"));
    a.send(ClientMsg::Erase(Some(id)));
    wait(&b, "지움", |e| matches!(e, Event::Msg(ServerMsg::Drawing(_, None))).then_some(()));
}

/// 실제 인터넷과 공개 릴레이를 쓴다: `cargo test -p rt-net --test session -- --ignored`
#[test]
#[ignore]
fn invite_code_connects_over_the_internet() {
    let h = Host::start(HostConfig { local_only: false, invite: true, ..config("암호", 4) }).unwrap();
    let end = Instant::now() + Duration::from_secs(30);
    let code = loop {
        match h.invite() {
            Invite::Ready(c) => break c,
            Invite::Failed(e) => panic!("{e}"),
            _ => assert!(Instant::now() < end, "시간 초과"),
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    println!("초대 코드 {code}");
    let join = |pw: &str| Client::connect(Login { addr: code.clone(), name: "리아".into(), password: pw.into(), gm_key: None }, || {}).unwrap();
    let first = |c: &Client| match c.events.recv_timeout(Duration::from_secs(40)).expect("응답") {
        Event::Msg(ServerMsg::Welcome { .. }) => Ok(()),
        Event::Closed(w) => Err(w),
        _ => panic!("예상 밖의 첫 메시지"),
    };
    assert!(first(&join("틀림")).unwrap_err().contains("비밀번호"));
    let a = join("암호");
    first(&a).unwrap();
    a.send(ClientMsg::Say("인터넷 너머에서".into()));
    chats_until(&a, "인터넷 너머에서");
}

#[test]
fn handouts_reach_only_the_people_who_know() {
    let dir = Temp::new("hand");
    let cfg = || HostConfig { file: Some(dir.file()), ..config("", 4) };
    let hand = |e| if let Event::Msg(ServerMsg::Handout { handout, popup }) = e { Some((handout, popup)) } else { None };
    let h = Host::start(cfg()).unwrap();
    let gm = login(&h, "마스터", "", true);
    welcome(&gm);
    let (a, b) = (login(&h, "리아", "", false), login(&h, "카일", "", false));
    (welcome(&a), welcome(&b));
    let mut l = Handout { id: 0, title: "편지".into(), text: "너만 알아라".into(), image: None, shared: false, to: ["리아".to_string(), "나중에".into()].into(), notes: Default::default() };
    gm.send(ClientMsg::PutHandout(l.clone()));
    let (got, popup) = wait(&a, "리아에게", hand);
    // 받은 사람은 다른 누가 아는지 모른다.
    assert!(popup && got.to.len() == 1);
    l = wait(&gm, "GM", hand).0;
    assert_eq!(l.to.len(), 2);
    assert!(!sync(&gm, &b, "1").iter().any(|m| matches!(m, ServerMsg::Handout { .. })));
    b.send(ClientMsg::Note { handout: l.id, text: "?".into() });
    assert!(notice(&b).contains("볼 수 없습니다"));

    // 이름만 바꾸면 이미 아는 사람에게 다시 띄우지 않는다.
    l.title = "불탄 편지".into();
    gm.send(ClientMsg::PutHandout(l.clone()));
    let (got, popup) = wait(&a, "새 이름", hand);
    assert!(!popup && got.title == "불탄 편지");
    // 전체 공개는 새로 알게 된 사람에게만 띄우고, 거두면 따로 알려 준 사람만 남는다.
    gm.send(ClientMsg::PutHandout(Handout { shared: true, ..l.clone() }));
    assert!(!wait(&a, "공개", hand).1 && wait(&b, "공개", hand).1);
    gm.send(ClientMsg::PutHandout(l.clone()));
    wait(&b, "거둠", |e| matches!(e, Event::Msg(ServerMsg::HandoutRemoved(_))).then_some(()));
    assert!(sync(&gm, &a, "2").iter().any(|m| matches!(m, ServerMsg::Handout { .. })));
    gm.send(ClientMsg::PutHandout(Handout { title: " ".into(), ..l }));
    assert!(notice(&gm).contains("이름"));
    drop((gm, a, b, h));

    // 다시 열어도 누가 아는지, 누가 들어왔었는지 남는다.
    let h = Host::start(cfg()).unwrap();
    let v = view(&login(&h, "마스터", "", true));
    assert_eq!((v.handouts[0].to.len(), v.gm.unwrap().roster), (2, vec!["리아".to_string(), "카일".into()]));
    assert_eq!(view(&login(&h, "나중에", "", false)).handouts.len(), 1);
    assert!(view(&login(&h, "카일", "", false)).handouts.is_empty());
}

#[test]
fn characters_speak_roll_lose_sanity_and_grow() {
    let h = host("", 4);
    let gm = login(&h, "마스터", "", true);
    welcome(&gm);
    let (a, b) = (login(&h, "리아", "", false), login(&h, "카일", "", false));
    (welcome(&a), welcome(&b));
    let sheet = |e| if let Event::Msg(ServerMsg::Sheet(s)) = e { Some(s) } else { None };
    let chat = |e| if let Event::Msg(ServerMsg::Chat(c)) = e { (!matches!(c.body, ChatBody::System(_))).then_some(c) } else { None };
    let mut s = Sheet { name: "한세아".into(), ..rt_core::coc::template() };
    s.field_mut("이성").unwrap().value = Value::Pool(60, 99);
    s.field_mut("관찰력").unwrap().mark = true;
    s.field_mut("듣기").unwrap().value = Value::Number(0);
    s.field_mut("듣기").unwrap().mark = true;
    a.send(ClientMsg::PutSheet(s));
    let mut s = wait(&a, "시트", sheet);

    a.send(ClientMsg::SayAs(s.id, "누구 있어요?".into()));
    let c = wait(&b, "대사", chat);
    assert_eq!((c.from.as_str(), c.speaker.as_str()), ("리아", "한세아"));
    // 이름을 바꾸면 바뀐 이름으로 말한다.
    s.name = "한세아(변장)".into();
    a.send(ClientMsg::PutSheet(s.clone()));
    a.send(ClientMsg::RollAs { sheet: s.id, label: "관찰력".into(), expr: "cc(1)<=25".into(), secret: false });
    let c = wait(&b, "굴림", chat);
    assert!(c.speaker == "한세아(변장)" && matches!(&c.body, ChatBody::Roll { roll, .. } if matches!(roll.outcome, rt_core::dice::Outcome::Level(_)) && roll.dice.len() == 2));
    b.send(ClientMsg::SayAs(s.id, "사칭".into()));
    assert!(notice(&b).contains("권한"));
    b.send(ClientMsg::Grow(s.id));
    assert!(notice(&b).contains("권한"));

    // 비밀 이성 판정은 남에게 새지 않고, 잃은 만큼 시트에 남는다.
    a.send(ClientMsg::Sanity { sheet: s.id, bonus: 0, pass: "5".into(), fail: "6+1".into(), secret: true });
    let now = wait(&a, "이성", |e| sheet(e).and_then(|s| if let Value::Pool(n, 99) = s.field("이성").unwrap().value { (n < 60).then_some(n) } else { None }));
    assert!(now == 55 || now == 53, "{now}");
    assert!(notice(&a).contains("일시적 광기"));
    assert!(!sync(&gm, &b, "1").iter().any(|m| matches!(m, ServerMsg::Chat(_) | ServerMsg::Sheet(_))));
    a.send(ClientMsg::Sanity { sheet: s.id, bonus: 0, pass: "0".into(), fail: "많이".into(), secret: false });
    notice(&a);

    // 0인 기능은 반드시 성장하고, 표시는 지워진다.
    a.send(ClientMsg::Grow(s.id));
    let g = wait(&a, "성장", |e| sheet(e).filter(|s| !s.field("듣기").unwrap().mark && s.field("듣기").unwrap().value != Value::Number(0)));
    assert!(!g.field("관찰력").unwrap().mark && matches!(g.field("듣기").unwrap().value, Value::Number(1..=10)));
    a.send(ClientMsg::Grow(s.id));
    assert!(notice(&a).contains("표시"));
}

#[test]
fn players_may_upload_small_token_pictures_only() {
    let h = host("", 4);
    let gm = login(&h, "마스터", "", true);
    welcome(&gm);
    let a = login(&h, "리아", "", false);
    welcome(&a);
    gm.send(ClientMsg::PutToken(token(Control::GmOnly)));
    let t = token_set(&a);
    let img = Arc::new(vec![5u8; 300_000]);
    let hash = a.upload(img.clone());
    a.send(ClientMsg::PutToken(Token { image: Some(hash), ..t }));
    assert_eq!(wait(&gm, "그림", |e| if let Event::Msg(ServerMsg::TokenSet(t)) = e { t.image } else { None }), hash);
    gm.send(ClientMsg::WantAsset(hash));
    assert_eq!(wait(&gm, "에셋", |e| if let Event::Asset(_, b) = e { Some(b) } else { None }), *img);
    a.upload(Arc::new(vec![1; MAX_PLAYER_ASSET + 1]));
    assert!(closed(&a).contains("끊어"));
}
