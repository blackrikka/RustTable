//! 호스트에 붙는 클라이언트. GM 자신도 이 경로로 자기 서버에 접속한다.
use crate::{hash_asset, proof, proto::*, server::ALPN, wire::{self, Assembler, Blob, Frame, Progress, Signals}};
use rt_core::table::AssetHash;
use std::{collections::{HashSet, VecDeque}, sync::{mpsc as std_mpsc, Arc, Mutex}, time::{Duration, Instant}};
use tokio::{io::{AsyncRead, AsyncWrite}, net::TcpStream, sync::mpsc, time::timeout};

const CONNECT_WAIT: Duration = Duration::from_secs(8);
/// 끊긴 뒤 이만큼은 스스로 다시 연결해 본다.
const RETRY_FOR: Duration = Duration::from_secs(90);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route { /** 주소로 바로 */ Plain, /** 초대 코드로 만나 두 PC가 바로 */ Direct, /** 공개 중계 서버를 거쳐 */ Relay }

pub enum Event {
    Msg(ServerMsg),
    AssetProgress(AssetHash, f32),
    Asset(AssetHash, Vec<u8>),
    /// 한 번 오간 시간. 방의 일이나 에셋 전송을 기다린 시간은 들어 있지 않다.
    Latency(Duration, Route),
    /// 연결이 끊겨 다시 연결하고 있다. 연결되면 `Welcome`이 다시 온다.
    Lost,
    /// 연결이 끝났다. 이 뒤로는 이벤트가 없다.
    Closed(String),
}

#[derive(Clone, Debug)]
pub struct Login {
    /// `주소`, `주소:포트`, 또는 초대 코드
    pub addr: String,
    pub name: String,
    pub password: String,
    pub gm_key: Option<String>,
}

type Wanted = Arc<Mutex<HashSet<AssetHash>>>;

pub struct Client {
    msgs: mpsc::Sender<ClientMsg>,
    blobs: mpsc::UnboundedSender<Blob>,
    pub events: std_mpsc::Receiver<Event>,
    /// 달라고 했지만 아직 오지 않은 에셋. 다시 연결하면 다시 부탁한다.
    wanted: Wanted,
    rt: Option<tokio::runtime::Runtime>,
}

impl Client {
    /// 바로 돌아오고, 결과는 `events`로 온다. `wake`는 이벤트가 생길 때마다 불린다.
    pub fn connect(login: Login, wake: impl Fn() + Send + Sync + 'static) -> Result<Client, String> {
        let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().map_err(|e| e.to_string())?;
        let (msgs, msgs_rx) = mpsc::channel(1024);
        let (blobs, blobs_rx) = mpsc::unbounded_channel();
        let (tx, events) = std_mpsc::channel();
        let wanted = Wanted::default();
        let mut s = Session { login, msgs: msgs_rx, blobs: blobs_rx, resend: VecDeque::new(), wanted: wanted.clone(), ticket: None };
        rt.spawn(async move {
            let emit = |e| { let _ = tx.send(e); wake(); };
            emit(Event::Closed(s.keep(&emit).await));
        });
        Ok(Client { msgs, blobs, events, wanted, rt: Some(rt) })
    }

    pub fn send(&self, m: ClientMsg) {
        if let ClientMsg::WantAsset(h) = m { self.wanted.lock().unwrap().insert(h); }
        let _ = self.msgs.try_send(m);
    }

    /// 에셋을 올리고 해시를 돌려준다. GM만 쓸 수 있다.
    pub fn upload(&self, bytes: Arc<Vec<u8>>) -> AssetHash {
        let h = hash_asset(&bytes);
        let _ = self.blobs.send((h, bytes));
        h
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        if let Some(rt) = self.rt.take() { rt.shutdown_background(); }
    }
}

const LINK: &str = "rusttable://join/";
const LAN: &str = "LAN-";
/// 초대 코드를 담은 링크. 참가 칸에 그대로 붙여 넣을 수 있다.
pub fn link(code: &str) -> String { format!("{LINK}{code}") }
/// 같은 공유기 안에서 쓰는 코드. 화면에 주소를 그대로 드러내지 않는다.
pub fn lan_code(ip: std::net::Ipv4Addr, port: u16) -> String { format!("{LAN}{:08X}-{port:04X}", u32::from(ip)) }
/// 링크와 코드를 접속할 주소로 푼다. 주소는 그대로 둔다.
pub fn address(s: &str) -> String {
    let s = s.trim();
    let s = s.strip_prefix(LINK).unwrap_or(s).trim_end_matches('/');
    let lan = || { let (a, p) = s.strip_prefix(LAN)?.split_once('-')?; Some(format!("{}:{}", std::net::Ipv4Addr::from(u32::from_str_radix(a, 16).ok()?), u16::from_str_radix(p, 16).ok()?)) };
    lan().unwrap_or_else(|| s.into())
}

/// 포트를 생략하면 기본 포트를 붙인다.
pub fn with_port(addr: &str) -> String {
    let a = addr.trim();
    if a.parse::<std::net::Ipv6Addr>().is_ok() {
        format!("[{a}]:{DEFAULT_PORT}")
    } else if a.ends_with(']') || !a.contains(':') {
        format!("{a}:{DEFAULT_PORT}")
    } else {
        a.to_string()
    }
}

/// 초대 코드로 접속한 동안 살아 있어야 하는 것들. 직접 접속에서는 비어 있다.
type KeepAlive = Option<(iroh::Endpoint, iroh::endpoint::Connection)>;
type Streams = (Box<dyn AsyncRead + Send + Unpin>, Box<dyn AsyncWrite + Send + Unpin>, KeepAlive);

async fn open(addr: &str) -> Result<Streams, String> {
    let addr = &address(addr);
    if let Ok(id) = addr.parse::<iroh::EndpointId>() {
        const FAIL: &str = "초대 코드로 접속할 수 없습니다. 방이 열려 있는지, 코드가 맞는지 확인하세요.";
        let ep = iroh::Endpoint::bind(iroh::endpoint::presets::N0).await.map_err(|e| format!("초대 접속을 준비할 수 없습니다: {e}"))?;
        let conn = timeout(Duration::from_secs(25), ep.connect(id, ALPN)).await.map_err(|_| FAIL)?.map_err(|_| FAIL)?;
        let (w, r) = timeout(CONNECT_WAIT, conn.accept_bi()).await.map_err(|_| FAIL)?.map_err(|_| FAIL)?;
        return Ok((Box::new(r), Box::new(w), Some((ep, conn))));
    }
    let addr = with_port(addr);
    let s = timeout(CONNECT_WAIT, TcpStream::connect(&addr)).await
        .map_err(|_| "응답이 없습니다. 초대 코드가 맞는지, 방화벽이 막고 있지 않은지 확인하세요.".to_string())?
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::ConnectionRefused => "그 자리에 열린 방이 없습니다. 방이 열려 있는지 확인하세요.".to_string(),
            _ => format!("접속할 수 없습니다: {e}"),
        })?;
    let _ = s.set_nodelay(true);
    let (r, w) = s.into_split();
    Ok((Box::new(r), Box::new(w), None))
}

/// 방에 들어간 뒤에도 연결이 바뀔 수 있으므로, 연결마다 새로 만들지 않는 것들을 모아 둔다.
struct Session {
    login: Login,
    msgs: mpsc::Receiver<ClientMsg>,
    blobs: mpsc::UnboundedReceiver<Blob>,
    /// 다 도착했다는 확인을 받지 못한 업로드.
    resend: VecDeque<Blob>,
    wanted: Wanted,
    /// 방에 들어간 적이 있으면 그때 받은 표.
    ticket: Option<Ticket>,
}

/// 다시 해 볼 만한 끊김과, 호스트가 거절해 그만둘 일.
enum End { Lost(String), Refused(String) }

impl Session {
    /// 끊기면 다시 연결한다. 더 해 볼 수 없을 때의 까닭을 돌려준다.
    async fn keep(&mut self, emit: &(impl Fn(Event) + Sync)) -> String {
        let (mut since, mut wait) = (None, Duration::ZERO);
        loop {
            let mut joined = false;
            let began = Instant::now();
            let why = match self.once(&mut joined, emit).await { End::Refused(why) => return why, End::Lost(why) => why };
            // 한 번도 들어가지 못했으면 주소나 방이 잘못된 것이므로 바로 알린다.
            if self.ticket.is_none() { return why; }
            // 이번에 들어갔다가 다시 끊겼으면 처음부터 센다. 들어가자마자 끊기기를 되풀이하면 언젠가 그만둔다.
            if joined { emit(Event::Lost); }
            if since.is_none() || (joined && began.elapsed() > Duration::from_secs(10)) { (since, wait) = (Some(Instant::now()), Duration::from_millis(300)); }
            if since.is_some_and(|s: Instant| s.elapsed() > RETRY_FOR) { return "호스트와 연결이 끊어져 다시 연결하지 못했습니다.".into(); }
            tokio::time::sleep(wait).await;
            wait = (wait * 2).min(Duration::from_secs(5));
        }
    }

    async fn once(&mut self, joined: &mut bool, emit: &(impl Fn(Event) + Sync)) -> End {
        const LOST: &str = "호스트와 연결이 끊어졌습니다.";
        let (mut r, mut w, alive) = match open(&self.login.addr).await { Ok(x) => x, Err(e) => return End::Lost(e) };
        let first = timeout(CONNECT_WAIT, wire::read::<ServerMsg>(&mut r, wire::MAX_HELLO, wire::CLIENT_IDLE)).await;
        let Ok(Ok(Frame::Msg(ServerMsg::Challenge { version, nonce }))) = first else {
            return End::Lost("이 주소는 RustTable 방이 아닙니다.".into());
        };
        if version != VERSION {
            return End::Refused("프로그램 버전이 호스트와 다릅니다. 같은 버전으로 맞춰 주세요.".into());
        }
        let l = &self.login;
        let hello = ClientMsg::Hello { version: VERSION, name: l.name.clone(), password: proof(&l.password, &nonce), gm: l.gm_key.as_ref().map(|k| proof(k, &nonce)), ticket: self.ticket };
        if wire::write(&mut w, &Frame::Msg(hello)).await.is_err() { return End::Lost(LOST.into()); }
        if self.ticket.is_some() {
            let wanted = self.wanted.lock().unwrap().clone();
            for h in wanted { if wire::write(&mut w, &Frame::Msg(ClientMsg::WantAsset(h))).await.is_err() { return End::Lost(LOST.into()); } }
        }

        let start = Instant::now();
        let signals = Signals::default();
        let writer = wire::pump(w, &mut self.msgs, &mut self.blobs, &signals, Some(start), self.login.gm_key.is_some(), &mut self.resend);
        let reader = listen(&mut r, &signals, start, alive.as_ref().map(|a| &a.1), &self.wanted, |t| (self.ticket, *joined) = (Some(t), true), emit);
        tokio::select! { e = reader => e, _ = writer => End::Lost(LOST.into()) }
    }
}

async fn listen(
    r: &mut (impl AsyncRead + Unpin), signals: &Signals, start: Instant, conn: Option<&iroh::endpoint::Connection>,
    wanted: &Wanted, mut joined: impl FnMut(Ticket), emit: &(impl Fn(Event) + Sync),
) -> End {
    let mut assembler = Assembler::default();
    let mut shown = 0.0;
    loop {
        match wire::read::<ServerMsg>(r, wire::MAX_FRAME, wire::CLIENT_IDLE).await {
            Ok(Frame::Msg(ServerMsg::Reject(why))) => return End::Refused(why),
            Ok(Frame::Pong(t)) => {
                let route = match conn { None => Route::Plain, Some(c) if c.paths().iter().any(|p| p.is_selected() && p.is_relay()) => Route::Relay, _ => Route::Direct };
                emit(Event::Latency(start.elapsed().saturating_sub(Duration::from_micros(t)), route));
            }
            Ok(Frame::Ping(t)) => signals.answer(t),
            Ok(Frame::Got(n)) => signals.acked(n),
            Ok(Frame::Msg(m)) => {
                if let ServerMsg::Welcome { ticket: t, .. } = &m { joined(*t); }
                emit(Event::Msg(m));
            }
            Ok(Frame::Chunk { hash, total, data }) => {
                signals.received(data.len());
                match assembler.push(hash, total, &data) {
                    // 조각마다 화면을 다시 그리지 않게 눈에 띄게 늘었을 때만 알린다.
                    Ok(Progress::Partial(p)) => if p < shown || p - shown > 0.02 { shown = p; emit(Event::AssetProgress(hash, p)); },
                    Ok(Progress::Done(b)) => { shown = 0.0; wanted.lock().unwrap().remove(&hash); emit(Event::Asset(hash, b)); }
                    Err(e) => return End::Refused(e.to_string()),
                }
            }
            Err(_) => return End::Lost("호스트와 연결이 끊어졌습니다.".into()),
        }
    }
}
