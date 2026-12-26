//! 실제 소켓으로 호스트 한 명과 여러 플레이어를 붙여 본다.
use rt_core::{campaign::*, draw::*, prop::*, room::*, sheet::*, table::*, tracker::*};
use rt_net::{client::*, proto::*, server::*};
use std::{io::{Read, Write}, sync::Arc, time::{Duration, Instant}};

fn host(password: &str, max: usize) -> Host {
    Host::start(config(password, max)).unwrap()
}

fn config(password: &str, max: usize) -> HostConfig {
    HostConfig { room: "시험방".into(), port: 0, password: password.into(), max_players: max, local_only: true, file: None, invite: false, library: None }
}

/// 테스트가 끝나면 지워지는 저장 파일 자리.
struct Temp(std::path::PathBuf);
impl Temp {
    fn new(n: &str) -> Temp { Temp(std::env::temp_dir().join(format!("rusttable-{n}-{}", std::process::id()))) }
    fn library(&self) -> std::path::PathBuf { self.0.join(rt_net::library::FILE) }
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
fn library(c: &Client) -> Vec<Picture> { wait(c, "라이브러리", |e| if let Event::Msg(ServerMsg::Library(v)) = e { Some(v) } else { None }) }
fn picture(c: &Client) -> (ItemId, Option<Picture>) { wait(c, "자료", |e| if let Event::Msg(ServerMsg::Picture(i, p)) = e { Some((i, p)) } else { None }) }
fn vars(c: &Client) -> Vec<RoomVar> { wait(c, "룸 변수", |e| if let Event::Msg(ServerMsg::Vars(v)) = e { Some(v) } else { None }) }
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

fn with_map(asset: rt_core::table::AssetHash) -> ClientMsg {
    ClientMsg::Setup(Box::new(Setup { map: Some(MapImage { asset, name: "성".into(), size: [10, 10] }), ..Scene::named("").setup() }))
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
    c.send(ClientMsg::Setup(Box::new(Scene::named("").setup())));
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
    gm.send(ClientMsg::PutToken(token(Control::Player("리아".into()))));
    let t = token_set(&gm);
    let mine = token_set(&a);
    token_set(&b);
    assert_eq!(t.pos, [105.0, 105.0]);

    // 드래그 중에는 그대로, 놓으면 칸에 맞춰진다. 움직인 본인도 확정 위치를 받는다.
    a.send(ClientMsg::MoveToken { id: t.id, pos: [200.0, 201.0], done: false });
    assert_eq!(moved(&b), [200.0, 201.0]);
    a.send(ClientMsg::MoveToken { id: t.id, pos: [220.0, 220.0], done: true });
    assert_eq!(moved(&b), [245.0, 245.0]);
    assert_eq!(moved(&a), [245.0, 245.0]);

    // 조작 권한이 있는 사람만 고치고 옮긴다. 층과 권한은 그대로 남는다.
    b.send(ClientMsg::PutToken(Token { name: "가로채기".into(), ..t.clone() }));
    assert!(notice(&b).contains("조작 권한"));
    b.send(ClientMsg::MoveToken { id: t.id, pos: [0.0, 0.0], done: true });
    assert_eq!(moved(&b), [245.0, 245.0]);
    assert!(notice(&b).contains("권한"));
    a.send(ClientMsg::PutToken(Token { name: "겁쟁이".into(), layer: Layer::Gm, control: Control::Anyone, locked: true, ..mine }));
    let e = token_set(&gm);
    assert_eq!((e.name.as_str(), e.layer, e.control, e.locked), ("겁쟁이", Layer::Token, Control::Player("리아".into()), false));
    (token_set(&a), token_set(&b));
    b.send(ClientMsg::PutToken(token(Control::Anyone)));
    assert!(notice(&b).contains("조작 권한"));
    a.send(ClientMsg::RemoveToken(t.id));
    assert!(notice(&a).contains("GM만"));

    // 맵 레이어로 옮기면 권한이 있어도 보기만 하고, 끌어도 원래 위치로 되돌려진다.
    gm.send(ClientMsg::PutToken(Token { layer: Layer::Map, ..t.clone() }));
    (token_set(&a), token_set(&b));
    a.send(ClientMsg::MoveToken { id: t.id, pos: [0.0, 0.0], done: true });
    assert_eq!(moved(&a), [245.0, 245.0]);
    assert!(notice(&a).contains("권한"));
    // 이동 제한은 플레이어만, 위치 고정은 GM까지 막는다.
    for (still, locked, gm_moves) in [(true, false, true), (false, true, false)] {
        gm.send(ClientMsg::PutToken(Token { still, locked, ..t.clone() }));
        (token_set(&gm), token_set(&a), token_set(&b));
        a.send(ClientMsg::MoveToken { id: t.id, pos: [0.0, 0.0], done: true });
        assert_eq!(moved(&a), [245.0, 245.0]);
        notice(&a);
        gm.send(ClientMsg::MoveToken { id: t.id, pos: [245.0, 245.0], done: true });
        moved(&gm);
        if gm_moves { (moved(&a), moved(&b)); } else { assert!(notice(&gm).contains("고정")); }
    }
    gm.send(ClientMsg::PutToken(t.clone()));
    (token_set(&gm), token_set(&a), token_set(&b));
    a.send(ClientMsg::MoveToken { id: t.id, pos: [f32::NAN, 0.0], done: true });
    assert_eq!(moved(&a), [245.0, 245.0]);

    // 편집은 위치를 건드리지 않는다.
    gm.send(ClientMsg::PutToken(Token { name: "대장".into(), pos: [0.0, 0.0], ..t.clone() }));
    let e = token_set(&b);
    assert_eq!((e.name.as_str(), e.pos), ("대장", [245.0, 245.0]));

    // 늦게 들어와도 같은 장면을 본다.
    let (_, scene, _) = welcome(&login(&h, "늦은이", "", false));
    assert_eq!(scene.tokens[&t.id], Token { control: Control::GmOnly, ..e });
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
    gm.send(with_map(hash));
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
    assert!(closed(&a).contains("닫았"));
    let again = Client::connect(Login { addr, name: "리아".into(), password: "".into(), gm_key: None }, || {}).unwrap();
    let why = closed(&again);
    assert!(why.contains("열린 방") || why.contains("응답"), "{why}");
}

/// 쓰던 포트를 다른 프로그램이 차지했으면 빈 포트로 열고, 그 방에도 들어갈 수 있다.
#[test]
fn port_in_use_falls_back() {
    let h = host("", 4);
    let other = Host::start(HostConfig { port: h.port, ..config("", 4) }).unwrap();
    assert_ne!(h.port, other.port);
    welcome(&login(&other, "리아", "", false));
}

#[test]
fn default_port_is_added() {
    assert_eq!(with_port(" 192.168.0.5 "), "192.168.0.5:7777");
    assert_eq!(with_port("192.168.0.5:9000"), "192.168.0.5:9000");
    assert_eq!(with_port("::1"), "[::1]:7777");
    assert_eq!(with_port("[::1]:80"), "[::1]:80");
    // 링크와 코드는 같은 주소로 풀리고, 코드에는 주소가 그대로 드러나지 않는다.
    let code = rt_net::client::lan_code([192, 168, 0, 5].into(), 7777);
    assert!(!code.contains("192") && !code.contains("7777"), "{code}");
    assert_eq!([code.clone(), rt_net::client::link(&code), " 192.168.0.5:7777 ".into()].map(|c| rt_net::client::address(&c)), ["192.168.0.5:7777", "192.168.0.5:7777", "192.168.0.5:7777"]);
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
        gm.send(with_map(hash));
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
    assert!(s.asset(&hash).is_some() && s.asset(&junk).is_none(), "저장소가 따로 없으면 파일에 담는다");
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

    // 숨긴 참가자의 이름은 되돌린 뒤에도 새지 않는다.
    gm.send(ClientMsg::Undo);
    assert!(view(&a).tracker.entries.is_empty());
}

fn sounds(c: &Client) -> Vec<Playing> { wait(c, "소리", |e| if let Event::Msg(ServerMsg::Sound(m)) = e { Some(m) } else { None }) }

#[test]
fn music_and_effects_share_one_clock() {
    let h = host("", 4);
    let gm = login(&h, "마스터", "", true);
    welcome(&gm);
    let a = login(&h, "리아", "", false);
    welcome(&a);
    let id: Vec<_> = (0..4u8).map(|i| gm.upload(Arc::new(vec![i, 9, 9]))).collect();
    let track = |i: usize, effect, secs, repeat| Track { asset: id[i], name: format!("소리 {i}"), effect, secs, volume: 0.5, repeat };
    for t in [track(0, false, 0.5, Some(false)), track(1, false, 100.0, None), track(2, true, 100.0, None), track(3, true, 0.4, Some(true))] { gm.send(ClientMsg::AddTrack(t)); }
    gm.send(ClientMsg::Sound(id[0], SoundCmd::Play));
    assert_eq!((sounds(&a)[0].asset, sounds(&a).len()), (id[0], 0), "반복하지 않는 곡은 끝나면 멎는다");
    gm.send(ClientMsg::Sound(id[0], SoundCmd::Play));
    sounds(&a);
    gm.send(ClientMsg::Sound(id[1], SoundCmd::Play));
    let p = sounds(&a);
    assert!(p.len() == 1 && p[0].asset == id[1] && p[0].repeat && p[0].volume == 0.5);
    // 효과음은 음악과 겹치고, 짧은 것도 켜 두면 되풀이된다.
    gm.send(ClientMsg::Sound(id[2], SoundCmd::Play));
    sounds(&a);
    gm.send(ClientMsg::Sound(id[3], SoundCmd::Play));
    assert_eq!(sounds(&a).len(), 3);
    gm.send(ClientMsg::Sound(id[1], SoundCmd::Seek(40.0)));
    sounds(&a);
    std::thread::sleep(Duration::from_millis(700));
    // 늦게 들어온 사람도 흐르던 위치부터 듣는다.
    let v = view(&login(&h, "늦은이", "", false)).playing;
    let at = |v: &[Playing], i: usize| v.iter().find(|p| p.asset == id[i]).map(|p| p.at);
    assert!((40.6..42.5).contains(&at(&v, 1).unwrap()) && at(&v, 3).unwrap() < 0.4, "{v:?}");
    gm.send(ClientMsg::Sound(id[1], SoundCmd::Pause));
    let was = at(&sounds(&a), 1).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    gm.send(ClientMsg::Sound(id[1], SoundCmd::Resume));
    assert!((at(&sounds(&a), 1).unwrap() - was).abs() < 0.1);
    gm.send(ClientMsg::SetTrack(Track { volume: 0.2, ..track(1, false, 1.0, None) }));
    let p = sounds(&a);
    let one = p.iter().find(|p| p.asset == id[1]).unwrap();
    assert!(one.volume == 0.2 && one.secs == 100.0 && one.at >= was);
    // 효과음은 하나만 골라 멈출 수 있고, 목록에서 지워도 멎는다.
    gm.send(ClientMsg::Sound(id[3], SoundCmd::Stop));
    assert_eq!(sounds(&a).len(), 2);
    gm.send(ClientMsg::RemoveTrack(id[2]));
    assert!(sounds(&a).iter().all(|p| p.asset == id[1]));
    a.send(ClientMsg::Sound(id[1], SoundCmd::Stop));
    assert!(notice(&a).contains("GM만"));
}

fn page(c: &Client) -> (ItemId, Scene, Vec<Prop>) { wait(c, "페이지", |e| if let Event::Msg(ServerMsg::Page { id, scene, props }) = e { Some((id, *scene, props)) } else { None }) }
fn gm_view(c: &Client, mut f: impl FnMut(&GmView) -> bool) -> GmView { wait(c, "GM 정보", |e| if let Event::Msg(ServerMsg::Gm(g)) = e { Some(g).filter(|g| f(g)) } else { None }) }

#[test]
fn everyone_can_look_at_a_different_page() {
    let h = host("", 4);
    let gm = login(&h, "마스터", "", true);
    welcome(&gm);
    let a = login(&h, "리아", "", false);
    welcome(&a);
    let b = login(&h, "카일", "", false);
    welcome(&b);
    gm.send(ClientMsg::PutToken(token(Control::Anyone)));
    let t = token_set(&b);
    token_set(&a);
    // 새 페이지는 만든 GM만 본다.
    gm.send(ClientMsg::AddPage(Box::new(Scene::named("지하"))));
    let (cave, s, _) = page(&gm);
    assert!(s.name == "지하" && s.tokens.is_empty());
    gm.send(ClientMsg::PutToken(token(Control::GmOnly)));
    token_set(&gm);
    let seen = |v: &[ServerMsg]| v.iter().any(|m| matches!(m, ServerMsg::Page { .. } | ServerMsg::TokenSet(_)));
    assert!(!seen(&sync(&gm, &a, "1")));
    gm.send(ClientMsg::SendPage("리아".into(), Some(cave)));
    assert_eq!(page(&a).1.tokens.len(), 1);
    let g = gm_view(&gm, |g| g.places.get("리아") == Some(&cave));
    assert!(g.places["카일"] == 1 && g.places["마스터"] == cave && g.active == 1 && g.pages.len() == 2);
    // 다른 페이지의 일은 전해지지 않고, 그 페이지의 토큰도 만질 수 없다.
    b.send(ClientMsg::MoveToken { id: t.id, pos: [500.0, 500.0], done: true });
    b.send(ClientMsg::MapPing { pos: [1.0, 1.0], focus: false });
    a.send(ClientMsg::MoveToken { id: t.id, pos: [900.0, 900.0], done: true });
    assert!(!sync(&b, &a, "2").iter().any(|m| matches!(m, ServerMsg::TokenMoved { .. } | ServerMsg::MapPing { .. })));
    // 다시 들어와도 보던 페이지가 열린다.
    drop(a);
    wait(&gm, "퇴장", |e| matches!(e, Event::Msg(ServerMsg::Players(p)) if p.len() == 2).then_some(()));
    let a = login(&h, "리아", "", false);
    assert_eq!(view(&a).page, cave);
    gm.send(ClientMsg::AllPage(1));
    assert_eq!(page(&a).1.tokens[&t.id].pos, [525.0, 525.0]);
    assert_eq!(page(&gm).0, 1);
    a.send(ClientMsg::LookPage(cave));
    assert!(notice(&a).contains("GM만"));
    gm.send(ClientMsg::CopyPage(cave));
    let (copy, s, _) = page(&gm);
    assert!(s.name == "지하 사본" && s.tokens.len() == 1 && s.tokens.iter().all(|(k, t)| *k == t.id));
    gm.send(ClientMsg::RemovePage(copy));
    assert_eq!(page(&gm).0, 1);
    // 지운 페이지도 되돌리면 살아난다.
    gm.send(ClientMsg::Undo);
    assert!(view(&gm).gm.unwrap().pages.iter().any(|p| p.id == copy));
}

#[test]
fn props_dice_decks_and_timers() {
    let h = host("", 4);
    let gm = login(&h, "마스터", "", true);
    welcome(&gm);
    let a = login(&h, "리아", "", false);
    welcome(&a);
    let prop = |c: &Client| wait(c, "물건", |e| if let Event::Msg(ServerMsg::Prop(_, Some(p))) = e { Some(p) } else { None });
    let gone = |c: &Client| wait(c, "물건 치움", |e| if let Event::Msg(ServerMsg::Prop(i, None)) = e { Some(i) } else { None });
    let base = |kind| Prop { id: 0, page: Some(1), name: "점술".into(), pos: [100.0, 100.0], size: [70.0, 100.0], angle: 0.0, order: 1, locked: false, layer: Layer::Token, owner: String::new(), open: true, kind };
    let card = |n: u8| Card { front: [n; 32], name: format!("{n}") };
    gm.send(ClientMsg::PutProp(base(PropKind::Deck { cards: vec![card(1), card(2)], back: Some([9; 32]), up: false })));
    let d = prop(&a);
    assert!(matches!(&d.kind, PropKind::Deck { cards, .. } if cards.len() == 2 && cards.iter().all(|c| c.front == NO_ASSET)));
    a.send(ClientMsg::ActProp(d.id, PropAct::Draw));
    prop(&a);
    let c = prop(&a);
    assert!(matches!(c.kind, PropKind::Image { front, up: true, deck: Some(i), .. } if front == [2; 32] && i == d.id) && c.pos[0] > 150.0);
    // 고치는 사이에 뽑은 카드가 되살아나지 않는다.
    gm.send(ClientMsg::PutProp(Prop { name: "타로".into(), ..base(PropKind::Deck { cards: vec![card(1), card(2)], back: None, up: true }) }.with_id(d.id)));
    assert!(matches!(&prop(&a).kind, PropKind::Deck { cards, .. } if cards.len() == 1));
    a.send(ClientMsg::ActProp(d.id, PropAct::Add(card(3))));
    assert!(notice(&a).contains("GM만"));
    a.send(ClientMsg::ActProp(d.id, PropAct::Put(c.id)));
    assert_eq!((gone(&gm), gone(&a)), (c.id, c.id));
    prop(&a);
    gm.send(ClientMsg::ActProp(d.id, PropAct::Draw));
    gm.send(ClientMsg::ActProp(d.id, PropAct::Gather));
    gone(&a);
    assert!(matches!(&prop(&a).kind, PropKind::Deck { cards, .. } if cards.len() == 2));

    gm.send(ClientMsg::PutProp(Prop { page: None, open: false, ..base(PropKind::Dice { sides: 6, value: 1 }) }));
    let dice = prop(&a);
    a.send(ClientMsg::ActProp(dice.id, PropAct::Roll));
    assert!(notice(&a).contains("GM만"));
    gm.send(ClientMsg::ActProp(dice.id, PropAct::Roll));
    let total = wait(&a, "굴림", |e| if let Event::Msg(ServerMsg::Chat(ChatEntry { body: ChatBody::Roll { roll, .. }, .. })) = e { Some(roll.total) } else { None });
    assert!(matches!(prop(&a).kind, PropKind::Dice { value, .. } if value as i64 == total));

    gm.send(ClientMsg::PutProp(base(PropKind::Timer { total: 1.0, left: 1.0, running: false })));
    let t = prop(&a);
    gm.send(ClientMsg::ActProp(t.id, PropAct::Start));
    prop(&a);
    std::thread::sleep(Duration::from_millis(400));
    let v = view(&login(&h, "늦은이", "", false));
    assert!(v.props.len() == 3 && v.props.iter().any(|p| matches!(p.kind, PropKind::Timer { left, running: true, .. } if (0.3..0.7).contains(&left))), "{v:?}");
    assert!(matches!(prop(&a).kind, PropKind::Timer { left, running: false, .. } if left == 0.0));
    // 다른 페이지로 가면 모든 페이지에 두는 것만 남는다.
    gm.send(ClientMsg::AddPage(Box::new(Scene::named("지하"))));
    let (id, _, props) = page(&gm);
    assert!(props.len() == 1 && props[0].id == dice.id);
    gm.send(ClientMsg::AllPage(id));
    assert_eq!(page(&a).2.len(), 1);
    gm.send(ClientMsg::PutProp(Prop { layer: Layer::Gm, ..dice.clone() }));
    assert_eq!(gone(&a), dice.id);
    gm.send(ClientMsg::MoveProp { id: dice.id, pos: [9.0, 9.0], done: true });
    assert_eq!(prop(&gm).pos, [100.0, 100.0]);
    assert_eq!(prop(&gm).pos, [9.0, 9.0]);
}

trait WithId { fn with_id(self, id: ItemId) -> Self; }
impl WithId for Prop { fn with_id(self, id: ItemId) -> Prop { Prop { id, ..self } } }

#[test]
fn gm_undoes_only_what_the_gm_did() {
    let h = host("", 4);
    let gm = login(&h, "마스터", "", true);
    welcome(&gm);
    let a = login(&h, "리아", "", false);
    welcome(&a);
    let history = |c: &Client| wait(c, "기록", |e| if let Event::Msg(ServerMsg::History { undo, redo }) = e { Some((undo.len(), redo.len())) } else { None });
    history(&gm);
    for i in 0..7 { gm.send(ClientMsg::PutToken(Token { pos: [100.0 * i as f32, 0.0], ..token(Control::Anyone) })); }
    let ids: Vec<_> = (0..7).map(|_| token_set(&a).id).collect();
    // 끄는 동안의 여러 메시지는 한 번의 일이다.
    for (x, done) in [(300.0, false), (400.0, false), (500.0, true)] { gm.send(ClientMsg::MoveToken { id: ids[0], pos: [x, 0.0], done }); }
    // 밀린 이동은 합쳐서 오므로 개수를 세지 않고 마지막 자리를 기다린다.
    while moved(&a)[0] < 450.0 {}
    a.send(ClientMsg::MoveToken { id: ids[1], pos: [900.0, 900.0], done: true });
    moved(&a);
    gm.send(ClientMsg::Undo);
    let v = view(&a);
    assert!(v.scene.tokens[&ids[0]].pos[0] < 100.0 && v.scene.tokens[&ids[1]].pos[0] > 800.0);
    for _ in 0..5 { gm.send(ClientMsg::Undo); }
    assert!(wait(&gm, "끝", |e| if let Event::Msg(ServerMsg::Notice(n)) = e { Some(n).filter(|n| !n.starts_with("되돌림")) } else { None }).contains("없습니다"));
    sync(&gm, &a, "x");
    gm.send(ClientMsg::Redo);
    assert_eq!(view(&a).scene.tokens.len(), 4, "다섯 번까지만 되돌린다");
    // 플레이어의 되돌리기는 자기가 한 일에만 듣는다.
    sync(&gm, &gm, "여기까지");
    a.send(ClientMsg::Undo);
    let v = view(&gm);
    assert!(v.scene.tokens[&ids[1]].pos[0] < 200.0 && v.scene.tokens.len() == 4);
    a.send(ClientMsg::Undo);
    assert!(wait(&a, "끝", |e| if let Event::Msg(ServerMsg::Notice(n)) = e { Some(n).filter(|n| !n.starts_with("되돌림")) } else { None }).contains("없습니다"));
    // 그 사이 권한을 잃었으면 다시 하지 못한다.
    gm.send(ClientMsg::PutToken(Token { control: Control::GmOnly, ..v.scene.tokens[&ids[1]].clone() }));
    sync(&gm, &a, "y");
    a.send(ClientMsg::Redo);
    assert!(notice(&a).contains("권한이 없어"));
}

#[test]
fn shared_assets_live_across_sessions_and_users() {
    let dir = Temp::new("library");
    let cfg = |n: &str| HostConfig { file: Some(dir.0.join(format!("{n}.rtable"))), library: Some(dir.library()), ..config("", 4) };
    let pic = |name: &str, asset, shared| Picture { id: 0, shelf: Shelf::Front, name: name.into(), asset, size: [10, 10], owner: "거짓".into(), shared, secs: 0.0 };
    let hash;
    {
        let h = Host::start(cfg("가")).unwrap();
        let gm = login(&h, "마스터", "", true);
        welcome(&gm);
        let a = login(&h, "리아", "", false);
        welcome(&a);
        hash = gm.upload(Arc::new(vec![5; 500]));
        gm.send(ClientMsg::PutPicture(pic("성", hash, true)));
        let p = picture(&a).1.unwrap();
        assert_eq!(p.owner, "마스터");
        // 남이 올린 것은 쓰기만 하고 고치거나 지우지 못한다.
        a.send(ClientMsg::PutPicture(Picture { name: "낙서".into(), ..p.clone() }));
        assert!(notice(&a).contains("올린 사람과 GM만"));
        a.send(ClientMsg::RemovePicture(p.id));
        assert!(notice(&a).contains("올린 사람과 GM만"));
        gm.send(ClientMsg::PutPicture(Picture { shared: false, name: "비밀 성".into(), ..p.clone() }));
        assert_eq!(picture(&a), (p.id, None), "GM만 보는 자료는 이름도 보내지 않는다");
        gm.send(ClientMsg::PutPicture(Picture { shelf: Shelf::Marker, name: "깃발".into(), ..p }));
        picture(&a);
        let own = a.upload(Arc::new(vec![6; 50]));
        a.send(ClientMsg::PutPicture(pic("내 얼굴", own, true)));
        let mine = picture(&a).1.unwrap();
        a.send(ClientMsg::RemovePicture(mine.id));
        assert_eq!(picture(&a), (mine.id, None));
        gm.send(with_map(hash));
        sync(&gm, &gm, "끝");
    }
    // 다른 세션에서도 보이고, 쓰는 세션이 있으면 원본은 지워지지 않는다.
    let h = Host::start(cfg("나")).unwrap();
    let gm = login(&h, "마스터", "", true);
    let l = library(&gm);
    assert_eq!((l.len(), l[0].shelf, l[0].asset, l[0].name.as_str()), (1, Shelf::Marker, hash, "깃발"));
    let a = login(&h, "카일", "", false);
    assert_eq!(library(&a).len(), 1);
    a.send(ClientMsg::WantAsset(hash));
    assert_eq!(wait(&a, "그림", |e| if let Event::Asset(_, b) = e { Some(b.len()) } else { None }), 500);
    gm.send(ClientMsg::RemovePicture(l[0].id));
    assert!(notice(&gm).contains("원본은 남겨"));
    drop((gm, a, h));
    let h = Host::start(cfg("가")).unwrap();
    let gm = login(&h, "마스터", "", true);
    assert!(view(&gm).gm.unwrap().missing.is_empty());
    gm.send(ClientMsg::WantAsset(hash));
    assert_eq!(wait(&gm, "그림", |e| if let Event::Asset(_, b) = e { Some(b.len()) } else { None }), 500);
}

/// v0.6 형식의 파일을 직접 만든다.
fn old_file(path: &std::path::Path, picture: &[u8]) {
    let h = rt_net::hash_asset(picture);
    let list = serde_json::to_string(&h).unwrap();
    let db = rusqlite::Connection::open(path).unwrap();
    db.execute_batch("CREATE TABLE meta(k TEXT PRIMARY KEY, v); CREATE TABLE assets(hash BLOB PRIMARY KEY, data BLOB NOT NULL); CREATE TABLE snapshots(id INTEGER PRIMARY KEY AUTOINCREMENT, time INTEGER NOT NULL, label TEXT NOT NULL, auto INTEGER NOT NULL, state TEXT NOT NULL);").unwrap();
    let state = format!(r#"{{"name":"옛 모험","scenes":{{"1":{{"name":"첫 페이지","map":{{"asset":{list},"name":"성","size":[10,10]}},"tokens":{{"5":{{"id":5,"name":"고블린","pos":[35.0,35.0],"cells":1.0,"color":[1,2,3],"image":null,"control":"GmOnly","layer":"Token","sees":true,"darkvision":0.0,"light":0.0}}}}}}}},"active":1,"library":[{{"id":7,"shelf":"Front","name":"옛 성","asset":{list},"size":[10,10]}}],"library_ready":true,"props":{{"6":{{"id":6,"page":1,"name":"함정","pos":[9.0,9.0],"size":[50.0,50.0],"angle":0.0,"order":1,"locked":false,"hidden":true,"open":true,"kind":{{"Dice":{{"sides":6,"value":1}}}}}}}},"next_id":8}}"#);
    db.execute("INSERT INTO meta VALUES('format',3)", []).unwrap();
    db.execute("INSERT INTO meta VALUES('state',?1)", [state]).unwrap();
    db.execute("INSERT INTO assets VALUES(?1,?2)", rusqlite::params![&h[..], picture]).unwrap();
}

#[test]
fn old_sessions_move_to_the_shared_store_with_a_backup() {
    let dir = Temp::new("migrate");
    std::fs::create_dir_all(&dir.0).unwrap();
    old_file(&dir.file(), &[8; 700]);
    let sibling = dir.0.join("다른 모험.rtable");
    old_file(&sibling, &[9; 900]);
    let before = (std::fs::read(dir.file()).unwrap(), std::fs::read(&sibling).unwrap());
    let h = Host::start(HostConfig { file: Some(dir.file()), library: Some(dir.library()), ..config("", 4) }).unwrap();
    let gm = login(&h, "마스터", "", true);
    let v = view(&gm);
    assert!(v.scene.tokens[&5].name == "고블린" && v.props[0].layer == Layer::Gm && v.gm.unwrap().missing.is_empty());
    let a = login(&h, "리아", "", false);
    assert!(library(&a).is_empty(), "GM만 보던 자료가 저절로 공개되면 안 된다");
    // 열지 않은 세션의 자료도 뒤에서 옮겨 온다.
    let end = Instant::now() + Duration::from_secs(10);
    let mut l = library(&gm);
    while l.len() < 2 && Instant::now() < end { l = library(&gm); }
    assert!(l.len() == 2 && l.iter().all(|p| p.name == "옛 성" && !p.shared));
    gm.send(ClientMsg::WantAsset(rt_net::hash_asset(&[9; 900])));
    assert_eq!(wait(&gm, "그림", |e| if let Event::Asset(_, b) = e { Some(b.len()) } else { None }), 900);
    assert_eq!(std::fs::read(rt_net::store::backup_path(&dir.file(), 3)).unwrap(), before.0);
    assert_eq!(std::fs::read(&sibling).unwrap(), before.1, "다른 세션 파일은 읽기만 한다");
}

#[test]
fn sessions_export_and_load() {
    let dir = Temp::new("export");
    let cfg = |n: &str, l: &str| HostConfig { file: Some(dir.0.join(format!("{n}.rtable"))), library: Some(dir.0.join(l)), ..config("", 4) };
    let out = dir.0.join("내보낸 세션.rtable");
    let get = |r: std::sync::mpsc::Receiver<Result<usize, String>>| r.recv_timeout(Duration::from_secs(20)).unwrap();
    let hash;
    {
        let h = Host::start(cfg("가", "하나.db")).unwrap();
        let gm = login(&h, "마스터", "", true);
        welcome(&gm);
        hash = gm.upload(Arc::new(vec![3; 4000]));
        gm.send(with_map(hash));
        gm.send(ClientMsg::PutToken(Token { note: "비밀".into(), ..token(Control::Anyone) }));
        gm.send(ClientMsg::PutVar(RoomVar { id: 0, name: "독".into(), value: VarValue::Number(2.0), read: Control::Anyone, write: Control::GmOnly }));
        gm.send(ClientMsg::SetExt("turns".into(), ExtState { on: true, ..Default::default() }));
        sync(&gm, &gm, "남길 말");
        assert_eq!(get(h.export(out.clone())), Ok(0));
    }
    // 저장소가 다른 PC에서도 그림까지 되살아난다.
    let h = Host::start(cfg("나", "둘.db")).unwrap();
    let gm = login(&h, "마스터", "", true);
    welcome(&gm);
    let a = login(&h, "리아", "", false);
    welcome(&a);
    gm.send(ClientMsg::PutToken(Token { name: "지금 것".into(), ..token(Control::Anyone) }));
    sync(&gm, &gm, "지금 말");
    std::fs::write(dir.0.join("가짜.rtable"), vec![b'x'; 3000]).unwrap();
    assert!(get(h.load(dir.0.join("가짜.rtable"))).is_err());
    {
        let db = rusqlite::Connection::open(dir.0.join("미래.rtable")).unwrap();
        db.execute_batch("CREATE TABLE meta(k TEXT PRIMARY KEY, v); INSERT INTO meta VALUES('format', 999);").unwrap();
    }
    assert!(get(h.load(dir.0.join("미래.rtable"))).unwrap_err().contains("더 새로운"));
    assert!(sync(&gm, &a, "그대로").iter().all(|m| !matches!(m, ServerMsg::View(_))));
    assert_eq!(get(h.load(out)), Ok(0));
    let v = view(&a);
    let t = v.scene.tokens.values().next().unwrap();
    assert!(v.scene.tokens.len() == 1 && t.name == "고블린" && t.note.is_empty() && v.vars.len() == 1 && v.log.iter().any(|e| e.body == ChatBody::Say("남길 말".into())));
    assert!(view(&gm).gm.unwrap().exts["turns"].on);
    a.send(ClientMsg::WantAsset(hash));
    assert_eq!(wait(&a, "그림", |e| if let Event::Asset(_, b) = e { Some(b.len()) } else { None }), 4000);
    // 덮어쓴 세션은 백업에 남는다.
    let (_, old) = rt_net::store::Store::open(&dir.0.join("백업").join("나 1.rtable")).unwrap();
    assert!(old.unwrap().0.scenes[&1].tokens.values().any(|t| t.name == "지금 것"));
}

#[test]
fn bars_follow_sheets_and_respect_permissions() {
    let h = host("", 4);
    let gm = login(&h, "마스터", "", true);
    welcome(&gm);
    let a = login(&h, "리아", "", false);
    welcome(&a);
    let b = login(&h, "카일", "", false);
    welcome(&b);
    let sheet = |e| if let Event::Msg(ServerMsg::Sheet(s)) = e { Some(s) } else { None };
    a.send(ClientMsg::PutSheet(Sheet { name: "리아".into(), ..Sheet::templates().remove(0) }));
    let s = wait(&gm, "시트", sheet);
    let mut t = Token { sheet: Some(s.id), note: "비밀".into(), ..token(Control::Player("리아".into())) };
    t.bars[0] = Bar { on: true, field: Some("체력".into()), view: Share::All, ..Default::default() };
    t.bars[1] = Bar { on: true, now: 4, max: Some(9), view: Share::Gm, edit: Share::Gm, ..Default::default() };
    gm.send(ClientMsg::PutToken(t.clone()));
    gm.send(ClientMsg::PutToken(t));
    let (x, y) = (token_set(&a), token_set(&a));
    assert!(x.bars[0].text() == "10/10" && !x.bars[1].on && x.note.is_empty());
    let seen = token_set(&b);
    assert!(seen.bars[0].text() == "10/10" && seen.sheet.is_none());
    token_set(&b);
    // 시트를 고치면 같은 시트에 연결된 토큰이 모두 바뀐다.
    a.send(ClientMsg::EditField { sheet: s.id, section: 0, field: 0, value: Value::Pool(6, 10) });
    assert_eq!([token_set(&b), token_set(&b)].map(|t| t.bars[0].now), [6, 6]);
    // 바를 고치면 시트가 바뀐다.
    a.send(ClientMsg::SetBar { token: y.id, bar: 0, now: 2, max: None });
    assert_eq!([token_set(&b), token_set(&b)].map(|t| t.bars[0].text()), ["2/10", "2/10"]);
    assert!(wait(&gm, "시트", |e| sheet(e).filter(|s| s.field("체력").unwrap().value == Value::Pool(2, 10))).id == s.id);
    b.send(ClientMsg::SetBar { token: y.id, bar: 0, now: 0, max: None });
    assert!(notice(&b).contains("권한"));
    a.send(ClientMsg::SetBar { token: y.id, bar: 1, now: 0, max: None });
    assert!(notice(&a).contains("권한"));
    // 바를 고친 것도 되돌릴 수 있고, 시트까지 함께 돌아온다.
    a.send(ClientMsg::Undo);
    let v = view(&b);
    assert!(v.scene.tokens.values().all(|t| t.bars[0].now == 6));
    assert!(view(&gm).sheets[0].field("체력").unwrap().value == Value::Pool(6, 10));
    // 기본 토큰으로 저장한다.
    gm.send(ClientMsg::KeepToken(x.id));
    let g = gm_view(&gm, |g| !g.defaults.is_empty());
    assert!(g.defaults[&s.id].note == "비밀" && g.defaults[&s.id].sheet == Some(s.id));
}

#[test]
fn party_pings_text_and_pins() {
    let h = host("", 4);
    let gm = login(&h, "마스터", "", true);
    welcome(&gm);
    let a = login(&h, "리아", "", false);
    welcome(&a);
    let b = login(&h, "카일", "", false);
    welcome(&b);
    for i in 0..3 { gm.send(ClientMsg::PutToken(Token { pos: [40.0 + 70.0 * i as f32, 40.0], name: format!("일행 {i}"), note: "메모".into(), ..token(Control::Anyone) })); }
    let ids: Vec<_> = (0..3).map(|_| token_set(&a).id).collect();
    gm.send(ClientMsg::PlaceParty([500.0, 500.0]));
    assert!(notice(&gm).contains("등록한 토큰"));
    gm.send(ClientMsg::Party(ids.clone()));
    assert_eq!(gm_view(&gm, |g| !g.party.is_empty()).party, ids);
    // 새 페이지로 데려가도 토큰의 정보는 그대로다.
    gm.send(ClientMsg::AddPage(Box::new(Scene::named("동굴"))));
    let (id, ..) = page(&gm);
    gm.send(ClientMsg::PlaceParty([500.0, 500.0]));
    let v: Vec<Token> = (0..3).map(|_| token_set(&gm)).collect();
    assert!(v.iter().enumerate().all(|(i, t)| t.id == ids[i] && t.note == "메모" && !v[..i].iter().any(|o| o.pos == t.pos) && (t.pos[0] - 500.0).abs() < 200.0));
    assert!((0..3).all(|_| wait(&a, "떠남", |e| if let Event::Msg(ServerMsg::TokenRemoved(i)) = e { Some(i) } else { None }) > 0));
    gm.send(ClientMsg::AllPage(id));
    assert_eq!(page(&a).1.tokens.len(), 3);
    page(&b);

    let ping = |c: &Client| wait(c, "핑", |e| if let Event::Msg(ServerMsg::MapPing { by, focus, .. }) = e { Some((by, focus)) } else { None });
    a.send(ClientMsg::MapPing { pos: [5.0; 2], focus: true });
    assert!(notice(&a).contains("GM만"));
    gm.send(ClientMsg::MapPing { pos: [5.0; 2], focus: true });
    assert_eq!((ping(&a), ping(&b)), (("마스터".into(), true), ("마스터".into(), true)));

    // 플레이어는 토큰 레이어에 글과 핀을 놓고 자기 것만 고친다.
    let base = |kind| Prop { id: 0, page: None, name: String::new(), pos: [100.0, 100.0], size: [70.0, 40.0], angle: 0.0, order: 1, locked: false, layer: Layer::Gm, owner: "가짜".into(), open: true, kind };
    let prop = |c: &Client| wait(c, "물건", |e| if let Event::Msg(ServerMsg::Prop(_, Some(p))) = e { Some(p) } else { None });
    a.send(ClientMsg::PutProp(base(PropKind::Text(Text { text: "여기".into(), bold: true, ..Default::default() }))));
    let t = prop(&b);
    assert!(t.layer == Layer::Token && t.owner == "리아" && t.page == Some(id) && !t.open);
    b.send(ClientMsg::RemoveProp(t.id));
    assert!(notice(&b).contains("내가 놓은"));
    b.send(ClientMsg::MoveProp { id: t.id, pos: [9.0, 9.0], done: true });
    assert!(notice(&b).contains("권한"));
    a.send(ClientMsg::PutProp(base(PropKind::Dice { sides: 6, value: 1 })));
    assert!(notice(&a).contains("글과 핀만"));
    gm.send(ClientMsg::PutProp(base(PropKind::Pin { color: [1, 2, 3], text: "매복".into() })));
    assert!(!sync(&gm, &b, "끝").iter().any(|m| matches!(m, ServerMsg::Prop(_, Some(p)) if matches!(p.kind, PropKind::Pin { .. }))));
    a.send(ClientMsg::RemoveProp(t.id));
    a.send(ClientMsg::Undo);
    assert!(view(&b).props.iter().any(|p| p.id == t.id && matches!(&p.kind, PropKind::Text(x) if x.bold && x.text == "여기")));
}

#[test]
fn room_variables_settings_and_extensions() {
    let h = host("", 4);
    let gm = login(&h, "마스터", "", true);
    welcome(&gm);
    let a = login(&h, "리아", "", false);
    welcome(&a);
    let var = |name: &str, value, read, write| RoomVar { id: 0, name: name.into(), value, read, write };
    gm.send(ClientMsg::PutVar(var("배신자", VarValue::Text("카일".into()), Control::GmOnly, Control::GmOnly)));
    assert!(vars(&a).is_empty());
    gm.send(ClientMsg::PutVar(var("경보", VarValue::Number(3.0), Control::Anyone, Control::Player("리아".into()))));
    let v = vars(&a);
    assert!(v.len() == 1 && v[0].write == Control::Anyone && !format!("{v:?}").contains("카일"));
    a.send(ClientMsg::SetVar(v[0].id, VarValue::Number(5.0)));
    assert_eq!(vars(&a)[0].value, VarValue::Number(5.0));
    a.send(ClientMsg::SetVar(v[0].id, VarValue::Bool(true)));
    assert!(notice(&a).contains("올바르지"));
    a.send(ClientMsg::PutVar(var("몰래", VarValue::Bool(true), Control::Anyone, Control::Anyone)));
    assert!(notice(&a).contains("GM만"));
    let total = |c: &Client| wait(c, "굴림", |e| if let Event::Msg(ServerMsg::Chat(ChatEntry { body: ChatBody::Roll { roll, .. }, .. })) = e { Some(roll.total) } else { None });
    a.send(ClientMsg::Roll { label: "".into(), expr: "{경보}*2".into(), secret: false });
    assert_eq!(total(&a), 10);
    a.send(ClientMsg::Roll { label: "".into(), expr: "{배신자}".into(), secret: false });
    assert!(notice(&a).contains("없습니다"));

    // 확장은 등록된 것만 켤 수 있고, 켜야 움직인다.
    a.send(ClientMsg::SetExt("turns".into(), ExtState { on: true, ..Default::default() }));
    assert!(notice(&a).contains("GM만"));
    gm.send(ClientMsg::SetExt("악성".into(), ExtState { on: true, ..Default::default() }));
    assert!(notice(&gm).contains("등록되지 않은"));
    let fight = |round, turn| Tracker { entries: ["리아", "고블린"].map(|n| Entry { name: n.into(), init: 1, token: None, hidden: false, conditions: vec![] }).to_vec(), round, turn };
    gm.send(ClientMsg::SetTracker(fight(1, 0)));
    gm.send(ClientMsg::SetExt("turns".into(), ExtState { on: true, ..Default::default() }));
    gm.send(ClientMsg::SetTracker(fight(1, 1)));
    let said = |c: &Client, mark: &str| chats_until(c, mark).into_iter().filter(|b| matches!(b, ChatBody::System(s) if s.contains("차례"))).count();
    gm.send(ClientMsg::Say("하나".into()));
    assert_eq!(said(&a, "하나"), 1);
    gm.send(ClientMsg::SetExt("turns".into(), ExtState { on: false, config: [("round".to_string(), VarValue::Bool(true))].into() }));
    gm.send(ClientMsg::SetTracker(fight(2, 0)));
    gm.send(ClientMsg::Say("둘".into()));
    assert_eq!(said(&a, "둘"), 0);

    // 룸 설정: 이름, 비밀번호, 플레이어 권한, 내보내기.
    let rules = Rules { draw: false, upload: false, ping: false };
    a.send(ClientMsg::SetRoom(Box::new(RoomSettings { name: "점령".into(), max_players: 1, password: None, rules })));
    assert!(notice(&a).contains("GM만"));
    gm.send(ClientMsg::SetRoom(Box::new(RoomSettings { name: "새 이름".into(), max_players: 2, password: Some("암호".into()), rules })));
    wait(&a, "룸", |e| matches!(e, Event::Msg(ServerMsg::Room { name, .. }) if name == "새 이름").then_some(()));
    for m in [ClientMsg::MapPing { pos: [1.0; 2], focus: false }, ClientMsg::Draw(0, Drawing::new(Shape::Line { from: [0.0; 2], to: [9.0, 0.0] }, [1, 2, 3])), ClientMsg::PutPicture(Picture { id: 0, shelf: Shelf::Front, name: "x".into(), asset: [1; 32], size: [1, 1], owner: String::new(), shared: true, secs: 0.0 })] {
        a.send(m);
        assert!(notice(&a).contains("막아 두었습니다"));
    }
    assert!(closed(&login(&h, "카일", "", false)).contains("비밀번호"));
    let c = login(&h, "카일", "암호", false);
    welcome(&c);
    gm.send(ClientMsg::Kick("카일".into()));
    assert!(closed(&c).contains("내보냈습니다"));
}

#[test]
fn drawings_belong_to_their_owner() {
    let h = host("", 4);
    let a = login(&h, "리아", "", false);
    welcome(&a);
    let b = login(&h, "카일", "", false);
    welcome(&b);
    let line = Drawing { layer: Layer::Map, width: 2.0, ..Drawing::new(Shape::Line { from: [0.0; 2], to: [90.0, 0.0] }, [1, 2, 3]) };
    a.send(ClientMsg::Draw(0, line.clone()));
    let id = wait(&b, "그림", |e| if let Event::Msg(ServerMsg::Drawing(id, Some(d))) = e { assert!(d.owner == "리아" && d.layer == Layer::Token); Some(id) } else { None });
    b.send(ClientMsg::Erase(id));
    assert!(notice(&b).contains("다른 사람"));
    b.send(ClientMsg::Draw(id, line.clone()));
    assert!(notice(&b).contains("다른 사람"));
    // 지우개는 자기 그림만, 닿은 곳만 지운다.
    let rub = |layer| ClientMsg::Rub { layer, path: vec![[45.0, 0.0]], radius: 5.0, strength: 1.0 };
    b.send(rub(Layer::Token));
    a.send(rub(Layer::Token));
    let piece = |c: &Client| wait(c, "조각", |e| if let Event::Msg(ServerMsg::Drawing(id, Some(d))) = e { Some((id, d)) } else { None });
    let (one, two) = (piece(&b), piece(&b));
    assert!(one.0 == id && one.1.shape.points().last().unwrap()[0] < 41.0 && two.1.shape.points()[0][0] > 49.0);
    a.send(ClientMsg::Erase(id));
    wait(&b, "지움", |e| matches!(e, Event::Msg(ServerMsg::Drawing(_, None))).then_some(()));
    // 맵 레이어의 그림은 GM이 나중에도 고치고, GM 레이어의 그림은 새지 않는다.
    let gm = login(&h, "마스터", "", true);
    welcome(&gm);
    gm.send(ClientMsg::Draw(0, line.clone()));
    let (m, d) = piece(&b);
    assert_eq!(d.layer, Layer::Map);
    gm.send(ClientMsg::Draw(m, Drawing { shape: d.shape.shifted([10.0, 0.0]), ..d }));
    assert_eq!(piece(&b).1.shape.points()[0], [10.0, 0.0]);
    a.send(rub(Layer::Map));
    gm.send(rub(Layer::Token));
    gm.send(ClientMsg::Draw(0, Drawing { layer: Layer::Gm, ..line }));
    assert!(!sync(&gm, &b, "끝").iter().any(|x| matches!(x, ServerMsg::Drawing(i, d) if *i == m || d.is_some())));
    gm.send(ClientMsg::EraseAll(Layer::Map));
    wait(&b, "모두 지움", |e| matches!(e, Event::Msg(ServerMsg::Drawing(i, None)) if i == m).then_some(()));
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
fn players_may_change_their_token_picture() {
    let h = host("", 4);
    let gm = login(&h, "마스터", "", true);
    welcome(&gm);
    let a = login(&h, "리아", "", false);
    welcome(&a);
    gm.send(ClientMsg::PutToken(token(Control::Anyone)));
    let t = token_set(&a);
    token_set(&gm);
    let img = Arc::new(vec![5u8; 300_000]);
    let hash = a.upload(img.clone());
    a.send(ClientMsg::PutToken(Token { image: Some(hash), ..t }));
    assert_eq!(wait(&gm, "그림", |e| if let Event::Msg(ServerMsg::TokenSet(t)) = e { t.image } else { None }), hash);
    gm.send(ClientMsg::WantAsset(hash));
    assert_eq!(wait(&gm, "에셋", |e| if let Event::Asset(_, b) = e { Some(b) } else { None }), *img);
    a.upload(Arc::new(vec![1; MAX_PLAYER_ASSET + 1]));
    assert!(closed(&a).contains("끊어"));
}
