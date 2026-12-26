//! GM의 PC에서 도는 호스트. 상태는 [`Room`] 태스크 하나만 고치므로 잠금이 없다.
use crate::{disk::{Disk, Files}, ext::{self, Act}, library::{self, Library}, proof, proto::*, script::{self, Effect}, store::{self, Store, AUTO_LABEL}, wire::{self, Assembler, Blob, Frame, Progress, Signals}};
use rand::{Rng, RngCore};
use rt_core::{campaign::*, coc, dice, draw::Drawing, prop::*, room::*, sheet::{Sheet, Value}, table::*, tracker::Condition};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque},
    net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::{io::{AsyncRead, AsyncWrite}, net::TcpListener, sync::{mpsc, Semaphore}, time::timeout};

/// 한 사람이 되돌릴 수 있는 횟수.
const UNDO: usize = 5;
/// 이 안에 같은 것을 또 바꾸면 한 번의 일로 친다.
const SAME_EDIT: Duration = Duration::from_millis(1500);
const LOG_KEEP: usize = 300;
/// 받는 쪽이 이만큼 밀리면 끊는다. 느린 한 명 때문에 호스트 메모리가 늘지 않게 한다.
const QUEUE: usize = 4096;
const HELLO_WAIT: Duration = Duration::from_secs(10);
const SAVE_EVERY: Duration = Duration::from_secs(20);
const SNAPSHOT_EVERY: Duration = Duration::from_secs(600);
pub(crate) const ALPN: &[u8] = b"rusttable/5";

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
    /// 모든 세션이 함께 쓰는 에셋 저장소. 없으면 이 방이 열려 있는 동안만 메모리에 둔다.
    pub library: Option<PathBuf>,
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
    library: Option<PathBuf>,
    rt: Option<tokio::runtime::Runtime>,
}

type Reply<T> = std::sync::mpsc::Sender<Result<T, String>>;
/// 파일에서 읽어 확인을 마친 세션.
struct Loaded { campaign: Campaign, log: Vec<ChatEntry>, blobs: Vec<(AssetHash, Vec<u8>)> }

impl Host {
    pub fn start(cfg: HostConfig) -> Result<Host, String> {
        let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(3).enable_all().build().map_err(|e| e.to_string())?;
        let ip = if cfg.local_only { Ipv4Addr::LOCALHOST } else { Ipv4Addr::UNSPECIFIED };
        // 쓰던 자리를 다른 프로그램이 차지했으면 빈 자리로 연다. 초대 코드에는 실제로 연 자리가 담긴다.
        let bind = |port| rt.block_on(TcpListener::bind((ip, port)));
        let listener = bind(cfg.port).or_else(|_| bind(0)).map_err(|e| format!("서버를 열 수 없습니다: {e}"))?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        let room = Room::open(&cfg)?;
        let mut key = [0u8; 32];
        rand::rngs::OsRng.fill_bytes(&mut key);
        let gm_key = blake3::Hash::from(key).to_hex().to_string();

        let (tx, rx) = mpsc::channel(1024);
        let secrets = Arc::new(Mutex::new((cfg.password, gm_key.clone())));
        let mut room = room;
        room.secrets = Some(secrets.clone());
        // 다른 세션 파일들의 에셋도 뒤에서 천천히 옮겨 담는다.
        if let (Some(l), Some(f)) = (cfg.library.clone(), cfg.file.clone()) { std::thread::spawn(move || library::import_folder(&l, &f)); }
        let gate = Gate { tx: tx.clone(), secrets, pending: Arc::new(Semaphore::new(32)) };
        // 방은 저장소를 다루느라 잠깐 멈출 수 있으므로 연결들과 다른 스레드에서 돌린다.
        let handle = rt.handle().clone();
        std::thread::spawn(move || handle.block_on(room.run(rx)));
        rt.spawn(accept_tcp(listener, gate.clone()));
        let invite = Arc::new(Mutex::new(Invite::Off));
        if cfg.invite && !cfg.local_only {
            *invite.lock().unwrap() = Invite::Opening;
            rt.spawn(accept_invited(gate, invite.clone()));
        }
        Ok(Host { port, gm_key, invite, events: tx, library: cfg.library, rt: Some(rt) })
    }

    pub fn invite(&self) -> Invite { self.invite.lock().unwrap().clone() }

    /// 지금 세션을 에셋까지 담아 파일 하나로 내보낸다. 찾지 못해 담지 못한 에셋 수가 온다.
    pub fn export(&self, path: PathBuf) -> std::sync::mpsc::Receiver<Result<usize, String>> {
        let (tx, rx) = std::sync::mpsc::channel();
        if self.events.try_send(Event::Export(path, tx.clone())).is_err() { let _ = tx.send(Err("방이 바빠서 저장하지 못했습니다. 다시 해 주세요.".into())); }
        rx
    }

    /// 파일을 검사한 뒤 지금 세션과 바꾼다. 잘못된 파일이면 지금 세션은 그대로다. 원본을 찾지 못한 에셋 수가 온다.
    pub fn load(&self, path: PathBuf) -> std::sync::mpsc::Receiver<Result<usize, String>> {
        let (tx, rx) = std::sync::mpsc::channel();
        let (events, library) = (self.events.clone(), self.library.clone());
        std::thread::spawn(move || {
            let read = || -> Result<Loaded, String> {
                let f = store::Reader::open(&path)?;
                let campaign = f.campaign()?;
                let mut blobs = vec![];
                match &library {
                    Some(l) => { Library::open(Some(l))?.import(&campaign, |h| f.asset(h))?; }
                    None => blobs = f.assets().into_iter().filter_map(|h| Some((h, f.asset(&h)?))).collect(),
                }
                Ok(Loaded { campaign, log: f.log(), blobs })
            };
            match read() {
                Ok(l) => { let _ = events.blocking_send(Event::Load(Box::new(l), tx)); }
                Err(e) => { let _ = tx.send(Err(e)); }
            }
        });
        rx
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        let (tx, rx) = std::sync::mpsc::channel();
        // 방이 바빠 대기열이 가득 찼어도 마지막 저장은 빠뜨리지 않는다.
        let end = Instant::now() + Duration::from_secs(15);
        let mut close = Event::Close(tx);
        loop {
            match self.events.try_send(close) {
                Ok(()) => { let _ = rx.recv_timeout(end.saturating_duration_since(Instant::now())); break }
                Err(mpsc::error::TrySendError::Full(e)) if Instant::now() < end => { close = e; std::thread::sleep(Duration::from_millis(10)); }
                Err(_) => break,
            }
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

struct Peer { player: Player, msgs: mpsc::Sender<ServerMsg>, blobs: mpsc::UnboundedSender<Blob>, /** 끊긴 사람이 같은 이름으로 돌아왔는지 가리는 표 */ ticket: Ticket }

enum Event {
    Join { name: String, gm: bool, ticket: Option<Ticket>, msgs: mpsc::Sender<ServerMsg>, blobs: mpsc::UnboundedSender<Blob>, reply: tokio::sync::oneshot::Sender<Option<PlayerId>> },
    Leave(PlayerId),
    Msg(PlayerId, ClientMsg),
    Asset(AssetHash, Vec<u8>),
    Export(PathBuf, Reply<usize>),
    Load(Box<Loaded>, Reply<usize>),
    Close(std::sync::mpsc::Sender<()>),
    // 저장 스레드가 끝낸 일
    /// 맡긴 저장의 결과와, 그때 저장소에 알린 쓰는 에셋.
    Saved(Result<(), String>, Option<BTreeSet<AssetHash>>),
    /// 되돌릴 시점의 새 목록. 직접 만든 것이면 만든 사람.
    Snapped(Result<Vec<SnapshotInfo>, String>, Option<PlayerId>),
    Stored(AssetHash, Result<(), String>),
    Read(AssetHash, Option<Vec<u8>>),
    /// 다른 창이 저장소를 고쳤으면 새 목록과 원본들.
    Shared(Option<(Vec<Picture>, HashSet<AssetHash>)>),
    Listed(PlayerId, Result<Picture, String>),
    Unlisted(PlayerId, Picture, bool, Result<usize, String>),
}

type Secrets = Arc<Mutex<(String, String)>>;

/// 새 연결이 거쳐 가는 문.
#[derive(Clone)]
struct Gate {
    tx: mpsc::Sender<Event>,
    /// (비밀번호, GM 열쇠)
    secrets: Secrets,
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
    let hello = timeout(HELLO_WAIT, wire::read::<ClientMsg>(&mut r, wire::MAX_HELLO, wire::HOST_IDLE)).await;
    let Ok(Ok(Frame::Msg(ClientMsg::Hello { version, name, password, gm, ticket }))) = hello else { return };
    // blake3::Hash 비교는 걸리는 시간이 일정하다.
    let matches = |secret: &str, got: [u8; 32]| blake3::Hash::from(proof(secret, &nonce)) == blake3::Hash::from(got);
    let secrets = gate.secrets.lock().unwrap().clone();
    let gm = gm.is_some_and(|k| matches(&secrets.1, k));
    let refusal = if version != VERSION {
        Some("프로그램 버전이 호스트와 다릅니다. 같은 버전으로 맞춰 주세요.".to_string())
    } else if !gm && !matches(&secrets.0, password) {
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
    let signals = Arc::new(Signals::default());
    let mut writer = tokio::spawn({
        let (signals, mut msgs, mut blobs) = (signals.clone(), msgs_rx, blobs_rx);
        async move { wire::pump(w, &mut msgs, &mut blobs, &signals, None, gm, &mut VecDeque::new()).await }
    });
    let (reply, id) = tokio::sync::oneshot::channel();
    let name = clean_name(&name).unwrap_or_default();
    // 방이 이 사람을 내보내면 닫히도록 붙잡아 두지는 않는다.
    let tell = msgs.downgrade();
    if gate.tx.send(Event::Join { name, gm, ticket, msgs, blobs, reply }).await.is_err() { return }
    let Ok(Some(id)) = id.await else {
        // 거절 사유를 다 보낼 때까지 기다린다.
        let _ = timeout(HELLO_WAIT, writer).await;
        return;
    };
    drop(permit);

    let mut assembler = Assembler::default();
    let mut refused = false;
    loop {
        let frame = tokio::select! {
            _ = &mut writer => break,
            f = wire::read::<ClientMsg>(&mut r, wire::MAX_FRAME, wire::HOST_IDLE) => f,
        };
        let ev = match frame {
            Ok(Frame::Msg(m)) => Event::Msg(id, m),
            Ok(Frame::Ping(t)) => { signals.answer(t); continue }
            Ok(Frame::Got(n)) => { signals.acked(n); continue }
            Ok(Frame::Chunk { hash, total, data }) if gm || total as usize <= MAX_PLAYER_ASSET => {
                signals.received(data.len());
                match assembler.push(hash, total, &data) {
                    Ok(Progress::Done(bytes)) => Event::Asset(hash, bytes),
                    Ok(Progress::Partial(_)) => continue,
                    Err(_) => { refused = true; break }
                }
            }
            Ok(Frame::Chunk { .. }) => { refused = true; break }
            _ => break,
        };
        if gate.tx.send(ev).await.is_err() { break }
    }
    // 까닭을 알리지 않으면 다시 연결해 같은 파일을 또 보낸다.
    if refused { if let Some(t) = tell.upgrade() { let _ = t.try_send(ServerMsg::Reject("올릴 수 없는 파일을 보내 연결이 끊어졌습니다.".into())); } }
    let _ = gate.tx.send(Event::Leave(id)).await;
    if refused {
        // 읽지 않은 것을 남긴 채 닫으면 까닭도 함께 버려지므로, 상대가 닫을 때까지 흘려보낸다.
        let mut sink = tokio::io::sink();
        let _ = timeout(Duration::from_secs(3), async { tokio::join!(&mut writer, tokio::io::copy(&mut r, &mut sink)) }).await;
    }
    writer.abort();
}

/// 재생 중인 소리. 위치는 시계로 계산한다.
struct Voice { track: Track, since: Instant, base: f32, paused: bool }

impl Voice {
    fn at(&self) -> f32 {
        let t = if self.paused { self.base } else { self.base + self.since.elapsed().as_secs_f32() };
        if self.track.repeats() && self.track.secs > 0.0 { t % self.track.secs } else { t }
    }
    fn info(&self) -> Playing {
        let t = &self.track;
        Playing { asset: t.asset, name: t.name.clone(), effect: t.effect, secs: t.secs, at: self.at(), paused: self.paused, repeat: t.repeats(), volume: t.volume }
    }
}

/// 한 사람이 한 일 하나와 그 앞뒤의 상태. 바뀌지 않은 것은 덜어 냈다.
struct Step { label: &'static str, key: (&'static str, u32), time: Instant, before: Campaign, after: Campaign }

/// 되돌리기는 사람마다 따로다. 남이 한 일은 되돌리지 않는다.
#[derive(Default)]
struct History { undo: Vec<Step>, redo: Vec<Step> }

/// 되돌릴 수 있는 일이면 이름과, 이어진 조작을 하나로 묶을 열쇠.
fn undoable(m: &ClientMsg) -> Option<(&'static str, u32)> {
    use ClientMsg as M;
    Some(match m {
        M::MoveToken { id, .. } => ("토큰 옮기기", *id),
        M::PutToken(t) if t.id == 0 => ("토큰 놓기", 0),
        M::PutToken(t) => ("토큰 고치기", t.id),
        M::RemoveToken(_) => ("토큰 삭제", 0),
        M::Setup(_) => ("맵 설정", 1),
        M::PutWall(0, _) => ("벽 그리기", 0),
        M::PutWall(id, _) => ("문 여닫기", *id),
        M::RemoveWall(_) => ("벽 지우기", 0),
        M::PutLight(0, _) => ("조명 놓기", 0),
        M::PutLight(id, _) => ("조명 고치기", *id),
        M::RemoveLight(_) => ("조명 지우기", 0),
        M::Draw(0, _) => ("그리기", 0),
        M::Draw(id, _) => ("그림 고치기", *id),
        M::Rub { .. } | M::Erase(_) | M::EraseAll(_) => ("그림 지우기", 0),
        M::PutProp(p) if p.id == 0 => ("오브젝트 놓기", 0),
        M::PutProp(p) => ("오브젝트 고치기", p.id),
        M::MoveProp { id, .. } => ("오브젝트 옮기기", *id),
        M::ActProp(_, PropAct::Add(_)) => ("카드 넣기", 1),
        M::ActProp(_, PropAct::Roll | PropAct::Start | PropAct::Pause | PropAct::Reset) => return None,
        M::ActProp(..) => ("카드 다루기", 0),
        M::RemoveProp(_) => ("오브젝트 삭제", 0),
        M::AddPage(_) | M::CopyPage(_) => ("페이지 추가", 0),
        M::RenamePage(id, _) => ("페이지 이름", *id),
        M::RemovePage(_) => ("페이지 삭제", 0),
        M::SetBar { token, .. } => ("상태 바", *token),
        M::KeepToken(_) => ("기본 토큰", 0),
        M::Party(_) => ("파티 정하기", 1),
        M::PlaceParty(_) => ("파티 배치", 0),
        M::PutVar(v) if v.id == 0 => ("룸 변수 만들기", 0),
        M::PutVar(RoomVar { id, .. }) | M::SetVar(id, _) => ("룸 변수", *id),
        M::RemoveVar(_) => ("룸 변수 삭제", 0),
        M::SetExt(..) => ("확장 설정", 1),
        M::PutSheet(s) if s.id == 0 => ("시트 만들기", 0),
        M::RemoveSheet(_) => ("시트 삭제", 0),
        M::SetTracker(_) => ("전투 순서", 1),
        M::PutHandout(h) => ("핸드아웃 고치기", h.id),
        M::RemoveHandout(_) => ("핸드아웃 삭제", 0),
        M::RemoveTrack(_) => ("음원 삭제", 0),
        M::RemoveScript(_) => ("스크립트 삭제", 0),
        _ => return None,
    })
}

struct Room {
    max_players: usize,
    peers: BTreeMap<PlayerId, Peer>,
    c: Campaign,
    log: VecDeque<ChatEntry>,
    /// 저장 파일이 있는 방인가.
    saved: bool,
    disk: Disk,
    /// 저장 스레드가 끝난 일을 알려 오는 길.
    done: mpsc::UnboundedSender<Event>,
    finished: Option<mpsc::UnboundedReceiver<Event>>,
    /// 맡긴 저장이나 저장소 확인이 아직 끝나지 않았는가.
    saving: bool,
    looking: bool,
    snapshots: Vec<SnapshotInfo>,
    assets: HashMap<AssetHash, Arc<Vec<u8>>>,
    /// 아직 올라오지 않았거나 디스크에서 읽고 있는 에셋을 기다리는 사람들.
    waiting: HashMap<AssetHash, Vec<PlayerId>>,
    voices: Vec<Voice>,
    history: HashMap<String, History>,
    /// 공용 저장소의 목록과 원본들의 사본. 묻기 위해 디스크를 기다리지 않는다.
    items: BTreeMap<ItemId, Picture>,
    held: HashSet<AssetHash>,
    /// 세션 파일에만 든 에셋.
    inside: HashSet<AssetHash>,
    /// 저장 파일 자리와 저장소에 적어 두는 이름.
    file: Option<(PathBuf, String)>,
    library_path: Option<PathBuf>,
    /// 되돌릴 시점들이 쓰는 에셋과, 저장소에 마지막으로 알린 것.
    kept: BTreeSet<AssetHash>,
    told: BTreeSet<AssetHash>,
    missing: Vec<(AssetHash, String)>,
    secrets: Option<Secrets>,
    /// 타이머를 마지막으로 흘려보낸 시각.
    clock: Instant,
    next_player: PlayerId,
    dirty: bool,
    changed_since_snapshot: bool,
    save_failed: Option<String>,
}

fn limit(n: usize, max: usize, what: &str) -> Result<(), String> {
    if n >= max { Err(format!("{what} {max}개까지 만들 수 있습니다")) } else { Ok(()) }
}

fn text_ok(s: &str, max: usize) -> Result<(), String> {
    if s.chars().count() > max { Err(format!("글이 너무 깁니다 ({max}자까지)")) } else { Ok(()) }
}

impl Room {
    fn open(cfg: &HostConfig) -> Result<Room, String> {
        let mut files = Files { store: None, library: Library::open(cfg.library.as_deref())? };
        let (mut c, mut log, mut dirty) = (Campaign { name: cfg.room.clone(), library_ready: true, ..Default::default() }, VecDeque::new(), false);
        let (mut kept, mut inside) = (BTreeSet::new(), HashSet::new());
        if let Some(f) = &cfg.file {
            let (store, saved) = Store::open(f)?;
            files.store = Some(store);
            match saved {
                Some((old, l)) => {
                    (c, log) = (old, l.into());
                    // 방을 닫은 사이에 흐른 시간은 세지 않는다.
                    for p in c.props.values_mut() { if let PropKind::Timer { running, .. } = &mut p.kind { *running = false; } }
                }
                None => dirty = true,
            }
            let old = c.library.len();
            kept = files.adopt(&mut c, cfg.library.is_some())?;
            dirty |= c.library.len() != old;
            inside = files.store.as_ref().unwrap().assets()?;
        }
        let (items, held) = (files.library.items().into_iter().map(|x| (x.id, x)).collect(), files.library.hashes());
        let snapshots = files.store.as_ref().map(|s| s.snapshots()).unwrap_or_default();
        let (done, finished) = mpsc::unbounded_channel();
        let mut room = Room {
            max_players: cfg.max_players, peers: Default::default(), c, log, saved: files.store.is_some(), disk: Disk::new(files), done, finished: Some(finished), saving: false, looking: false, snapshots,
            assets: Default::default(), waiting: Default::default(), voices: vec![], history: Default::default(), items, held, inside, file: cfg.file.clone().map(|f| { let k = library::session_key(&f); (f, k) }),
            library_path: cfg.library.clone(), kept, told: Default::default(), missing: vec![], secrets: None, clock: Instant::now(), next_player: 1, dirty, changed_since_snapshot: false, save_failed: None,
        };
        if dirty { room.save_now()?; }
        room.find_missing();
        Ok(room)
    }

    /// 저장 스레드에 맡기고, 끝나면 결과를 이벤트로 받는다.
    fn later(&self, f: impl FnOnce(&mut Files) -> Event + Send + 'static) {
        let done = self.done.clone();
        self.disk.post(move |d| { let _ = done.send(f(d)); });
    }

    /// 원본을 찾을 수 없는 에셋과 그것을 쓰는 곳을 적어 둔다.
    fn find_missing(&mut self) {
        let mut v: BTreeMap<AssetHash, String> = BTreeMap::new();
        for h in self.c.assets() { if !self.held.contains(&h) && !self.assets.contains_key(&h) && !self.inside.contains(&h) { v.insert(h, String::new()); } }
        if !v.is_empty() {
            let c = &self.c;
            let mut note = |h: AssetHash, s: String| if let Some(t) = v.get_mut(&h) { if t.is_empty() { *t = s; } };
            for s in c.scenes.values() {
                for m in s.map.iter().chain(&s.background) { note(m.asset, format!("맵 그림: {}", s.name)); }
                for t in s.tokens.values() { if let Some(h) = t.image { note(h, format!("토큰: {}", t.name)); } }
            }
            for x in c.props.values() { for h in x.assets() { note(h, format!("오브젝트: {}", x.name)); } }
            for x in c.handouts.values() { if let Some(h) = x.image { note(h, format!("핸드아웃: {}", x.title)); } }
            for t in &c.tracks { note(t.asset, format!("음원: {}", t.name)); }
        }
        self.missing = v.into_iter().collect();
    }

    async fn run(mut self, mut rx: mpsc::Receiver<Event>) {
        let mut finished = self.finished.take().expect("방은 한 번만 돈다");
        let mut tick = tokio::time::interval(Duration::from_millis(250));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let (mut saved, mut snapped, mut looked) = (Instant::now(), Instant::now(), Instant::now());
        loop {
            let ev = tokio::select! {
                e = rx.recv() => match e { Some(e) => e, None => return },
                Some(e) = finished.recv() => e,
                _ = tick.tick() => {
                    self.advance_sounds();
                    self.run_timers();
                    // 다른 창이나 옮겨 담는 일이 저장소를 고쳤으면 새 목록을 보낸다.
                    if !self.looking && looked.elapsed() > Duration::from_secs(2) {
                        (looked, self.looking) = (Instant::now(), true);
                        self.later(|d| Event::Shared(d.library.changed().then(|| (d.library.items(), d.library.hashes()))));
                    }
                    if self.dirty && saved.elapsed() > SAVE_EVERY { saved = Instant::now(); self.save(); }
                    if self.changed_since_snapshot && snapped.elapsed() > SNAPSHOT_EVERY {
                        snapped = Instant::now();
                        self.changed_since_snapshot = false;
                        if self.saved { self.snapshot(AUTO_LABEL.into(), None); }
                    }
                    continue;
                }
            };
            match ev {
                Event::Join { name, gm, ticket, msgs, blobs, reply } => {
                    self.run_timers();
                    let id = self.join(name, gm, ticket, msgs, blobs);
                    let _ = reply.send(id);
                }
                Event::Leave(id) => self.leave(id),
                Event::Msg(id, m) => {
                    let Some(p) = self.peers.get(&id).map(|p| p.player.clone()) else { continue };
                    if !matches!(m, ClientMsg::WantAsset(_) | ClientMsg::MapPing { .. }) {
                        self.dirty = true;
                        self.changed_since_snapshot = true;
                    }
                    self.run_timers();
                    if let Err(why) = self.recorded(&p, m) { self.send(id, ServerMsg::Notice(why)); }
                }
                Event::Asset(hash, bytes) => {
                    let bytes = Arc::new(bytes);
                    let (data, shared) = (bytes.clone(), self.library_path.is_some());
                    self.later(move |d| {
                        let mut r = d.library.put_blob(&hash, &data);
                        // 저장소에 쓰지 못하면 세션 파일에라도 남긴다.
                        if !shared || r.is_err() { if let Some(s) = &d.store { if s.put_asset(&hash, &data).is_ok() { r = Ok(()); } } }
                        Event::Stored(hash, r)
                    });
                    if self.missing.iter().any(|m| m.0 == hash) { self.missing.retain(|m| m.0 != hash); self.send_gm(); }
                    self.got(hash, bytes);
                }
                // 쓰지 못했으면 메모리에 든 것을 내리지 않는다.
                Event::Stored(h, Ok(())) => { self.held.insert(h); }
                Event::Stored(_, Err(e)) => self.warn_gm(e),
                Event::Read(h, b) => if let Some(b) = b { self.got(h, Arc::new(b)); },
                Event::Shared(new) => {
                    self.looking = false;
                    if let Some((items, held)) = new { (self.items, self.held) = (items.into_iter().map(|x| (x.id, x)).collect(), held); self.send_library(); }
                }
                Event::Listed(id, r) => match r {
                    Ok(x) => { self.items.insert(x.id, x.clone()); self.each(|p| Some(ServerMsg::Picture(x.id, x.seen_by(p).then(|| x.clone())))); }
                    Err(why) => self.send(id, ServerMsg::Notice(why)),
                },
                Event::Unlisted(who, x, here, r) => match r {
                    Ok(n) => {
                        self.items.remove(&x.id);
                        self.broadcast(ServerMsg::Picture(x.id, None));
                        if n > 0 || here { self.send(who, ServerMsg::Notice(format!("'{}': 목록에서 뺐습니다. 쓰고 있는 세션이 있어 원본은 남겨 둡니다.", x.name))); }
                        else if !self.items.values().any(|q| q.asset == x.asset) {
                            self.held.remove(&x.asset);
                            // 지우는 사이에 쓰기 시작했으면 다시 담는다.
                            if let Some(b) = self.assets.get(&x.asset).filter(|_| self.c.assets().contains(&x.asset)).cloned() { self.later(move |d| Event::Stored(x.asset, d.library.put_blob(&x.asset, &b))); }
                        }
                    }
                    Err(why) => self.send(who, ServerMsg::Notice(why)),
                },
                Event::Saved(r, told) => {
                    self.saving = false;
                    match r {
                        Ok(()) => { if let Some(t) = told { self.told = t; } if self.save_failed.take().is_some() { self.send_gm(); } }
                        Err(e) => {
                            self.dirty = true;
                            // 저장이 계속 실패해도 같은 경고로 채우지 않는다.
                            if self.save_failed.is_none() { self.save_failed = Some(e.clone()); self.send_gm(); self.warn_gm(format!("자동 저장에 실패했습니다. {e}")); }
                        }
                    }
                }
                Event::Snapped(r, who) => match (r, who) {
                    (Ok(v), _) => { self.snapshots = v; self.send_gm(); }
                    (Err(why), Some(id)) => self.send(id, ServerMsg::Notice(why)),
                    _ => self.changed_since_snapshot = true,
                },
                Event::Export(path, reply) => self.export(path, reply),
                Event::Load(l, reply) => { let r = self.load(*l); let _ = reply.send(r); }
                Event::Close(done) => {
                    self.dirty = true;
                    let _ = self.save_now();
                    // 같은 파일을 바로 다시 열 수 있게 놓는다.
                    self.disk.close();
                    // 플레이어들이 끊긴 줄 알고 다시 접속하려 하지 않게 알리고, 알림이 나갈 틈을 준다.
                    let guests = self.peers.values().any(|p| !p.player.gm);
                    self.each(|p| (!p.gm).then(|| ServerMsg::Reject("GM이 방을 닫았습니다.".into())));
                    if guests { tokio::time::sleep(Duration::from_millis(200)).await; }
                    let _ = done.send(());
                    return;
                }
            }
        }
    }

    /// 되돌릴 수 있는 일이면 한 사람의 기록에 앞뒤 상태를 남긴다.
    fn recorded(&mut self, p: &Player, m: ClientMsg) -> Result<(), String> {
        let Some(key) = undoable(&m) else { return self.handle(p, m) };
        let ends = matches!(m, ClientMsg::MoveToken { done: true, .. } | ClientMsg::MoveProp { done: true, .. });
        // 끄는 동안 쉴 새 없이 오는 이동은 자리밖에 바꾸지 않으므로, 무거운 것은 빼고 견준다.
        let light = matches!(m, ClientMsg::MoveToken { .. } | ClientMsg::MoveProp { .. });
        let copy = |c: &mut Campaign| if light { c.places_only() } else { c.clone() };
        let mut before = copy(&mut self.c);
        self.handle(p, m)?;
        before.next_id = self.c.next_id;
        let mut after = copy(&mut self.c);
        if before == after { return Ok(()); }
        Campaign::trim(&mut before, &mut after);
        let time = if ends { Instant::now().checked_sub(SAME_EDIT).unwrap_or(Instant::now()) } else { Instant::now() };
        let h = self.history.entry(p.name.clone()).or_default();
        match h.undo.last_mut().filter(|s| key.1 != 0 && h.redo.is_empty() && s.key == key && s.time.elapsed() < SAME_EDIT) {
            Some(s) => { Campaign::join(&mut s.before, &mut s.after, &before, &after); s.time = time; }
            None => {
                h.undo.push(Step { label: key.0, key, time, before, after });
                if h.undo.len() > UNDO { h.undo.remove(0); }
                h.redo.clear();
                self.send_history(p);
            }
        }
        Ok(())
    }

    fn send_history(&mut self, p: &Player) {
        let list = |v: &[Step]| v.iter().map(|s| s.label.to_string()).collect::<Vec<_>>();
        let (undo, redo) = self.history.get(&p.name).map(|h| (list(&h.undo), list(&h.redo))).unwrap_or_default();
        self.send(p.id, ServerMsg::History { undo, redo });
    }
    fn forget_history(&mut self) { self.history.clear(); for p in self.players() { self.send_history(&p); } }

    /// 되돌리는 사이에 권한을 잃은 것은 건드리지 못하게 한다.
    fn may_shift(&self, p: &Player, s: &Step) -> bool {
        if p.gm { return true; }
        let (a, b) = (&s.before, &s.after);
        let tokens = a.scenes.iter().chain(&b.scenes).all(|(k, x)| self.c.scenes.get(k).map_or(true, |now| {
            x.tokens.keys().all(|i| now.tokens.get(i).map_or(true, |t| now.can_move(t, p))) && x.drawings.keys().all(|i| now.drawings.get(i).map_or(true, |d| d.owner == p.name && d.layer == Layer::Token))
        }));
        let props = a.props.keys().chain(b.props.keys()).all(|i| self.c.props.get(i).map_or(true, |x| x.movable_by(p) && !x.locked));
        let sheets = a.sheets.keys().chain(b.sheets.keys()).all(|i| self.c.sheets.get(i).map_or(true, |x| x.control.allows(p)) || a.sheets.get(i) == b.sheets.get(i));
        tokens && props && sheets
    }

    fn step(&mut self, p: &Player, back: bool) -> Result<(), String> {
        let h = self.history.entry(p.name.clone()).or_default();
        let s = if back { h.undo.pop() } else { h.redo.pop() }.ok_or(if back { "되돌릴 일이 없습니다" } else { "다시 할 일이 없습니다" })?;
        if !self.may_shift(p, &s) { self.send_history(p); return Err(format!("{}: 이제 고칠 권한이 없어 건너뜁니다", s.label)); }
        let (from, to) = if back { (&s.after, &s.before) } else { (&s.before, &s.after) };
        self.c.shift(from, to);
        // 시트에 연결된 상태 바는 지금 시트를 따른다.
        for x in self.c.scenes.values_mut() { for t in x.tokens.values_mut() { Campaign::sync_bars(&self.c.sheets, t); } }
        self.send(p.id, ServerMsg::Notice(format!("{}: {}", if back { "되돌림" } else { "다시 함" }, s.label)));
        let h = self.history.entry(p.name.clone()).or_default();
        if back { h.redo.push(s); } else { h.undo.push(s); }
        self.voices.retain(|v| self.c.tracks.iter().any(|t| t.asset == v.track.asset));
        self.send_all();
        self.send_history(p);
        Ok(())
    }

    /// 받은 에셋을 메모리에 두고 기다리던 사람들에게 보낸다.
    fn got(&mut self, h: AssetHash, b: Arc<Vec<u8>>) {
        self.assets.insert(h, b.clone());
        for id in self.waiting.remove(&h).unwrap_or_default() { if let Some(p) = self.peers.get(&id) { let _ = p.blobs.send((h, b.clone())); } }
    }

    fn snapshot(&mut self, label: String, who: Option<PlayerId>) {
        self.kept.extend(self.c.assets());
        let c = self.c.clone();
        self.later(move |d| Event::Snapped(d.store.as_ref().ok_or_else(|| "저장 파일이 없는 방입니다".to_string()).and_then(|s| { s.snapshot(&c, &label, who.is_none())?; Ok(s.snapshots()) }), who));
    }

    fn export(&mut self, path: PathBuf, reply: Reply<usize>) {
        let (c, log, mem, shared) = (self.c.clone(), self.log.iter().cloned().collect::<Vec<_>>(), self.assets.clone(), self.library_path.clone());
        self.disk.post(move |d| {
            let snaps: Vec<_> = d.store.as_ref().map(|s| s.snapshots().into_iter().rev().filter_map(|i| Some((i.time, i.label, s.load_snapshot(i.id).ok()?))).collect()).unwrap_or_default();
            let mut used = c.assets();
            used.extend(snaps.iter().flat_map(|s: &(i64, String, Campaign)| s.2.assets()));
            // 저장소에 없는 것만 여기서 읽고, 나머지는 다른 저장이 밀리지 않게 따로 읽는다.
            let here: HashMap<AssetHash, Arc<Vec<u8>>> = used.into_iter().filter(|h| shared.is_none() || !d.library.has(h)).filter_map(|h| Some((h, mem.get(&h).cloned().or_else(|| d.asset(&h).map(Arc::new))?))).collect();
            std::thread::spawn(move || {
                let go = || -> Result<usize, String> {
                    let lib = shared.as_deref().map(|p| Library::open(Some(p))).transpose()?;
                    let read = |h: &AssetHash| here.get(h).map(|b| b.to_vec()).or_else(|| lib.as_ref()?.blob(h));
                    Ok(store::export(&c, &log, snaps, &path, Some(&read))?.len())
                };
                let _ = reply.send(go());
            });
        });
    }

    fn load(&mut self, l: Loaded) -> Result<usize, String> {
        // 지금 세션을 먼저 파일로 남기고, 남기지 못하면 바꾸지 않는다.
        let mut saved = None;
        if let Some((f, _)) = &self.file {
            let dir = f.parent().unwrap_or(Path::new(".")).join("백업");
            std::fs::create_dir_all(&dir).map_err(|e| format!("백업 폴더를 만들 수 없습니다: {e}"))?;
            let stem = f.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            let to = (1..).map(|i| dir.join(format!("{stem} {i}.rtable"))).find(|p| !p.exists()).unwrap();
            let (c, log, at) = (self.c.clone(), self.log.make_contiguous().to_vec(), to.clone());
            self.disk.call(move |d| d.store.as_ref().map_or(Ok(vec![]), |s| s.export(&c, &log, &at, None)))?.map_err(|e| format!("지금 세션을 백업하지 못해 불러오지 않았습니다. {e}"))?;
            saved = Some(to);
        }
        let (blobs, own) = (l.blobs, self.library_path.is_none().then(|| l.campaign.clone()));
        let (items, held) = self.disk.call(move |d| -> Result<_, String> {
            for (h, b) in blobs { d.library.put_blob(&h, &b)?; }
            if let Some(c) = own { d.library.import(&c, |_| None)?; }
            Ok((d.library.items(), d.library.hashes()))
        })??;
        (self.items, self.held) = (items.into_iter().map(|x| (x.id, x)).collect(), held);
        self.c = l.campaign;
        self.c.library.clear();
        self.c.roster.extend(self.peers.values().filter(|p| !p.player.gm).map(|p| p.player.name.clone()));
        for p in self.c.props.values_mut() { if let PropKind::Timer { running, .. } = &mut p.kind { *running = false; } }
        self.log = l.log.into();
        self.voices.clear();
        self.dirty = true;
        self.changed_since_snapshot = true;
        self.find_missing();
        self.forget_history();
        self.forget_unused();
        self.send_room();
        self.send_library();
        self.send_all();
        self.send_sound();
        self.system("GM이 저장된 세션을 불러왔습니다".into());
        if let Some(p) = saved { self.warn_gm(format!("불러오기 전의 세션을 백업 폴더에 남겼습니다: {}", p.file_name().unwrap_or_default().to_string_lossy())); }
        self.save();
        Ok(self.missing.len())
    }

    fn send_room(&mut self) { let m = ServerMsg::Room { name: self.c.name.clone(), rules: self.c.rules }; self.broadcast(m); }
    fn send_library(&mut self) { let all = self.items.clone(); self.each(|p| Some(ServerMsg::Library(all.values().filter(|x| x.seen_by(p)).cloned().collect()))); }
    fn vars_for(&self, p: &Player) -> Vec<RoomVar> { self.c.vars.values().filter_map(|v| v.view_for(p)).collect() }
    fn send_vars(&mut self) { for p in self.players() { let v = self.vars_for(&p); self.send(p.id, ServerMsg::Vars(v)); } }

    fn send_token(&mut self, page: ItemId, t: &Token) { self.on(page, |p| Some(t.view_for(p).map_or(ServerMsg::TokenRemoved(t.id), ServerMsg::TokenSet))); }

    /// 이 시트에 연결된 모든 토큰의 상태 바를 맞춘다.
    fn follow_sheet(&mut self, id: ItemId) {
        let mut changed = vec![];
        for (page, s) in &mut self.c.scenes {
            for t in s.tokens.values_mut().filter(|t| t.sheet == Some(id)) {
                let old = t.clone();
                if Campaign::sync_bars(&self.c.sheets, t) { changed.push((*page, old, t.clone())); }
            }
        }
        for (page, old, new) in changed {
            self.send_token(page, &new);
            self.extensions(ext::Event::Bars { old: &old, new: &new });
        }
    }

    /// 켜 둔 확장에 알리고, 하려는 일을 대신 한다. 확장이 한 일은 다시 알리지 않는다.
    fn extensions(&mut self, e: ext::Event) {
        for a in ext::run(&self.c, &e) {
            match a {
                Act::Announce(t) => self.system(t.chars().take(200).collect()),
                Act::Var(name, value) => {
                    match self.c.vars.values_mut().find(|v| v.name == name) {
                        Some(v) if v.value == value => continue,
                        Some(v) => v.value = value,
                        None => {
                            let v = RoomVar { id: self.c.new_id(), name, value, read: Control::Anyone, write: Control::GmOnly };
                            if v.check().is_err() || self.c.vars.len() >= 200 { continue; }
                            self.c.vars.insert(v.id, v);
                        }
                    }
                    self.send_vars();
                }
                Act::Condition { token, name, on } => {
                    let mut changed = false;
                    for x in self.c.tracker.entries.iter_mut().filter(|x| x.token == Some(token)) {
                        let has = x.conditions.iter().any(|c| c.name == name);
                        if has == on || x.conditions.len() >= 20 && on { continue; }
                        if on { x.conditions.push(Condition { name: name.clone(), turns: None }); } else { x.conditions.retain(|c| c.name != name); }
                        changed = true;
                    }
                    if changed { self.send_tracker(true); }
                }
            }
        }
    }
    fn send_tracker(&mut self, gm: bool) { let t = self.c.tracker.clone(); self.each(|p| if p.gm { gm.then(|| ServerMsg::Tracker(t.clone())) } else { Some(ServerMsg::Tracker(t.public())) }); }

    /// 굴림식에 적힌 룸 변수를 값으로 바꾼다.
    fn expand(&self, p: &Player, expr: &str) -> Result<String, String> { if expr.contains('{') { fill_vars(expr, self.c.vars.values(), p) } else { Ok(expr.into()) } }

    fn send_all(&mut self) { for p in self.players() { let v = self.view(&p); self.send(p.id, ServerMsg::View(Box::new(v))); } }

    /// 지금 상태를 저장하는 일. 부른 뒤에 바뀐 것은 들어가지 않는다.
    fn saver(&mut self) -> impl FnOnce(&mut Files) -> (Result<(), String>, Option<BTreeSet<AssetHash>>) + Send + 'static {
        let used: BTreeSet<AssetHash> = self.c.assets().union(&self.kept).copied().collect();
        let uses = self.file.as_ref().filter(|_| used != self.told).map(|f| (f.1.clone(), used));
        let state = self.dirty.then(|| (self.c.clone(), self.log.iter().cloned().collect::<Vec<_>>()));
        self.dirty = false;
        move |d| {
            let mut r = Ok(());
            if let (Some(s), Some((c, log))) = (&mut d.store, &state) { r = s.save(c, log); }
            if let (Ok(()), Some((key, used))) = (&r, &uses) { r = d.library.set_uses(key, used); }
            (r, uses.map(|u| u.1))
        }
    }

    /// 저장을 맡긴다. 앞의 저장이 아직 안 끝났으면 다음 차례로 미룬다.
    fn save(&mut self) {
        if self.saving { return; }
        self.saving = true;
        let f = self.saver();
        self.later(move |d| { let (r, told) = f(d); Event::Saved(r, told) });
    }

    fn save_now(&mut self) -> Result<(), String> {
        let f = self.saver();
        let (r, told) = self.disk.call(f)?;
        match r { Ok(()) => { if let Some(t) = told { self.told = t; } Ok(()) } Err(e) => { self.dirty = true; Err(e) } }
    }

    fn join(&mut self, name: String, gm: bool, ticket: Option<Ticket>, msgs: mpsc::Sender<ServerMsg>, blobs: mpsc::UnboundedSender<Blob>) -> Option<PlayerId> {
        // 연결이 끊긴 것을 호스트가 아직 모르는 사이에 같은 사람이 돌아왔으면 옛 연결을 치운다.
        let old = self.peers.values().find(|p| p.player.name == name && p.player.gm == gm && ticket == Some(p.ticket)).map(|p| p.player.id);
        if let Some(id) = old { self.peers.remove(&id); for w in self.waiting.values_mut() { w.retain(|x| *x != id); } }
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
        // 돌아온 사람의 표는 그대로 둔다. 새 표를 알리다가 또 끊기면 서로 다른 표를 갖게 된다.
        let ticket: Ticket = ticket.unwrap_or_else(rand::random);
        self.peers.insert(id, Peer { player: player.clone(), msgs, blobs, ticket });
        self.send(id, ServerMsg::Welcome { you: id, room: self.c.name.clone(), players: self.players(), view: Box::new(self.view(&player)), ticket });
        self.send(id, ServerMsg::Room { name: self.c.name.clone(), rules: self.c.rules });
        let seen = self.items.values().filter(|x| x.seen_by(&player)).cloned().collect();
        self.send(id, ServerMsg::Library(seen));
        self.send(id, ServerMsg::Preload(self.effects()));
        self.broadcast(ServerMsg::Players(self.players()));
        self.send_gm();
        self.send_history(&player);
        self.system(format!("{name} 님이 {}", if old.is_some() { "다시 연결되었습니다" } else { "들어왔습니다" }));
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

    /// 이 페이지에 놓인 물건 가운데 이 사람에게 보이는 것.
    fn props_for(&self, p: &Player, page: ItemId) -> Vec<Prop> { self.c.props.values().filter(|x| x.on(page)).filter_map(|x| x.view_for(p)).collect() }

    fn view(&self, p: &Player) -> View {
        let page = self.c.page_of(&p.name);
        View {
            page,
            scene: self.c.scenes[&page].view_for(p),
            props: self.props_for(p, page),
            sheets: self.c.sheets.values().filter(|s| s.control.allows(p)).cloned().collect(),
            tracker: if p.gm { self.c.tracker.clone() } else { self.c.tracker.public() },
            handouts: self.c.handouts.values().filter_map(|h| h.view_for(p)).collect(),
            playing: self.voices.iter().map(|m| m.info()).collect(),
            log: self.log.iter().filter(|e| visible(e, p)).cloned().collect(),
            vars: self.vars_for(p),
            gm: p.gm.then(|| self.gm_view()),
        }
    }

    fn gm_view(&self) -> GmView {
        GmView {
            pages: self.c.scenes.iter().map(|(i, s)| Page { id: *i, name: s.name.clone(), image: s.map.as_ref().or(s.background.as_ref()).map(|m| m.asset) }).collect(),
            active: self.c.active,
            places: self.c.roster.iter().chain(self.peers.values().map(|p| &p.player.name)).map(|n| (n.clone(), self.c.page_of(n))).collect(),
            tracks: self.c.tracks.clone(),
            scripts: self.c.scripts.clone(),
            roster: self.c.roster.iter().cloned().collect(),
            snapshots: self.snapshots.clone(),
            party: self.c.party.iter().filter(|i| self.c.scenes.values().any(|s| s.tokens.contains_key(i))).copied().collect(),
            exts: self.c.exts.clone(),
            defaults: self.c.defaults.clone(),
            max_players: self.max_players,
            locked: self.secrets.as_ref().is_some_and(|s| !s.lock().unwrap().0.is_empty()),
            missing: self.missing.clone(),
            unsaved: self.save_failed.clone(),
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
    /// 이 페이지를 보고 있는 사람에게만 보낸다.
    fn on(&mut self, page: ItemId, f: impl Fn(&Player) -> Option<ServerMsg>) {
        let here: Vec<Player> = self.players().into_iter().filter(|p| self.c.page_of(&p.name) == page).collect();
        for p in here { if let Some(m) = f(&p) { self.send(p.id, m); } }
    }
    fn to_page(&mut self, page: ItemId, m: ServerMsg) { self.on(page, |_| Some(m.clone())) }
    fn page_mut(&mut self, page: ItemId) -> &mut Scene { self.c.scenes.get_mut(&page).expect("page_of는 있는 페이지만 돌려준다") }

    /// 페이지를 바꾸는 일을 하고, 보는 페이지가 달라진 사람에게만 새 페이지를 보낸다.
    fn repage(&mut self, f: impl FnOnce(&mut Campaign)) {
        let old: Vec<(Player, ItemId)> = self.players().into_iter().map(|p| { let at = self.c.page_of(&p.name); (p, at) }).collect();
        f(&mut self.c);
        for (p, was) in old {
            let id = self.c.page_of(&p.name);
            if id == was { continue; }
            let m = ServerMsg::Page { id, scene: Box::new(self.c.scenes[&id].view_for(&p)), props: self.props_for(&p, id) };
            self.send(p.id, m);
        }
        self.send_gm();
        self.forget_unused();
    }

    fn send_prop(&mut self, id: ItemId) {
        let x = self.c.props.get(&id).cloned();
        for p in self.players() {
            let page = self.c.page_of(&p.name);
            self.send(p.id, ServerMsg::Prop(id, x.as_ref().filter(|x| x.on(page)).and_then(|x| x.view_for(&p))));
        }
    }

    /// 돌고 있는 타이머에서 지난 시간만큼 뺀다.
    fn run_timers(&mut self) {
        let dt = std::mem::replace(&mut self.clock, Instant::now()).elapsed().as_secs_f32();
        let mut over = vec![];
        for p in self.c.props.values_mut() {
            let PropKind::Timer { left, running, .. } = &mut p.kind else { continue };
            if !*running { continue; }
            *left = (*left - dt).max(0.0);
            if *left <= 0.0 { *running = false; over.push((p.id, p.name.clone(), p.hidden())); }
        }
        for (id, name, hidden) in over {
            self.dirty = true;
            self.send_prop(id);
            let text = format!("{} 시간이 끝났습니다", if name.is_empty() { "타이머" } else { &name });
            if hidden { self.warn_gm(text) } else { self.system(text) }
        }
    }
    fn send_sheet(&mut self, s: Sheet) {
        // 권한을 잃은 사람의 화면에서는 사라져야 한다.
        self.each(|p| Some(if s.control.allows(p) { ServerMsg::Sheet(s.clone()) } else { ServerMsg::SheetRemoved(s.id) }));
        self.follow_sheet(s.id);
    }

    fn chat(&mut self, e: ChatEntry) {
        self.log.push_back(e.clone());
        if self.log.len() > LOG_KEEP { self.log.pop_front(); }
        self.each(|p| visible(&e, p).then(|| ServerMsg::Chat(e.clone())));
        if let ChatBody::Roll { roll, secret: false, .. } = &e.body { self.extensions(ext::Event::Rolled { who: if e.speaker.is_empty() { &e.from } else { &e.speaker }, roll }); }
    }

    fn system(&mut self, text: String) {
        self.chat(ChatEntry { from: String::new(), speaker: String::new(), gm: false, body: ChatBody::System(text) });
    }

    fn send_sound(&mut self) { let v = self.voices.iter().map(|m| m.info()).collect(); self.broadcast(ServerMsg::Sound(v)) }

    fn advance_sounds(&mut self) {
        let n = self.voices.len();
        self.voices.retain(|v| v.paused || v.track.secs <= 0.0 || v.at() < v.track.secs);
        if self.voices.len() != n { self.send_sound(); }
    }

    fn sound(&mut self, h: AssetHash, cmd: SoundCmd) -> Result<(), String> {
        let i = self.voices.iter().position(|v| v.track.asset == h);
        match (cmd, i) {
            (SoundCmd::Play, _) => {
                let t = self.c.tracks.iter().find(|t| t.asset == h).cloned().ok_or("없는 음원입니다")?;
                // 음악은 한 번에 하나만, 효과음은 겹쳐서 난다.
                self.voices.retain(|v| v.track.asset != h && (t.effect || v.track.effect));
                self.voices.push(Voice { track: t, since: Instant::now(), base: 0.0, paused: false });
            }
            (SoundCmd::Stop, Some(i)) => { self.voices.remove(i); }
            (SoundCmd::Pause, Some(i)) => { let v = &mut self.voices[i]; v.base = v.at(); v.paused = true; }
            (SoundCmd::Resume, Some(i)) => { let v = &mut self.voices[i]; if v.paused { (v.since, v.paused) = (Instant::now(), false); } }
            (SoundCmd::Seek(at), Some(i)) if at.is_finite() => { let v = &mut self.voices[i]; (v.base, v.since) = (at.clamp(0.0, (v.track.secs - 0.05).max(0.0)), Instant::now()); }
            _ => return Ok(()),
        }
        self.send_sound();
        Ok(())
    }

    fn handle(&mut self, p: &Player, m: ClientMsg) -> Result<(), String> {
        let say = |body| ChatEntry { from: p.name.clone(), speaker: String::new(), gm: p.gm, body };
        let say_as = |speaker: String, body| ChatEntry { speaker, ..say(body) };
        let page = self.c.page_of(&p.name);
        match m {
            ClientMsg::Hello { .. } => {}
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
                let roll = dice::roll(&self.expand(p, &expr)?, &mut rng)?;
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
                let old = self.c.scenes[&page].tokens.get(&t.id).filter(|o| o.editable_by(p)).ok_or("조작 권한이 있는 토큰만 고칠 수 있습니다")?;
                // 층, 권한, 가려진 값처럼 GM이 정하는 것은 그대로 둔다.
                let t = old.accept(t);
                return self.gm(p, ClientMsg::PutToken(t));
            }
            ClientMsg::SetBar { token, bar, now, max } => {
                let t = self.c.scenes[&page].tokens.get(&token).filter(|t| t.visible_to(p)).ok_or("없는 토큰입니다")?;
                let own = t.control.allows(p);
                let b = t.bars.get(bar as usize).filter(|b| b.on && b.view.allows(p, own) && b.edit.allows(p, own)).ok_or("이 상태 바를 고칠 권한이 없습니다")?;
                let linked = t.sheet.zip(b.field.clone()).and_then(|(s, f)| Some((s, self.c.sheets.get(&s)?.field(&f)?.value.clone(), f)));
                match linked {
                    Some((s, Value::Pool(_, m), f)) => { let v = Value::Pool(now, max.unwrap_or(m)); if !v.ok() { return Err("상태 바의 값이 올바르지 않습니다".into()); } self.set_field(s, &f, v); }
                    Some((s, Value::Number(_), f)) => { let v = Value::Number(now); if !v.ok() { return Err("상태 바의 값이 올바르지 않습니다".into()); } self.set_field(s, &f, v); }
                    _ => {
                        let old = t.clone();
                        let mut t = old.clone();
                        (t.bars[bar as usize].now, t.bars[bar as usize].max) = (now, max);
                        if !t.valid() { return Err("상태 바의 값이 올바르지 않습니다".into()); }
                        self.page_mut(page).tokens.insert(token, t.clone());
                        self.send_token(page, &t);
                        self.extensions(ext::Event::Bars { old: &old, new: &t });
                    }
                }
            }
            ClientMsg::KeepToken(id) => {
                let t = self.c.scenes[&page].tokens.get(&id).filter(|t| t.editable_by(p)).ok_or("조작 권한이 있는 토큰만 저장할 수 있습니다")?.clone();
                let s = t.sheet.ok_or("먼저 캐릭터 시트를 연결해 주세요")?;
                self.own_sheet(p, s)?;
                self.c.defaults.insert(s, Token { pos: [0.0; 2], ..t });
                self.send_gm();
                self.send(p.id, ServerMsg::Notice("이 토큰을 시트의 기본 토큰으로 저장했습니다".into()));
            }
            ClientMsg::Undo => return self.step(p, true),
            ClientMsg::Redo => return self.step(p, false),
            ClientMsg::PutProp(mut x) if !p.gm => {
                if x.id == 0 {
                    if !self.c.rules.draw { return Err("GM이 플레이어의 그리기를 막아 두었습니다".into()); }
                    if !matches!(x.kind, PropKind::Text(_) | PropKind::Pin { .. }) { return Err("글과 핀만 놓을 수 있습니다".into()); }
                    (x.layer, x.page, x.open) = (Layer::Token, Some(page), false);
                } else {
                    let o = self.c.props.get(&x.id).filter(|o| o.on(page) && o.mine(p)).ok_or("내가 놓은 글과 핀만 고칠 수 있습니다")?;
                    (x.layer, x.page, x.open) = (o.layer, o.page, o.open);
                }
                return self.gm(p, ClientMsg::PutProp(x));
            }
            ClientMsg::RemoveProp(id) if !p.gm => {
                self.c.props.get(&id).filter(|o| o.on(page) && o.mine(p)).ok_or("내가 놓은 글과 핀만 지울 수 있습니다")?;
                return self.gm(p, ClientMsg::RemoveProp(id));
            }
            ClientMsg::PutPicture(mut x) => {
                text_ok(&x.name, 80)?;
                if x.name.trim().is_empty() { return Err("자료의 이름을 적어 주세요".into()); }
                if x.id == 0 {
                    if !p.gm && !self.c.rules.upload { return Err("GM이 플레이어의 업로드를 막아 두었습니다".into()); }
                    if !x.secs.is_finite() { x.secs = 0.0; }
                    x.owner = p.name.clone();
                    let p = p.clone();
                    // 같은 파일을 잇달아 올려도 겹치지 않게 넣는 순간에 확인한다.
                    self.later(move |d| Event::Listed(p.id, (|| {
                        limit(d.library.count(), 20_000, "공용 에셋은")?;
                        if d.library.items().iter().any(|q| q.asset == x.asset && q.shelf == x.shelf && q.seen_by(&p)) { return Err(format!("{}: 이미 라이브러리에 있는 파일입니다", x.name)); }
                        d.library.add(&x)
                    })()));
                } else {
                    let old = self.items.get(&x.id).filter(|o| o.owned_by(p)).ok_or("올린 사람과 GM만 고칠 수 있습니다")?.clone();
                    if old.shelf.audio() != x.shelf.audio() { return Err("그림과 소리의 분류는 서로 바꿀 수 없습니다".into()); }
                    let (x, id) = (Picture { name: x.name, shelf: x.shelf, shared: x.shared, ..old }, p.id);
                    self.later(move |d| Event::Listed(id, d.library.edit(&x).map(|_| x)));
                }
            }
            ClientMsg::RemovePicture(id) => {
                let Some(x) = self.items.get(&id).cloned() else { return Ok(()) };
                if !x.owned_by(p) { return Err("올린 사람과 GM만 지울 수 있습니다".into()); }
                let here = self.c.assets().contains(&x.asset) || self.history.values().flat_map(|h| h.undo.iter().chain(&h.redo)).any(|s| s.before.assets().contains(&x.asset) || s.after.assets().contains(&x.asset));
                let who = p.id;
                self.later(move |d| { let r = d.library.remove(&x, here); Event::Unlisted(who, x, here, r) });
            }
            ClientMsg::SetVar(id, value) => {
                let v = self.c.vars.get_mut(&id).filter(|v| v.write.allows(p)).ok_or("이 룸 변수를 고칠 권한이 없습니다")?;
                if !v.value.same_kind(&value) || !value.ok() { return Err("룸 변수의 값이 올바르지 않습니다".into()); }
                v.value = value;
                self.send_vars();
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
                let roll = dice::roll(&self.expand(p, &expr)?, &mut rng)?;
                self.chat(say(ChatBody::Roll { label, roll, secret, seed: rng.gen() }));
            }
            ClientMsg::Command { name, args } => {
                text_ok(&args, 500)?;
                let sheets = self.c.sheets.values().cloned().collect();
                let r = script::run(&self.c.scripts, sheets, self.c.vars.values().cloned().collect(), p, &name, args.trim());
                let effects = r.ok_or_else(|| format!("/{name} 명령은 없습니다. /r, /gr, /w 를 쓸 수 있습니다."))??;
                for e in effects {
                    match e {
                        Effect::Say(t) => self.chat(say(ChatBody::Say(t))),
                        Effect::Roll(label, roll) => self.chat(say(ChatBody::Roll { label, roll, secret: false, seed: rand::random() })),
                        Effect::Set { sheet, field, value } => {
                            self.set_field(sheet, &field, value);
                        }
                        Effect::Var(id, value) => if let Some(v) = self.c.vars.get_mut(&id) { v.value = value; self.send_vars(); },
                    }
                }
            }
            ClientMsg::MoveToken { id, pos, done } => return self.move_token(p, id, pos, done),
            ClientMsg::WantAsset(h) => {
                if let Some(b) = self.assets.get(&h) {
                    if let Some(peer) = self.peers.get(&p.id) { let _ = peer.blobs.send((h, b.clone())); }
                } else if self.waiting.contains_key(&h) || self.waiting.len() <= 5000 {
                    // 맵 지정이나 업로드보다 요청이 먼저 올 수 있으므로, 디스크에 없어도 기억해 둔다.
                    let w = self.waiting.entry(h).or_default();
                    if !w.contains(&p.id) { w.push(p.id); }
                    self.later(move |d| Event::Read(h, d.asset(&h)));
                }
            }
            ClientMsg::MapPing { pos, focus } if valid_pos(pos) => {
                if !p.gm && !self.c.rules.ping { return Err("GM이 플레이어의 핑을 막아 두었습니다".into()); }
                if !p.gm && focus { return Err("시선 집중 핑은 GM만 쓸 수 있습니다".into()); }
                self.to_page(page, ServerMsg::MapPing { by: p.name.clone(), pos, focus });
            }
            ClientMsg::MapPing { .. } => {}
            ClientMsg::Draw(mut id, mut d) => {
                if !d.valid() { return Err("그릴 수 없는 모양입니다".into()); }
                if !p.gm { d.layer = Layer::Token; }
                if !p.gm && !self.c.rules.draw { return Err("GM이 플레이어의 그리기를 막아 두었습니다".into()); }
                if id == 0 {
                    limit(self.c.scenes[&page].drawings.len(), 5000, "그림은")?;
                    id = self.c.new_id();
                    d.owner = p.name.clone();
                } else {
                    let Some(old) = self.c.scenes[&page].drawings.get(&id) else { return Ok(()) };
                    if !p.gm && (old.owner != p.name || old.layer != Layer::Token) { return Err("다른 사람의 그림은 고칠 수 없습니다".into()); }
                    d.owner = old.owner.clone();
                }
                self.page_mut(page).drawings.insert(id, d.clone());
                self.send_drawing(page, id, Some(d));
            }
            ClientMsg::Rub { layer, path, radius, strength } => {
                let layer = if p.gm { layer } else { Layer::Token };
                if path.is_empty() || path.len() > 600 || !path.iter().all(|q| valid_pos(*q)) || !(0.1..=5000.0).contains(&radius) || !(0.0..=1.0).contains(&strength) { return Err("지울 수 없는 자리입니다".into()); }
                let hits: Vec<_> = self.c.scenes[&page].drawings.iter().filter(|(_, d)| d.layer == layer && (p.gm || d.owner == p.name))
                    .filter_map(|(id, d)| Some((*id, d.rub(&path, radius, strength)?))).collect();
                let total = self.c.scenes[&page].drawings.len() + hits.iter().map(|h| h.1.len()).sum::<usize>();
                if total > 8000 { return Err("그림이 너무 잘게 나뉘었습니다. 그림을 하나씩 지워 주세요.".into()); }
                for (id, rest) in hits {
                    if rest.is_empty() { self.page_mut(page).drawings.remove(&id); self.send_drawing(page, id, None); }
                    // 첫 조각이 원래 번호를 이어받아 겹친 순서를 지킨다.
                    for (i, d) in rest.into_iter().enumerate() {
                        let id = if i == 0 { id } else { self.c.new_id() };
                        self.page_mut(page).drawings.insert(id, d.clone());
                        self.send_drawing(page, id, Some(d));
                    }
                }
            }
            ClientMsg::Erase(id) => {
                let Some(d) = self.c.scenes[&page].drawings.get(&id) else { return Ok(()) };
                if !p.gm && (d.owner != p.name || d.layer != Layer::Token) { return Err("다른 사람의 그림은 지울 수 없습니다".into()); }
                self.page_mut(page).drawings.remove(&id);
                self.send_drawing(page, id, None);
            }
            ClientMsg::MoveProp { id, pos, done } => {
                let Some(x) = self.c.props.get_mut(&id).filter(|x| x.on(page) && (p.gm || !x.hidden())) else { return Ok(()) };
                if x.locked || !x.movable_by(p) || !valid_pos(pos) { self.send_prop(id); return Err("고정되었거나 옮길 권한이 없는 오브젝트입니다".into()); }
                x.pos = pos;
                let who = p.id;
                let x = x.clone();
                for q in self.players() {
                    if q.id == who && !done || !x.on(self.c.page_of(&q.name)) { continue; }
                    if let Some(v) = x.view_for(&q) { self.send(q.id, ServerMsg::Prop(id, Some(v))); }
                }
            }
            ClientMsg::ActProp(id, act) => {
                let Some(x) = self.c.props.get(&id).filter(|x| x.on(page) && (p.gm || !x.hidden())) else { return Ok(()) };
                if !p.gm && (!x.open || matches!(act, PropAct::Add(_) | PropAct::Remove(_))) { return Err("GM만 쓸 수 있는 오브젝트입니다".into()); }
                return self.act_prop(p, id, act);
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
            m => return self.gm(p, m),
        }
        Ok(())
    }

    /// GM 레이어의 그림은 플레이어에게 보내지 않는다.
    fn send_drawing(&mut self, page: ItemId, id: ItemId, d: Option<Drawing>) {
        self.on(page, |p| Some(ServerMsg::Drawing(id, d.clone().filter(|d| p.gm || d.layer != Layer::Gm))));
    }

    fn act_prop(&mut self, p: &Player, id: ItemId, act: PropAct) -> Result<(), String> {
        use rand::seq::SliceRandom;
        let mut rng = rand::rngs::OsRng;
        let mut x = self.c.props[&id].clone();
        let mut also = None;
        match (&mut x.kind, act) {
            (PropKind::Dice { sides, value }, PropAct::Roll) => {
                let roll = dice::roll(&format!("1d{sides}"), &mut rng)?;
                *value = roll.total.clamp(1, *sides as i64) as u32;
                let label = if x.name.is_empty() { "다이스 심볼".to_string() } else { x.name.clone() };
                let e = ChatEntry { from: p.name.clone(), speaker: String::new(), gm: p.gm, body: ChatBody::Roll { label, roll, secret: x.hidden(), seed: rng.gen() } };
                self.chat(e);
            }
            (PropKind::Image { up, back: Some(_), .. }, PropAct::Flip) => *up = !*up,
            (PropKind::Image { .. }, PropAct::Flip) => return Err("뒷면 그림을 먼저 정해 주세요".into()),
            (PropKind::Deck { up, .. }, PropAct::Flip) => *up = !*up,
            (PropKind::Deck { cards, .. }, PropAct::Shuffle) => cards.shuffle(&mut rng),
            (PropKind::Deck { cards, back, .. }, PropAct::Draw) => {
                limit(self.c.props.len(), 1000, "오브젝트는")?;
                let c = cards.pop().ok_or("덱에 남은 카드가 없습니다")?;
                let n = self.c.props.values().filter(|q| matches!(q.kind, PropKind::Image { deck: Some(d), .. } if d == id)).count() as f32;
                let top = self.c.props.values().map(|q| q.order).max().unwrap_or(0) + 1;
                also = Some(Prop {
                    id: self.c.new_id(), page: x.page, name: c.name, size: x.size, angle: 0.0, order: top, locked: false, layer: x.layer, owner: x.owner.clone(), open: x.open,
                    // 뽑은 카드가 서로를 다 가리지 않게 조금씩 옆에 놓는다.
                    pos: [x.pos[0] + x.size[0] * (1.15 + 0.25 * (n % 12.0)), x.pos[1]],
                    kind: PropKind::Image { front: c.front, back: *back, up: true, deck: Some(id) },
                });
            }
            (PropKind::Deck { cards, .. }, PropAct::Put(card)) => {
                let Some(Prop { kind: PropKind::Image { front, .. }, name, page, locked: false, .. }) = self.c.props.get(&card).cloned() else { return Ok(()) };
                if !p.gm && !(self.c.props[&card].open && self.c.props[&card].view_for(p).is_some() && page == x.page) { return Err("이 카드는 넣을 수 없습니다".into()); }
                cards.push(Card { front, name });
                self.c.props.remove(&card);
                self.send_prop(card);
            }
            (PropKind::Deck { cards, .. }, PropAct::Gather) => {
                let out: Vec<ItemId> = self.c.props.iter().filter(|(_, q)| matches!(q.kind, PropKind::Image { deck: Some(d), .. } if d == id)).map(|q| *q.0).collect();
                for i in out {
                    if let Some(Prop { kind: PropKind::Image { front, .. }, name, .. }) = self.c.props.remove(&i) { cards.push(Card { front, name }); }
                    self.send_prop(i);
                }
            }
            (PropKind::Deck { cards, .. }, PropAct::Add(c)) => cards.push(c),
            (PropKind::Deck { cards, .. }, PropAct::Remove(i)) => if (i as usize) < cards.len() { cards.remove(i as usize); },
            (PropKind::Timer { total, left, running }, a) => match a {
                PropAct::Start => { if *left <= 0.0 { *left = *total; } *running = true; }
                PropAct::Pause => *running = false,
                PropAct::Reset => (*left, *running) = (*total, false),
                _ => return Ok(()),
            },
            _ => return Ok(()),
        }
        if !x.valid() { return Err("오브젝트 값이 올바르지 않습니다".into()); }
        self.c.props.insert(id, x);
        self.send_prop(id);
        if let Some(n) = also { let i = n.id; self.c.props.insert(i, n); self.send_prop(i); }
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
        let page = self.c.page_of(&p.name);
        let s = self.page_mut(page);
        let Some(t) = s.tokens.get(&id).filter(|t| t.visible_to(p)) else { return Ok(()) };
        let from = t.pos;
        let refuse = if !valid_pos(pos) { Some("옮길 수 없는 자리입니다") }
            else if t.locked { Some("위치를 고정한 토큰입니다") }
            else if !t.editable_by(p) { Some("이 토큰을 움직일 권한이 없습니다") }
            else if !s.can_move(t, p) { Some("GM이 이동을 막아 두었습니다") }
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
        self.on(page, |q| ((done || q.id != p.id) && t.visible_to(q)).then_some(ServerMsg::TokenMoved { id, pos: to }));
        Ok(())
    }

    /// 권한을 확인한 뒤에 처리하는 메시지.
    fn gm(&mut self, me: &Player, m: ClientMsg) -> Result<(), String> {
        let page = self.c.page_of(&me.name);
        match m {
            ClientMsg::PutToken(mut t) => {
                clean_name(&t.name)?;
                if !t.valid() { return Err("토큰 값이 올바르지 않습니다".into()); }
                if t.sheet.is_some_and(|s| !self.c.sheets.contains_key(&s)) { t.sheet = None; }
                let mut old = None;
                if t.id == 0 {
                    limit(self.c.scenes[&page].tokens.len(), 2000, "토큰은")?;
                    t.id = self.c.new_id();
                    let g = &self.c.scenes[&page].grid;
                    if g.snap { t.pos = g.snap(t.pos, t.cells); }
                } else {
                    // 편집 중에 다른 사람이 옮긴 위치를 덮어쓰지 않는다.
                    let Some(o) = self.c.scenes[&page].tokens.get(&t.id) else { return Ok(()) };
                    t.pos = o.pos;
                    old = Some(o.clone());
                }
                // 연결은 그대로 두고 값만 고쳤으면 시트의 값을 고친 것으로 본다.
                let wrote: Vec<(ItemId, String, i64, Option<i64>)> = old.iter().filter(|o| o.sheet == t.sheet).flat_map(|o| t.bars.iter().zip(&o.bars).filter(|(n, o)| n.field == o.field && (n.now, n.max) != (o.now, o.max)))
                    .filter_map(|(n, _)| Some((t.sheet?, n.field.clone()?, n.now, n.max))).collect();
                Campaign::sync_bars(&self.c.sheets, &mut t);
                self.page_mut(page).tokens.insert(t.id, t.clone());
                self.send_token(page, &t);
                for (s, f, now, max) in wrote {
                    let v = match self.c.sheets.get(&s).and_then(|s| s.field(&f)).map(|f| &f.value) { Some(Value::Pool(_, m)) => Value::Pool(now, max.unwrap_or(*m)), Some(Value::Number(_)) => Value::Number(now), _ => continue };
                    self.set_field(s, &f, v);
                }
                if let Some(old) = old.filter(|o| o.bars != t.bars) { self.extensions(ext::Event::Bars { old: &old, new: &t }); }
            }
            ClientMsg::Party(v) => {
                if v.len() > 50 { return Err("파티는 50명까지입니다".into()); }
                self.c.party = v;
                self.c.party.dedup();
                self.send_gm();
            }
            ClientMsg::PlaceParty(at) => {
                if !valid_pos(at) { return Err("놓을 수 없는 자리입니다".into()); }
                let all: Vec<(ItemId, Token)> = self.c.party.iter().filter_map(|i| self.c.scenes.iter().find_map(|(k, s)| Some((*k, s.tokens.get(i)?.clone())))).collect();
                if all.is_empty() { return Err("파티에 등록한 토큰이 없습니다. 토큰을 오른쪽 클릭해 '파티 정의'에서 넣어 주세요.".into()); }
                let (fixed, all): (Vec<_>, Vec<_>) = all.into_iter().partition(|(_, t)| t.locked);
                let skip = all.iter().map(|(_, t)| t.id).collect();
                let spots = self.c.scenes[&page].room_for(at, &all.iter().map(|(_, t)| t.cells).collect::<Vec<_>>(), &skip);
                for ((from, mut t), pos) in all.into_iter().zip(spots) {
                    if from != page { self.page_mut(from).tokens.remove(&t.id); self.to_page(from, ServerMsg::TokenRemoved(t.id)); }
                    t.pos = pos;
                    self.page_mut(page).tokens.insert(t.id, t.clone());
                    self.send_token(page, &t);
                }
                if !fixed.is_empty() { self.warn_gm(format!("위치를 고정한 토큰 {}개는 옮기지 않았습니다", fixed.len())); }
            }
            ClientMsg::SetRoom(s) => {
                let name = clean_name(&s.name)?;
                if !(1..=32).contains(&s.max_players) { return Err("최대 인원은 1~32명입니다".into()); }
                (self.c.name, self.c.rules, self.max_players) = (name, s.rules, s.max_players);
                if let (Some(p), Some(x)) = (s.password, &self.secrets) { x.lock().unwrap().0 = p.chars().take(100).collect(); }
                self.send_room();
                self.send_gm();
            }
            ClientMsg::Kick(name) => {
                let Some(id) = self.peers.values().find(|p| p.player.name == name && !p.player.gm).map(|p| p.player.id) else { return Err("방에 없는 플레이어입니다".into()) };
                self.send(id, ServerMsg::Reject("GM이 방에서 내보냈습니다.".into()));
                self.leave(id);
            }
            ClientMsg::PutVar(mut v) => {
                v.check()?;
                if self.c.vars.values().any(|x| x.name == v.name && x.id != v.id) { return Err(format!("'{}' 룸 변수가 이미 있습니다", v.name)); }
                if v.id == 0 { limit(self.c.vars.len(), 200, "룸 변수는")?; v.id = self.c.new_id(); } else if !self.c.vars.contains_key(&v.id) { return Ok(()); }
                self.c.vars.insert(v.id, v);
                self.send_vars();
            }
            ClientMsg::RemoveVar(id) => { self.c.vars.remove(&id); self.send_vars(); }
            ClientMsg::SetExt(id, x) => {
                ext::check(&id, &x)?;
                self.c.exts.insert(id, x);
                self.send_gm();
            }
            ClientMsg::ReplaceAsset { old, new } => {
                self.c.replace_asset(old, new);
                self.missing.retain(|m| m.0 != old);
                self.send_all();
            }
            ClientMsg::RemoveToken(id) => if self.page_mut(page).tokens.remove(&id).is_some() { self.to_page(page, ServerMsg::TokenRemoved(id)) },
            ClientMsg::Setup(s) => {
                if !s.valid() { return Err("맵 설정 값이 올바르지 않습니다".into()); }
                self.page_mut(page).set_setup(*s.clone());
                self.to_page(page, ServerMsg::Setup(s));
                self.send_gm();
                self.forget_unused();
            }
            ClientMsg::PutWall(mut id, w) => {
                if !valid_pos(w.a) || !valid_pos(w.b) { return Err("벽 위치가 올바르지 않습니다".into()); }
                if id == 0 { limit(self.c.scenes[&page].walls.len(), 20_000, "벽은")?; id = self.c.new_id(); }
                else if !self.c.scenes[&page].walls.contains_key(&id) { return Ok(()); }
                self.page_mut(page).walls.insert(id, w);
                self.to_page(page, ServerMsg::Wall(id, Some(w)));
            }
            ClientMsg::RemoveWall(id) => { self.page_mut(page).walls.remove(&id); self.to_page(page, ServerMsg::Wall(id, None)); }
            ClientMsg::PutLight(mut id, l) => {
                if !valid_pos(l.pos) || !(0.5..=200.0).contains(&l.radius) { return Err("조명 값이 올바르지 않습니다".into()); }
                if id == 0 { limit(self.c.scenes[&page].lights.len(), 500, "조명은")?; id = self.c.new_id(); }
                else if !self.c.scenes[&page].lights.contains_key(&id) { return Ok(()); }
                self.page_mut(page).lights.insert(id, l);
                self.to_page(page, ServerMsg::Light(id, Some(l)));
            }
            ClientMsg::RemoveLight(id) => { self.page_mut(page).lights.remove(&id); self.to_page(page, ServerMsg::Light(id, None)); }
            ClientMsg::EraseAll(layer) => {
                let ids: Vec<ItemId> = self.c.scenes[&page].drawings.iter().filter(|(_, d)| d.layer == layer).map(|d| *d.0).collect();
                for id in ids { self.page_mut(page).drawings.remove(&id); self.send_drawing(page, id, None); }
            }

            ClientMsg::PutProp(mut x) => {
                if x.page.is_some_and(|p| !self.c.scenes.contains_key(&p)) { return Err("없는 페이지입니다".into()); }
                if x.id == 0 {
                    limit(self.c.props.len(), 1000, "오브젝트는")?;
                    x.id = self.c.new_id();
                    x.owner = me.name.clone();
                } else {
                    let Some(old) = self.c.props.get(&x.id) else { return Ok(()) };
                    (x.pos, x.owner) = (old.pos, old.owner.clone());
                    match (&mut x.kind, &old.kind) {
                        // 고치는 사이에 뽑거나 섞은 것을 덮어쓰지 않는다.
                        (PropKind::Deck { cards, .. }, PropKind::Deck { cards: now, .. }) => *cards = now.clone(),
                        (PropKind::Timer { total, left, running }, PropKind::Timer { total: t, left: l, running: r }) => (*left, *running) = if total == t { (*l, *r) } else { (*total, false) },
                        (PropKind::Dice { .. }, PropKind::Dice { .. }) | (PropKind::Image { .. }, PropKind::Image { .. }) | (PropKind::Text(_), PropKind::Text(_)) | (PropKind::Pin { .. }, PropKind::Pin { .. }) => {}
                        _ => return Err("오브젝트의 종류는 바꿀 수 없습니다".into()),
                    }
                }
                if !x.valid() { return Err("오브젝트 값이 올바르지 않습니다".into()); }
                let id = x.id;
                self.c.props.insert(id, x);
                self.send_prop(id);
            }
            ClientMsg::RemoveProp(id) => if self.c.props.remove(&id).is_some() { self.send_prop(id) },
            ClientMsg::CutIn(h) => self.broadcast(ServerMsg::CutIn(h)),

            ClientMsg::AddPage(mut s) => {
                limit(self.c.scenes.len(), 200, "페이지는")?;
                text_ok(&s.name, 40)?;
                if s.walls.len() > 20_000 || s.lights.len() > 500 { return Err("페이지가 너무 큽니다".into()); }
                s.upgrade();
                if !s.setup().valid() { return Err("맵 설정 값이 올바르지 않습니다".into()); }
                s.tokens.clear();
                s.drawings.clear();
                self.add_page(me, *s);
            }
            ClientMsg::CopyPage(from) => {
                limit(self.c.scenes.len(), 200, "페이지는")?;
                let Some(mut s) = self.c.scenes.get(&from).cloned() else { return Ok(()) };
                s.name = s.name.chars().take(35).chain(" 사본".chars()).collect();
                let props: Vec<Prop> = self.c.props.values().filter(|x| x.page == Some(from)).cloned().collect();
                let id = self.add_page(me, s);
                // 뽑아 둔 카드는 복사한 덱에 이어 붙인다.
                let ids: HashMap<ItemId, ItemId> = props.iter().map(|x| (x.id, self.c.new_id())).collect();
                for mut x in props {
                    (x.id, x.page) = (ids[&x.id], Some(id));
                    if let PropKind::Image { deck: Some(d), .. } = &mut x.kind { *d = ids.get(d).copied().unwrap_or(*d); }
                    let i = x.id;
                    self.c.props.insert(i, x);
                    self.send_prop(i);
                }
            }
            ClientMsg::RenamePage(id, n) => { text_ok(&n, 40)?; if let Some(s) = self.c.scenes.get_mut(&id) { s.name = n; } self.send_gm(); }
            ClientMsg::RemovePage(id) => {
                if self.c.scenes.len() == 1 { return Err("마지막 페이지는 지울 수 없습니다".into()); }
                self.repage(|c| {
                    c.scenes.remove(&id);
                    c.props.retain(|_, x| x.page != Some(id));
                    c.places.retain(|_, p| *p != id);
                    if c.active == id { c.active = *c.scenes.keys().next().unwrap(); }
                });
            }
            ClientMsg::LookPage(id) => if self.c.scenes.contains_key(&id) { self.repage(|c| place(c, &me.name, Some(id))) },
            ClientMsg::AllPage(id) => if self.c.scenes.contains_key(&id) { self.repage(|c| { c.active = id; c.places.clear(); }) },
            ClientMsg::SendPage(name, id) => {
                clean_name(&name)?;
                if id.is_some_and(|i| !self.c.scenes.contains_key(&i)) { return Err("없는 페이지입니다".into()); }
                self.repage(|c| place(c, &name, id));
            }

            ClientMsg::RemoveSheet(id) => {
                self.c.sheets.remove(&id);
                self.c.defaults.remove(&id);
                self.broadcast(ServerMsg::SheetRemoved(id));
                // 토큰은 마지막 값을 그대로 들고 연결만 끊는다.
                let linked: Vec<(ItemId, Token)> = self.c.scenes.iter_mut().flat_map(|(k, s)| s.tokens.values_mut().filter(|t| t.sheet == Some(id)).map(|t| { t.sheet = None; (*k, t.clone()) })).collect();
                for (page, t) in linked { self.send_token(page, &t); }
            }
            ClientMsg::SetTracker(t) => {
                if !t.valid() { return Err("전투 순서가 올바르지 않습니다".into()); }
                let old = std::mem::replace(&mut self.c.tracker, t);
                self.send_tracker(false);
                if (old.round, old.turn) != (self.c.tracker.round, self.c.tracker.turn) || old.current().map(|x| &x.name) != self.c.tracker.current().map(|x| &x.name) { self.extensions(ext::Event::Turn); }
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
                if !t.secs.is_finite() || !(0.0..=1.0).contains(&t.volume) || self.c.tracks.iter().any(|x| x.asset == t.asset) { return Err("이미 있는 음원입니다".into()); }
                self.c.tracks.push(t);
                self.broadcast(ServerMsg::Preload(self.effects()));
                self.send_gm();
            }
            ClientMsg::RemoveTrack(h) => {
                self.c.tracks.retain(|t| t.asset != h);
                // 목록에서 뺀 소리는 바로 멎는다.
                self.voices.retain(|v| v.track.asset != h);
                self.send_sound();
                self.send_gm();
            }
            ClientMsg::SetTrack(t) => {
                text_ok(&t.name, 80)?;
                if !(0.0..=1.0).contains(&t.volume) { return Err("음량이 올바르지 않습니다".into()); }
                let Some(old) = self.c.tracks.iter_mut().find(|x| x.asset == t.asset) else { return Ok(()) };
                *old = Track { secs: old.secs, ..t };
                let t = old.clone();
                if let Some(v) = self.voices.iter_mut().find(|v| v.track.asset == t.asset) {
                    // 반복을 끄면 지금 도는 바퀴까지만 난다.
                    (v.base, v.since) = (v.at(), Instant::now());
                    v.track = t;
                    self.send_sound();
                }
                self.send_gm();
            }
            ClientMsg::Sound(h, cmd) => return self.sound(h, cmd),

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
                self.snapshot(if label.trim().is_empty() { "직접 저장" } else { label.trim() }.into(), Some(me.id));
                self.save();
            }
            ClientMsg::Restore(id) => {
                let now = self.c.clone();
                let (old, list) = self.disk.call(move |d| -> Result<_, String> {
                    let s = d.store.as_ref().ok_or("저장 파일이 없는 방입니다")?;
                    let old = s.load_snapshot(id)?;
                    // 되돌린 것을 다시 되돌릴 수 있게 지금 상태를 남긴다.
                    s.snapshot(&now, "되돌리기 직전", false)?;
                    Ok((old, s.snapshots()))
                })??;
                self.snapshots = list;
                self.kept.extend(self.c.assets());
                self.c = old;
                self.c.library.clear();
                self.voices.clear();
                self.find_missing();
                self.system("GM이 이전 시점으로 되돌렸습니다".into());
                self.send_room();
                self.send_all();
                self.forget_history();
            }
            _ => {}
        }
        Ok(())
    }

    /// 새 페이지를 넣고 만든 GM만 옮겨 간다. 안에 든 것의 번호는 새로 매긴다.
    fn add_page(&mut self, me: &Player, mut s: Scene) -> ItemId {
        macro_rules! renumber { ($($f:ident)*) => { $(s.$f = std::mem::take(&mut s.$f).into_values().map(|v| (self.c.new_id(), v)).collect();)* } }
        renumber!(walls lights drawings);
        s.tokens = std::mem::take(&mut s.tokens).into_values().map(|t| { let id = self.c.new_id(); (id, Token { id, ..t }) }).collect();
        let id = self.c.new_id();
        self.repage(|c| { c.scenes.insert(id, s); place(c, &me.name, Some(id)); });
        id
    }

    /// 지금 쓰지 않는 에셋을 메모리에서 내린다. 필요하면 저장소에서 다시 읽는다.
    fn forget_unused(&mut self) {
        let pages: Vec<ItemId> = self.peers.values().map(|p| self.c.page_of(&p.player.name)).collect();
        let now: BTreeSet<AssetHash> = pages.iter().flat_map(|p| self.c.scenes[p].assets()).chain(self.c.props.values().flat_map(|p| p.assets())).collect();
        self.assets.retain(|h, _| now.contains(h) || !self.held.contains(h));
    }
}

/// 모두와 같은 페이지를 보면 따로 적어 두지 않는다. 그래야 다음에 모두가 옮길 때 따라간다.
fn place(c: &mut Campaign, name: &str, id: Option<ItemId>) {
    match id.filter(|i| *i != c.active) { Some(i) => { c.places.insert(name.into(), i); } None => { c.places.remove(name); } }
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
