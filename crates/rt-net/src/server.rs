//! GM의 PC에서 도는 호스트. 상태는 [`Room`] 태스크 하나만 고치므로 잠금이 없다.
use crate::{proof, proto::*, script::{self, Effect}, store::{Store, AUTO_LABEL}, wire::{self, Assembler, Blob, Frame, Progress}};
use rand::{Rng, RngCore};
use rt_core::{campaign::*, coc, dice, sheet::{Sheet, Value}, table::*};
use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket},
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::{io::{AsyncRead, AsyncWrite}, net::TcpListener, sync::{mpsc, Semaphore}, time::timeout};

const LOG_KEEP: usize = 300;
/// 받는 쪽이 이만큼 밀리면 끊는다. 느린 한 명 때문에 호스트 메모리가 늘지 않게 한다.
const QUEUE: usize = 4096;
const HELLO_WAIT: Duration = Duration::from_secs(10);
pub(crate) const IDLE_WAIT: Duration = Duration::from_secs(25);
const SAVE_EVERY: Duration = Duration::from_secs(20);
const SNAPSHOT_EVERY: Duration = Duration::from_secs(600);
pub(crate) const ALPN: &[u8] = b"rusttable/2";

#[derive(Clone, Debug)]
pub struct HostConfig {
    /// 새 캠페인일 때 쓰는 이름. 저장된 캠페인을 열면 파일에 적힌 이름을 쓴다.
    pub room: String,
    pub port: u16,
    pub password: String,
    pub max_players: usize,
    /// 이 PC에서만 접속할 수 있는 준비 모드.
    pub local_only: bool,
    /// 저장 파일. 없으면 저장하지 않는다.
    pub file: Option<PathBuf>,
    /// 초대 코드로도 접속을 받는다. 공개 릴레이를 거쳐 NAT를 넘는다.
    pub invite: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Invite { Off, Opening, Ready(String), Failed(String) }

/// 실행 중인 호스트. 버리면 저장하고 서버를 닫는다.
pub struct Host {
    pub port: u16,
    /// GM 클라이언트만 아는 일회용 열쇠.
    pub gm_key: String,
    invite: Arc<Mutex<Invite>>,
    events: mpsc::Sender<Event>,
    rt: Option<tokio::runtime::Runtime>,
}

impl Host {
    pub fn start(cfg: HostConfig) -> Result<Host, String> {
        let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(3).enable_all().build().map_err(|e| e.to_string())?;
        let ip = if cfg.local_only { Ipv4Addr::LOCALHOST } else { Ipv4Addr::UNSPECIFIED };
        let listener = rt.block_on(TcpListener::bind((ip, cfg.port))).map_err(|e| match e.kind() {
            std::io::ErrorKind::AddrInUse => format!("{}번 포트를 다른 프로그램이 쓰고 있습니다. 다른 포트로 열어 보세요.", cfg.port),
            _ => format!("서버를 열 수 없습니다: {e}"),
        })?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        let room = Room::open(&cfg)?;
        let mut key = [0u8; 32];
        rand::rngs::OsRng.fill_bytes(&mut key);
        let gm_key = blake3::Hash::from(key).to_hex().to_string();

        let (tx, rx) = mpsc::channel(1024);
        let gate = Gate { tx: tx.clone(), secrets: Arc::new((cfg.password, gm_key.clone())), pending: Arc::new(Semaphore::new(32)) };
        rt.spawn(room.run(rx));
        rt.spawn(accept_tcp(listener, gate.clone()));
        let invite = Arc::new(Mutex::new(Invite::Off));
        if cfg.invite && !cfg.local_only {
            *invite.lock().unwrap() = Invite::Opening;
            rt.spawn(accept_invited(gate, invite.clone()));
        }
        Ok(Host { port, gm_key, invite, events: tx, rt: Some(rt) })
    }

    pub fn invite(&self) -> Invite { self.invite.lock().unwrap().clone() }
}

impl Drop for Host {
    fn drop(&mut self) {
        let (tx, rx) = std::sync::mpsc::channel();
        if self.events.try_send(Event::Close(tx)).is_ok() {
            // 마지막 저장이 끝날 때까지 기다린다.
            let _ = rx.recv_timeout(Duration::from_secs(15));
        }
        if let Some(rt) = self.rt.take() { rt.shutdown_background(); }
    }
}

/// 같은 공유기 안의 플레이어에게 알려 줄 주소. 실제로 패킷을 보내지는 않는다.
pub fn lan_ip() -> Option<IpAddr> {
    let s = UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect(SocketAddr::from(([192, 0, 2, 1], 9))).ok()?;
    Some(s.local_addr().ok()?.ip()).filter(|ip| !ip.is_loopback() && !ip.is_unspecified())
}

struct Peer { player: Player, msgs: mpsc::Sender<ServerMsg>, blobs: mpsc::UnboundedSender<Blob> }

enum Event {
    Join { name: String, gm: bool, msgs: mpsc::Sender<ServerMsg>, blobs: mpsc::UnboundedSender<Blob>, reply: tokio::sync::oneshot::Sender<Option<PlayerId>> },
    Leave(PlayerId),
    Msg(PlayerId, ClientMsg),
    Asset(AssetHash, Vec<u8>),
    Close(std::sync::mpsc::Sender<()>),
}

/// 새 연결이 거쳐 가는 문.
#[derive(Clone)]
struct Gate {
    tx: mpsc::Sender<Event>,
    /// (비밀번호, GM 열쇠)
    secrets: Arc<(String, String)>,
    /// 인증 전 연결 수를 묶어 연결만 잔뜩 여는 상대를 막는다.
    pending: Arc<Semaphore>,
}

async fn accept_tcp(listener: TcpListener, gate: Gate) {
    loop {
        match listener.accept().await {
            Ok((s, _)) => {
                let Ok(permit) = gate.pending.clone().try_acquire_owned() else { continue };
                let _ = s.set_nodelay(true);
                let (r, w) = s.into_split();
                tokio::spawn(connection(r, w, gate.clone(), permit));
            }
            Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
        }
    }
}

async fn accept_invited(gate: Gate, state: Arc<Mutex<Invite>>) {
    let set = |v| *state.lock().unwrap() = v;
    let ep = match iroh::Endpoint::builder(iroh::endpoint::presets::N0).alpns(vec![ALPN.to_vec()]).bind().await {
        Ok(ep) => ep,
        Err(e) => return set(Invite::Failed(format!("초대 코드를 만들 수 없습니다: {e}"))),
    };
    if timeout(Duration::from_secs(20), ep.online()).await.is_err() {
        return set(Invite::Failed("릴레이 서버에 닿지 않아 초대 코드를 쓸 수 없습니다. 주소로 접속해 주세요.".into()));
    }
    set(Invite::Ready(ep.id().to_string()));
    while let Some(inc) = ep.accept().await {
        let Ok(permit) = gate.pending.clone().try_acquire_owned() else { continue };
        let gate = gate.clone();
        tokio::spawn(async move {
            let Ok(Ok(conn)) = timeout(HELLO_WAIT, inc).await else { return };
            // 호스트가 먼저 말을 거는 규약이므로 스트림도 호스트가 연다.
            let Ok((w, r)) = conn.open_bi().await else { return };
            connection(r, w, gate, permit).await;
            // 거절 사유 같은 마지막 메시지가 도착할 시간을 준다.
            let _ = timeout(Duration::from_secs(5), conn.closed()).await;
        });
    }
}

async fn connection(mut r: impl AsyncRead + Unpin + Send + 'static, mut w: impl AsyncWrite + Unpin + Send + 'static, gate: Gate, permit: tokio::sync::OwnedSemaphorePermit) {
    let mut nonce = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut nonce);
    if wire::write(&mut w, &Frame::Msg(ServerMsg::Challenge { version: VERSION, nonce })).await.is_err() {
        return;
    }
    let hello = timeout(HELLO_WAIT, wire::read::<ClientMsg>(&mut r, wire::MAX_HELLO)).await;
    let Ok(Ok(Frame::Msg(ClientMsg::Hello { version, name, password, gm }))) = hello else { return };
    // blake3::Hash 비교는 걸리는 시간이 일정하다.
    let matches = |secret: &str, got: [u8; 32]| blake3::Hash::from(proof(secret, &nonce)) == blake3::Hash::from(got);
    let gm = gm.is_some_and(|k| matches(&gate.secrets.1, k));
    let refusal = if version != VERSION {
        Some("프로그램 버전이 호스트와 다릅니다. 같은 버전으로 맞춰 주세요.".to_string())
    } else if !gm && !matches(&gate.secrets.0, password) {
        tokio::time::sleep(Duration::from_millis(500)).await;
        Some("비밀번호가 맞지 않습니다.".to_string())
    } else {
        clean_name(&name).err()
    };
    if let Some(why) = refusal {
        let _ = wire::write(&mut w, &Frame::Msg(ServerMsg::Reject(why))).await;
        let _ = tokio::io::AsyncWriteExt::shutdown(&mut w).await;
        return;
    }

    let (msgs, msgs_rx) = mpsc::channel(QUEUE);
    let (blobs, blobs_rx) = mpsc::unbounded_channel();
    let mut writer = tokio::spawn(wire::pump(w, msgs_rx, blobs_rx));
    let (reply, id) = tokio::sync::oneshot::channel();
    let name = clean_name(&name).unwrap_or_default();
    if gate.tx.send(Event::Join { name, gm, msgs, blobs, reply }).await.is_err() { return }
    let Ok(Some(id)) = id.await else {
        // 거절 사유를 다 보낼 때까지 기다린다.
        let _ = timeout(HELLO_WAIT, writer).await;
        return;
    };
    drop(permit);

    let mut assembler = Assembler::default();
    loop {
        let frame = tokio::select! {
            _ = &mut writer => break,
            f = timeout(IDLE_WAIT, wire::read::<ClientMsg>(&mut r, wire::MAX_FRAME)) => f,
        };
        let ev = match frame {
            Ok(Ok(Frame::Msg(m))) => Event::Msg(id, m),
            Ok(Ok(Frame::Chunk { hash, total, data })) if gm || total as usize <= MAX_PLAYER_ASSET => match assembler.push(hash, total, &data) {
                Ok(Progress::Done(bytes)) => Event::Asset(hash, bytes),
                Ok(Progress::Partial(_)) => continue,
                Err(_) => break,
            },
            _ => break,
        };
        if gate.tx.send(ev).await.is_err() { break }
    }
    let _ = gate.tx.send(Event::Leave(id)).await;
    writer.abort();
}

/// 음악 재생 상태. 위치는 시계로 계산한다.
struct Music { asset: AssetHash, secs: f32, since: Instant, base: f32, paused: bool, repeat_one: bool }

impl Music {
    fn at(&self) -> f32 { if self.paused { self.base } else { self.base + self.since.elapsed().as_secs_f32() } }
    fn info(&self) -> Playing { Playing { asset: self.asset, at: self.at(), paused: self.paused, repeat_one: self.repeat_one } }
}

struct Room {
    max_players: usize,
    peers: BTreeMap<PlayerId, Peer>,
    c: Campaign,
    log: VecDeque<ChatEntry>,
    store: Option<Store>,
    assets: HashMap<AssetHash, Arc<Vec<u8>>>,
    /// 아직 올라오지 않은 에셋을 기다리는 사람들.
    waiting: HashMap<AssetHash, Vec<PlayerId>>,
    music: Option<Music>,
    next_player: PlayerId,
    dirty: bool,
    changed_since_snapshot: bool,
    save_failed: bool,
}

fn limit(n: usize, max: usize, what: &str) -> Result<(), String> {
    if n >= max { Err(format!("{what} {max}개까지 만들 수 있습니다")) } else { Ok(()) }
}

fn text_ok(s: &str, max: usize) -> Result<(), String> {
    if s.chars().count() > max { Err(format!("글이 너무 깁니다 ({max}자까지)")) } else { Ok(()) }
}

impl Room {
    fn open(cfg: &HostConfig) -> Result<Room, String> {
        let mut room = Room {
            max_players: cfg.max_players, peers: Default::default(), c: Campaign { name: cfg.room.clone(), ..Default::default() }, log: Default::default(), store: None,
            assets: Default::default(), waiting: Default::default(), music: None, next_player: 1, dirty: false, changed_since_snapshot: false, save_failed: false,
        };
        if let Some(f) = &cfg.file {
            let (store, saved) = Store::open(f)?;
            room.store = Some(store);
            match saved {
                Some((c, log)) => (room.c, room.log) = (c, log.into()),
                None => { room.dirty = true; room.save()?; }
            }
        }
        Ok(room)
    }

    async fn run(mut self, mut rx: mpsc::Receiver<Event>) {
        let mut tick = tokio::time::interval(Duration::from_millis(250));
        let (mut saved, mut snapped) = (Instant::now(), Instant::now());
        loop {
            let ev = tokio::select! {
                e = rx.recv() => match e { Some(e) => e, None => return },
                _ = tick.tick() => {
                    self.advance_music();
                    if self.dirty && saved.elapsed() > SAVE_EVERY { saved = Instant::now(); self.save_or_warn(); }
                    if self.changed_since_snapshot && snapped.elapsed() > SNAPSHOT_EVERY {
                        snapped = Instant::now();
                        self.changed_since_snapshot = false;
                        if let Some(Ok(())) = self.store.as_ref().map(|s| s.snapshot(&self.c, AUTO_LABEL, true)) { self.send_gm(); }
                    }
                    continue;
                }
            };
            match ev {
                Event::Join { name, gm, msgs, blobs, reply } => {
                    let id = self.join(name, gm, msgs, blobs);
                    let _ = reply.send(id);
                }
                Event::Leave(id) => self.leave(id),
                Event::Msg(id, m) => {
                    let Some(p) = self.peers.get(&id).map(|p| p.player.clone()) else { continue };
                    if !matches!(m, ClientMsg::Heartbeat(_) | ClientMsg::WantAsset(_) | ClientMsg::MapPing(_)) {
                        self.dirty = true;
                        self.changed_since_snapshot = true;
                    }
                    if let Err(why) = self.handle(&p, m) { self.send(id, ServerMsg::Notice(why)); }
                }
                Event::Asset(hash, bytes) => {
                    if let Some(Err(e)) = self.store.as_ref().map(|s| s.put_asset(&hash, &bytes)) { self.warn_gm(e); }
                    let bytes = Arc::new(bytes);
                    self.assets.insert(hash, bytes.clone());
                    for id in self.waiting.remove(&hash).unwrap_or_default() {
                        if let Some(p) = self.peers.get(&id) { let _ = p.blobs.send((hash, bytes.clone())); }
                    }
                }
                Event::Close(done) => {
                    self.dirty = true;
                    let _ = self.save();
                    let _ = done.send(());
                    return;
                }
            }
        }
    }

    fn save(&mut self) -> Result<(), String> {
        if let (Some(s), true) = (&mut self.store, self.dirty) { s.save(&self.c, self.log.make_contiguous())?; }
        self.dirty = false;
        Ok(())
    }

    fn save_or_warn(&mut self) {
        match self.save() {
            Ok(()) => self.save_failed = false,
            // 저장이 계속 실패해도 같은 경고로 채우지 않는다.
            Err(e) if !self.save_failed => { self.save_failed = true; self.warn_gm(format!("자동 저장에 실패했습니다. {e}")); }
            Err(_) => {}
        }
    }

    fn join(&mut self, name: String, gm: bool, msgs: mpsc::Sender<ServerMsg>, blobs: mpsc::UnboundedSender<Blob>) -> Option<PlayerId> {
        let players = self.peers.values().filter(|p| !p.player.gm).count();
        let why = if !gm && players >= self.max_players {
            Some("방이 가득 찼습니다.")
        } else if self.peers.values().any(|p| p.player.name == name) {
            Some("같은 이름의 참가자가 있습니다. 다른 이름을 써 주세요.")
        } else {
            None
        };
        if let Some(why) = why {
            let _ = msgs.try_send(ServerMsg::Reject(why.into()));
            return None;
        }
        let id = self.next_player;
        self.next_player += 1;
        let player = Player { id, name: name.clone(), gm };
        let new = !gm && self.c.roster.insert(name.clone());
        self.dirty |= new;
        self.peers.insert(id, Peer { player: player.clone(), msgs, blobs });
        self.send(id, ServerMsg::Welcome { you: id, room: self.c.name.clone(), players: self.players(), view: Box::new(self.view(&player)) });
        self.send(id, ServerMsg::Preload(self.effects()));
        self.broadcast(ServerMsg::Players(self.players()));
        if new { self.send_gm(); }
        self.system(format!("{name} 님이 들어왔습니다"));
        Some(id)
    }

    fn leave(&mut self, id: PlayerId) {
        let Some(p) = self.peers.remove(&id) else { return };
        self.waiting.retain(|_, w| {
            w.retain(|x| *x != id);
            !w.is_empty()
        });
        self.broadcast(ServerMsg::Players(self.players()));
        self.system(format!("{} 님이 나갔습니다", p.player.name));
    }

    fn players(&self) -> Vec<Player> { self.peers.values().map(|p| p.player.clone()).collect() }
    fn effects(&self) -> Vec<AssetHash> { self.c.tracks.iter().filter(|t| t.effect).map(|t| t.asset).collect() }

    fn view(&self, p: &Player) -> View {
        View {
            scene: self.c.scene().view_for(p),
            sheets: self.c.sheets.values().filter(|s| s.control.allows(p)).cloned().collect(),
            tracker: if p.gm { self.c.tracker.clone() } else { self.c.tracker.public() },
            handouts: self.c.handouts.values().filter_map(|h| h.view_for(p)).collect(),
            playing: self.music.as_ref().map(|m| m.info()),
            log: self.log.iter().filter(|e| visible(e, p)).cloned().collect(),
            gm: p.gm.then(|| self.gm_view()),
        }
    }

    fn gm_view(&self) -> GmView {
        GmView {
            scenes: self.c.scenes.iter().map(|(i, s)| (*i, s.name.clone())).collect(),
            active: self.c.active,
            tracks: self.c.tracks.clone(),
            scripts: self.c.scripts.clone(),
            roster: self.c.roster.iter().cloned().collect(),
            snapshots: self.store.as_ref().map(|s| s.snapshots()).unwrap_or_default(),
        }
    }

    fn send(&mut self, id: PlayerId, m: ServerMsg) {
        let Some(p) = self.peers.get(&id) else { return };
        // 채널이 닫히면 연결 태스크도 스스로 끝난다.
        if p.msgs.try_send(m).is_err() { self.leave(id); }
    }

    /// 받는 사람마다 볼 수 있는 내용을 정해서 보낸다. `None`이면 보내지 않는다.
    fn each(&mut self, f: impl Fn(&Player) -> Option<ServerMsg>) {
        for p in self.players() { if let Some(m) = f(&p) { self.send(p.id, m); } }
    }
    fn broadcast(&mut self, m: ServerMsg) { self.each(|_| Some(m.clone())) }
    fn warn_gm(&mut self, s: String) { self.each(|p| p.gm.then(|| ServerMsg::Notice(s.clone()))) }
    fn send_gm(&mut self) { let v = self.gm_view(); self.each(|p| p.gm.then(|| ServerMsg::Gm(v.clone()))) }
    fn send_scene(&mut self) { let s = self.c.scene().clone(); self.each(|p| Some(ServerMsg::Scene(Box::new(s.view_for(p))))) }
    fn send_sheet(&mut self, s: Sheet) {
        // 권한을 잃은 사람의 화면에서는 사라져야 한다.
        self.each(|p| Some(if s.control.allows(p) { ServerMsg::Sheet(s.clone()) } else { ServerMsg::SheetRemoved(s.id) }));
    }

    fn chat(&mut self, e: ChatEntry) {
        self.log.push_back(e.clone());
        if self.log.len() > LOG_KEEP { self.log.pop_front(); }
        self.each(|p| visible(&e, p).then(|| ServerMsg::Chat(e.clone())));
    }

    fn system(&mut self, text: String) {
        self.chat(ChatEntry { from: String::new(), speaker: String::new(), gm: false, body: ChatBody::System(text) });
    }

    fn play(&mut self, t: Option<Track>) {
        let repeat_one = self.music.as_ref().is_some_and(|m| m.repeat_one);
        self.music = t.map(|t| Music { asset: t.asset, secs: t.secs, since: Instant::now(), base: 0.0, paused: false, repeat_one });
        self.send_music();
    }
    fn send_music(&mut self) { self.broadcast(ServerMsg::Music(self.music.as_ref().map(|m| m.info()))) }

    fn advance_music(&mut self) {
        let Some(m) = &self.music else { return };
        if m.paused || m.secs <= 0.0 || m.at() < m.secs { return; }
        let next = if m.repeat_one { self.c.tracks.iter().find(|t| t.asset == m.asset).cloned() } else { self.next_track() };
        self.play(next);
    }

    fn next_track(&self) -> Option<Track> {
        let list: Vec<_> = self.c.tracks.iter().filter(|t| !t.effect).collect();
        let now = self.music.as_ref()?.asset;
        let i = list.iter().position(|t| t.asset == now).map_or(0, |i| i + 1);
        list.get(i % list.len().max(1)).map(|t| (*t).clone())
    }

    fn handle(&mut self, p: &Player, m: ClientMsg) -> Result<(), String> {
        let say = |body| ChatEntry { from: p.name.clone(), speaker: String::new(), gm: p.gm, body };
        let say_as = |speaker: String, body| ChatEntry { speaker, ..say(body) };
        match m {
            ClientMsg::Hello { .. } => {}
            ClientMsg::Heartbeat(t) => self.send(p.id, ServerMsg::Heartbeat(t)),
            ClientMsg::Say(text) => {
                let text = clean_text(&text)?;
                self.chat(say(ChatBody::Say(text)));
            }
            ClientMsg::SayAs(sheet, text) => {
                let who = self.own_sheet(p, sheet)?.name.clone();
                self.chat(say_as(who, ChatBody::Say(clean_text(&text)?)));
            }
            ClientMsg::RollAs { sheet, label, expr, secret } => {
                let who = self.own_sheet(p, sheet)?.name.clone();
                text_ok(&label, 40)?;
                let mut rng = rand::rngs::OsRng;
                let roll = dice::roll(&expr, &mut rng)?;
                self.chat(say_as(who, ChatBody::Roll { label, roll, secret, seed: rng.gen() }));
            }
            ClientMsg::Sanity { sheet, bonus, pass, fail, secret } => {
                let s = self.own_sheet(p, sheet)?;
                let who = s.name.clone();
                let Some(Value::Pool(now, max)) = s.field("이성").map(|f| f.value.clone()) else { return Err("이 시트에는 '이성' 칸이 없습니다".into()) };
                let mut rng = rand::rngs::OsRng;
                // 잃는 양이 잘못 적혔으면 판정을 굴리기 전에 알린다.
                let most = dice::highest(&fail)?;
                dice::highest(&pass)?;
                let check = dice::roll(&if bonus == 0 { format!("cc<={now}") } else { format!("cc({bonus})<={now}") }, &mut rng)?;
                let dice::Outcome::Level(g) = check.outcome else { return Ok(()) };
                // 대실패하면 잃을 수 있는 가장 많은 양을 잃는다.
                let loss = if g == dice::Grade::Fumble { dice::roll(&most.to_string(), &mut rng)? } else { dice::roll(if g.success() { &pass } else { &fail }, &mut rng)? };
                let lost = loss.total.clamp(0, now.max(0));
                self.chat(say_as(who.clone(), ChatBody::Roll { label: "이성 판정".into(), roll: check, secret, seed: rng.gen() }));
                self.chat(say_as(who, ChatBody::Roll { label: format!("이성 상실 {now} → {}", now - lost), roll: loss, secret, seed: rng.gen() }));
                if lost > 0 { self.set_field(sheet, "이성", Value::Pool(now - lost, max)); }
                if lost >= 5 { self.send(p.id, ServerMsg::Notice("한 번에 이성을 5 이상 잃었습니다. 지능 판정에 성공하면 일시적 광기에 빠집니다.".into())); }
            }
            ClientMsg::Grow(sheet) => {
                let mut s = self.own_sheet(p, sheet)?.clone();
                let mut rng = rand::rngs::OsRng;
                let mut lines = vec![];
                for f in s.sections.iter_mut().flat_map(|x| &mut x.fields).filter(|f| f.mark) {
                    f.mark = false;
                    let Value::Number(n) = &mut f.value else { continue };
                    if !coc::can_grow(&f.label) { continue; }
                    let r = rng.gen_range(1..=100);
                    if r > *n || r > 95 {
                        let up = rng.gen_range(1..=10);
                        lines.push(format!("{}: {r} 성공, {n} → {} (+{up})", f.label, *n + up));
                        *n += up;
                    } else { lines.push(format!("{}: {r} 실패, {n} 그대로", f.label)); }
                }
                if lines.is_empty() { return Err("성장 판정할 기능에 먼저 표시해 주세요".into()); }
                self.c.sheets.insert(sheet, s.clone());
                self.send_sheet(s.clone());
                self.chat(say_as(s.name, ChatBody::Say(format!("성장 판정\n{}", lines.join("\n")))));
            }
            ClientMsg::PutToken(t) if !p.gm => {
                let old = self.c.scene().tokens.get(&t.id).filter(|o| o.movable_by(p)).ok_or("토큰 레이어에 있는 토큰만 고칠 수 있습니다")?;
                // 층과 시야의 주인을 바꾸면 숨겨진 것이 드러날 수 있어 GM에게만 맡긴다.
                let t = Token { layer: old.layer, control: old.control.clone(), ..t };
                return self.gm(ClientMsg::PutToken(t));
            }
            ClientMsg::Whisper { to, text } => {
                let text = clean_text(&text)?;
                if to == p.name { return Err("자신에게는 귓속말을 보낼 수 없습니다".into()); }
                if !self.peers.values().any(|q| q.player.name == to) {
                    return Err(format!("'{to}' 님은 지금 방에 없습니다"));
                }
                self.chat(say(ChatBody::Whisper { to, text }));
            }
            ClientMsg::Roll { label, expr, secret } => {
                text_ok(&label, 40)?;
                let mut rng = rand::rngs::OsRng;
                let roll = dice::roll(&expr, &mut rng)?;
                self.chat(say(ChatBody::Roll { label, roll, secret, seed: rng.gen() }));
            }
            ClientMsg::Command { name, args } => {
                text_ok(&args, 500)?;
                let sheets = self.c.sheets.values().cloned().collect();
                let r = script::run(&self.c.scripts, sheets, p, &name, args.trim());
                let effects = r.ok_or_else(|| format!("/{name} 명령은 없습니다. /r, /gr, /w 를 쓸 수 있습니다."))??;
                for e in effects {
                    match e {
                        Effect::Say(t) => self.chat(say(ChatBody::Say(t))),
                        Effect::Roll(label, roll) => self.chat(say(ChatBody::Roll { label, roll, secret: false, seed: rand::random() })),
                        Effect::Set { sheet, field, value } => {
                            self.set_field(sheet, &field, value);
                        }
                    }
                }
            }
            ClientMsg::MoveToken { id, pos, done } => return self.move_token(p, id, pos, done),
            ClientMsg::WantAsset(h) => {
                if !self.assets.contains_key(&h) {
                    if let Some(b) = self.store.as_ref().and_then(|s| s.asset(&h)) { self.assets.insert(h, Arc::new(b)); }
                }
                match (self.assets.get(&h), self.peers.get(&p.id)) {
                    (Some(b), Some(peer)) => { let _ = peer.blobs.send((h, b.clone())); }
                    // 맵 지정이나 업로드보다 요청이 먼저 올 수 있으므로 기억해 둔다.
                    _ if self.waiting.contains_key(&h) || self.waiting.len() <= 5000 => {
                        let w = self.waiting.entry(h).or_default();
                        if !w.contains(&p.id) { w.push(p.id); }
                    }
                    _ => {}
                }
            }
            ClientMsg::MapPing(pos) if valid_pos(pos) => self.broadcast(ServerMsg::MapPing { by: p.name.clone(), pos }),
            ClientMsg::MapPing(_) => {}
            ClientMsg::Draw { color, shape } => {
                if !shape.valid() { return Err("그릴 수 없는 모양입니다".into()); }
                limit(self.c.scene().drawings.len(), 500, "그림은")?;
                let id = self.c.new_id();
                let d = Drawing { owner: p.name.clone(), color, shape };
                self.c.scene_mut().drawings.insert(id, d.clone());
                self.broadcast(ServerMsg::Drawing(id, Some(d)));
            }
            ClientMsg::Erase(Some(id)) => {
                let Some(d) = self.c.scene().drawings.get(&id) else { return Ok(()) };
                if !p.gm && d.owner != p.name { return Err("다른 사람의 그림은 지울 수 없습니다".into()); }
                self.c.scene_mut().drawings.remove(&id);
                self.broadcast(ServerMsg::Drawing(id, None));
            }
            ClientMsg::EditField { sheet, section, field, value } => {
                let s = self.c.sheets.get_mut(&sheet).filter(|s| s.control.allows(p)).ok_or("이 시트를 고칠 권한이 없습니다")?;
                let f = s.sections.get_mut(section as usize).and_then(|x| x.fields.get_mut(field as usize)).filter(|f| f.value.same_kind(&value) && value.ok()).ok_or("시트 값이 올바르지 않습니다")?;
                f.value = value;
                let s = s.clone();
                self.send_sheet(s);
            }
            ClientMsg::PutSheet(mut s) => {
                s.check()?;
                if s.id == 0 {
                    limit(self.c.sheets.len(), 300, "시트는")?;
                    s.id = self.c.new_id();
                    // 플레이어가 만든 시트는 자기 것이 된다.
                    if !p.gm { s.control = Control::Player(p.name.clone()); }
                } else {
                    let old = self.c.sheets.get(&s.id).filter(|o| o.control.allows(p)).ok_or("이 시트를 고칠 권한이 없습니다")?;
                    if !p.gm { s.control = old.control.clone(); }
                }
                self.c.sheets.insert(s.id, s.clone());
                self.send_sheet(s);
            }
            ClientMsg::Note { handout, text } => {
                text_ok(&text, 4000)?;
                let h = self.c.handouts.get_mut(&handout).filter(|h| p.gm || h.known_to(&p.name)).ok_or("이 핸드아웃을 볼 수 없습니다")?;
                h.notes.insert(p.name.clone(), text);
                let h = h.clone();
                // 쓴 사람은 이미 알고 있다. 되돌려 보내면 입력 중인 글이 튄다.
                self.each(|q| (q.gm && q.id != p.id).then(|| ServerMsg::Handout { handout: h.clone(), popup: false }));
            }
            _ if !p.gm => return Err("GM만 할 수 있습니다".into()),
            m => return self.gm(m),
        }
        Ok(())
    }

    fn own_sheet(&self, p: &Player, id: ItemId) -> Result<&Sheet, String> {
        self.c.sheets.get(&id).filter(|s| s.control.allows(p)).ok_or("이 캐릭터를 쓸 권한이 없습니다".into())
    }

    fn set_field(&mut self, sheet: ItemId, field: &str, v: Value) {
        let Some(s) = self.c.sheets.get_mut(&sheet) else { return };
        if let Some(f) = s.field_mut(field) { f.value = v; }
        let s = s.clone();
        self.send_sheet(s);
    }

    fn move_token(&mut self, p: &Player, id: TokenId, pos: Pt, done: bool) -> Result<(), String> {
        let s = self.c.scene_mut();
        let Some(t) = s.tokens.get(&id).filter(|t| t.visible_to(p)) else { return Ok(()) };
        let from = t.pos;
        let refuse = if !valid_pos(pos) || !t.movable_by(p) { Some("맵 레이어의 토큰은 GM만 움직일 수 있습니다") }
            else if !p.gm && s.move_blocked(from, pos) { Some("벽에 막혀 지나갈 수 없습니다") }
            else { None };
        if let Some(why) = refuse {
            // 화면에서 먼저 움직인 토큰을 원래 자리로 되돌린다.
            self.send(p.id, ServerMsg::TokenMoved { id, pos: from });
            return Err(why.into());
        }
        let mut to = pos;
        if done && s.grid.snap {
            let snapped = s.grid.snap(pos, t.cells);
            // 칸에 맞추다가 벽 너머로 넘어가면 맞추지 않는다.
            if p.gm || !s.move_blocked(pos, snapped) { to = snapped; }
        }
        let t = s.tokens.get_mut(&id).unwrap();
        t.pos = to;
        let t = t.clone();
        self.each(|q| ((done || q.id != p.id) && t.visible_to(q)).then_some(ServerMsg::TokenMoved { id, pos: to }));
        Ok(())
    }

    /// 권한을 확인한 뒤에 처리하는 메시지.
    fn gm(&mut self, m: ClientMsg) -> Result<(), String> {
        match m {
            ClientMsg::PutToken(mut t) => {
                clean_name(&t.name)?;
                if !t.valid() { return Err("토큰 값이 올바르지 않습니다".into()); }
                if t.id == 0 {
                    limit(self.c.scene().tokens.len(), 2000, "토큰은")?;
                    t.id = self.c.new_id();
                    let g = &self.c.scene().grid;
                    if g.snap { t.pos = g.snap(t.pos, t.cells); }
                } else {
                    // 편집 중에 다른 사람이 옮긴 위치를 덮어쓰지 않는다.
                    let Some(old) = self.c.scene().tokens.get(&t.id) else { return Ok(()) };
                    t.pos = old.pos;
                }
                self.c.scene_mut().tokens.insert(t.id, t.clone());
                // GM 층으로 옮긴 토큰은 플레이어 화면에서 지운다.
                self.each(|p| Some(if t.visible_to(p) { ServerMsg::TokenSet(t.clone()) } else { ServerMsg::TokenRemoved(t.id) }));
            }
            ClientMsg::RemoveToken(id) => if self.c.scene_mut().tokens.remove(&id).is_some() { self.broadcast(ServerMsg::TokenRemoved(id)) },
            ClientMsg::SetMap(m) => {
                if m.as_ref().is_some_and(|m| m.size.iter().any(|s| !(1..=MAX_IMAGE_SIDE).contains(s))) {
                    return Err("맵 크기가 올바르지 않습니다".into());
                }
                self.c.scene_mut().map = m.clone();
                self.broadcast(ServerMsg::Map(m));
                self.forget_unused();
            }
            ClientMsg::SetGrid(g) => {
                if !g.valid() { return Err("그리드 값이 올바르지 않습니다".into()); }
                self.c.scene_mut().grid = g.clone();
                self.broadcast(ServerMsg::Grid(g));
            }
            ClientMsg::SetEnv(e) => { e.apply(self.c.scene_mut()); self.broadcast(ServerMsg::Env(e)); }
            ClientMsg::PutWall(mut id, w) => {
                if !valid_pos(w.a) || !valid_pos(w.b) { return Err("벽 위치가 올바르지 않습니다".into()); }
                if id == 0 { limit(self.c.scene().walls.len(), 20_000, "벽은")?; id = self.c.new_id(); }
                else if !self.c.scene().walls.contains_key(&id) { return Ok(()); }
                self.c.scene_mut().walls.insert(id, w);
                self.broadcast(ServerMsg::Wall(id, Some(w)));
            }
            ClientMsg::RemoveWall(id) => { self.c.scene_mut().walls.remove(&id); self.broadcast(ServerMsg::Wall(id, None)); }
            ClientMsg::PutLight(mut id, l) => {
                if !valid_pos(l.pos) || !(0.5..=200.0).contains(&l.radius) { return Err("조명 값이 올바르지 않습니다".into()); }
                if id == 0 { limit(self.c.scene().lights.len(), 500, "조명은")?; id = self.c.new_id(); }
                else if !self.c.scene().lights.contains_key(&id) { return Ok(()); }
                self.c.scene_mut().lights.insert(id, l);
                self.broadcast(ServerMsg::Light(id, Some(l)));
            }
            ClientMsg::RemoveLight(id) => { self.c.scene_mut().lights.remove(&id); self.broadcast(ServerMsg::Light(id, None)); }
            ClientMsg::Erase(_) => { self.c.scene_mut().drawings.clear(); self.broadcast(ServerMsg::DrawingsCleared); }

            ClientMsg::AddScene(mut s) => {
                limit(self.c.scenes.len(), 200, "장면은")?;
                text_ok(&s.name, 40)?;
                if s.walls.len() > 20_000 || s.lights.len() > 500 || !s.grid.valid() { return Err("장면이 너무 크거나 값이 올바르지 않습니다".into()); }
                // 가져온 장면의 번호를 이 캠페인의 번호로 다시 매긴다.
                s.walls = std::mem::take(&mut s.walls).into_values().map(|w| (self.c.new_id(), w)).collect();
                s.lights = std::mem::take(&mut s.lights).into_values().map(|l| (self.c.new_id(), l)).collect();
                s.tokens.clear();
                s.drawings.clear();
                let id = self.c.new_id();
                self.c.scenes.insert(id, *s);
                self.show_scene(id);
            }
            ClientMsg::ShowScene(id) => { if self.c.scenes.contains_key(&id) { self.show_scene(id); } }
            ClientMsg::RenameScene(id, n) => { text_ok(&n, 40)?; if let Some(s) = self.c.scenes.get_mut(&id) { s.name = n; } self.send_gm(); }
            ClientMsg::RemoveScene(id) => {
                if self.c.scenes.len() == 1 { return Err("마지막 장면은 지울 수 없습니다".into()); }
                self.c.scenes.remove(&id);
                if self.c.active == id { let next = *self.c.scenes.keys().next().unwrap(); self.show_scene(next); } else { self.send_gm(); }
            }

            ClientMsg::RemoveSheet(id) => { self.c.sheets.remove(&id); self.broadcast(ServerMsg::SheetRemoved(id)); }
            ClientMsg::SetTracker(t) => {
                if !t.valid() { return Err("전투 순서가 올바르지 않습니다".into()); }
                self.c.tracker = t.clone();
                self.each(|p| (!p.gm).then(|| ServerMsg::Tracker(t.public())));
            }

            ClientMsg::PutHandout(mut h) => {
                text_ok(&h.title, 60)?;
                text_ok(&h.text, 20_000)?;
                if h.id == 0 { limit(self.c.handouts.len(), 500, "핸드아웃은")?; h.id = self.c.new_id(); }
                if h.title.trim().is_empty() { return Err("핸드아웃 이름을 적어 주세요".into()); }
                if h.to.len() > 200 || h.to.iter().any(|n| clean_name(n).is_err()) { return Err("공개할 사람이 올바르지 않습니다".into()); }
                let old = self.c.handouts.get(&h.id).cloned();
                // 메모는 플레이어가 쓰는 동안에도 바뀌므로 호스트의 것을 지킨다.
                if let Some(o) = &old { h.notes = o.notes.clone(); }
                self.c.handouts.insert(h.id, h.clone());
                self.each(|p| Some(match h.view_for(p) {
                    Some(v) => ServerMsg::Handout { handout: v, popup: !p.gm && !old.as_ref().is_some_and(|o| o.known_to(&p.name)) },
                    None => ServerMsg::HandoutRemoved(h.id),
                }));
            }
            ClientMsg::RemoveHandout(id) => { self.c.handouts.remove(&id); self.broadcast(ServerMsg::HandoutRemoved(id)); }

            ClientMsg::AddTrack(t) => {
                text_ok(&t.name, 80)?;
                limit(self.c.tracks.len(), 500, "음원은")?;
                if !t.secs.is_finite() || self.c.tracks.iter().any(|x| x.asset == t.asset) { return Err("이미 있는 음원입니다".into()); }
                self.c.tracks.push(t);
                self.broadcast(ServerMsg::Preload(self.effects()));
                self.send_gm();
            }
            ClientMsg::RemoveTrack(h) => {
                self.c.tracks.retain(|t| t.asset != h);
                if self.music.as_ref().is_some_and(|m| m.asset == h) { self.play(None); }
                self.send_gm();
            }
            ClientMsg::Music(cmd) => match cmd {
                MusicCmd::Play(h) => { let t = self.c.tracks.iter().find(|t| t.asset == h).cloned(); self.play(t); }
                MusicCmd::Stop => self.play(None),
                MusicCmd::Next => { let t = self.next_track(); self.play(t); }
                other => {
                    if let Some(m) = &mut self.music {
                        match other {
                            MusicCmd::Pause => { m.base = m.at(); m.paused = true; }
                            MusicCmd::Resume if m.paused => { m.since = Instant::now(); m.paused = false; }
                            MusicCmd::RepeatOne(b) => m.repeat_one = b,
                            _ => {}
                        }
                    }
                    self.send_music();
                }
            },
            ClientMsg::PlayEffect(h) => if self.c.tracks.iter().any(|t| t.asset == h) { self.broadcast(ServerMsg::Effect(h)) },

            ClientMsg::PutScript(s) => {
                text_ok(&s.name, 40)?;
                text_ok(&s.source, 100_000)?;
                if s.enabled { script::check(&s)?; }
                match self.c.scripts.iter_mut().find(|x| x.name == s.name) {
                    Some(x) => *x = s,
                    None => { limit(self.c.scripts.len(), 50, "스크립트는")?; self.c.scripts.push(s); }
                }
                self.send_gm();
            }
            ClientMsg::RemoveScript(n) => { self.c.scripts.retain(|s| s.name != n); self.send_gm(); }

            ClientMsg::Snapshot(label) => {
                text_ok(&label, 40)?;
                let s = self.store.as_ref().ok_or("저장 파일이 없는 방입니다")?;
                s.snapshot(&self.c, if label.trim().is_empty() { "직접 저장" } else { label.trim() }, false)?;
                self.save()?;
                self.send_gm();
            }
            ClientMsg::Restore(id) => {
                let s = self.store.as_ref().ok_or("저장 파일이 없는 방입니다")?;
                let old = s.load_snapshot(id)?;
                // 되돌린 것을 다시 되돌릴 수 있게 지금 상태를 남긴다.
                s.snapshot(&self.c, "되돌리기 직전", false)?;
                self.c = old;
                self.music = None;
                self.system("GM이 이전 시점으로 되돌렸습니다".into());
                for p in self.players() { let v = self.view(&p); self.send(p.id, ServerMsg::View(Box::new(v))); }
            }
            _ => {}
        }
        Ok(())
    }

    fn show_scene(&mut self, id: ItemId) {
        self.c.active = id;
        self.send_scene();
        self.send_gm();
        self.forget_unused();
    }

    /// 지금 쓰지 않는 에셋을 메모리에서 내린다. 저장 파일이 있으면 다시 읽을 수 있다.
    fn forget_unused(&mut self) {
        let used = self.c.assets();
        let now: Vec<_> = self.c.scene().assets().collect();
        let on_disk = self.store.is_some();
        self.assets.retain(|h, _| if on_disk { now.contains(h) } else { used.contains(h) });
    }
}

fn visible(e: &ChatEntry, p: &Player) -> bool {
    match &e.body {
        ChatBody::Whisper { to, .. } => *to == p.name || e.from == p.name,
        ChatBody::Roll { secret: true, .. } => p.gm || e.from == p.name,
        _ => true,
    }
}

fn clean_text(s: &str) -> Result<String, String> {
    let s = s.trim();
    if s.is_empty() { return Err("보낼 내용이 없습니다".into()); }
    if s.chars().count() > MAX_CHAT { return Err(format!("한 번에 {MAX_CHAT}자까지 보낼 수 있습니다")); }
    Ok(s.to_string())
}
