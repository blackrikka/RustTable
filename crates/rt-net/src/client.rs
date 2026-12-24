//! 호스트에 붙는 클라이언트. GM 자신도 이 경로로 자기 서버에 접속한다.
use crate::{hash_asset, proof, proto::*, server::{ALPN, IDLE_WAIT}, wire::{self, Assembler, Blob, Frame, Progress}};
use rt_core::table::AssetHash;
use std::{sync::{mpsc as std_mpsc, Arc}, time::{Duration, Instant}};
use tokio::{io::{AsyncRead, AsyncWrite}, net::TcpStream, sync::mpsc, time::timeout};

const CONNECT_WAIT: Duration = Duration::from_secs(8);
const PING_EVERY: Duration = Duration::from_secs(5);

pub enum Event {
    Msg(ServerMsg),
    AssetProgress(AssetHash, f32),
    Asset(AssetHash, Vec<u8>),
    Latency(Duration),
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

pub struct Client {
    msgs: mpsc::Sender<ClientMsg>,
    blobs: mpsc::UnboundedSender<Blob>,
    pub events: std_mpsc::Receiver<Event>,
    rt: Option<tokio::runtime::Runtime>,
}

impl Client {
    /// 바로 돌아오고, 결과는 `events`로 온다. `wake`는 이벤트가 생길 때마다 불린다.
    pub fn connect(login: Login, wake: impl Fn() + Send + Sync + 'static) -> Result<Client, String> {
        let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build().map_err(|e| e.to_string())?;
        let (msgs, msgs_rx) = mpsc::channel(1024);
        let (blobs, blobs_rx) = mpsc::unbounded_channel();
        let (tx, events) = std_mpsc::channel();
        let ping = msgs.clone();
        rt.spawn(async move {
            let emit = |e| { let _ = tx.send(e); wake(); };
            let why = session(login, msgs_rx, blobs_rx, ping, &emit).await.unwrap_or_else(|e| e);
            emit(Event::Closed(why));
        });
        Ok(Client { msgs, blobs, events, rt: Some(rt) })
    }

    pub fn send(&self, m: ClientMsg) {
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
    if let Ok(id) = addr.trim().parse::<iroh::EndpointId>() {
        const FAIL: &str = "초대 코드로 접속할 수 없습니다. 방이 열려 있는지, 코드가 맞는지 확인하세요.";
        let ep = iroh::Endpoint::bind(iroh::endpoint::presets::N0).await.map_err(|e| format!("초대 접속을 준비할 수 없습니다: {e}"))?;
        let conn = timeout(Duration::from_secs(25), ep.connect(id, ALPN)).await.map_err(|_| FAIL)?.map_err(|_| FAIL)?;
        let (w, r) = timeout(CONNECT_WAIT, conn.accept_bi()).await.map_err(|_| FAIL)?.map_err(|_| FAIL)?;
        return Ok((Box::new(r), Box::new(w), Some((ep, conn))));
    }
    let addr = with_port(addr);
    let s = timeout(CONNECT_WAIT, TcpStream::connect(&addr)).await
        .map_err(|_| format!("{addr}에서 응답이 없습니다. 주소와 방화벽, 포트포워딩을 확인하세요."))?
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::ConnectionRefused => format!("{addr}에 열린 방이 없습니다."),
            _ => format!("{addr}에 접속할 수 없습니다: {e}"),
        })?;
    let _ = s.set_nodelay(true);
    let (r, w) = s.into_split();
    Ok((Box::new(r), Box::new(w), None))
}

async fn session(
    login: Login, msgs_rx: mpsc::Receiver<ClientMsg>, blobs_rx: mpsc::UnboundedReceiver<Blob>,
    ping: mpsc::Sender<ClientMsg>, emit: &(impl Fn(Event) + Sync),
) -> Result<String, String> {
    const LOST: &str = "호스트와 연결이 끊어졌습니다.";
    let (mut r, mut w, _alive) = open(&login.addr).await?;
    let first = timeout(CONNECT_WAIT, wire::read::<ServerMsg>(&mut r, wire::MAX_HELLO)).await;
    let Ok(Ok(Frame::Msg(ServerMsg::Challenge { version, nonce }))) = first else {
        return Err("이 주소는 RustTable 방이 아닙니다.".into());
    };
    if version != VERSION {
        return Err("프로그램 버전이 호스트와 다릅니다. 같은 버전으로 맞춰 주세요.".into());
    }
    let hello = ClientMsg::Hello { version: VERSION, name: login.name, password: proof(&login.password, &nonce), gm: login.gm_key.map(|k| proof(&k, &nonce)) };
    wire::write(&mut w, &Frame::Msg(hello)).await.map_err(|_| LOST)?;

    let start = Instant::now();
    let mut writer = tokio::spawn(wire::pump(w, msgs_rx, blobs_rx));
    tokio::spawn(async move {
        let mut every = tokio::time::interval(PING_EVERY);
        loop {
            every.tick().await;
            if ping.send(ClientMsg::Heartbeat(start.elapsed().as_micros() as u64)).await.is_err() { break }
        }
    });
    let mut assembler = Assembler::default();
    loop {
        // read는 중간에 취소하면 프레임 경계를 잃으므로, 취소되는 경우 바로 끝낸다.
        let frame = tokio::select! {
            f = timeout(IDLE_WAIT, wire::read::<ServerMsg>(&mut r, wire::MAX_FRAME)) => f,
            _ = &mut writer => return Err(LOST.into()),
        };
        match frame {
            Ok(Ok(Frame::Msg(ServerMsg::Reject(why)))) => return Err(why),
            Ok(Ok(Frame::Msg(ServerMsg::Heartbeat(t)))) => emit(Event::Latency(start.elapsed().saturating_sub(Duration::from_micros(t)))),
            Ok(Ok(Frame::Msg(m))) => emit(Event::Msg(m)),
            Ok(Ok(Frame::Chunk { hash, total, data })) => match assembler.push(hash, total, &data) {
                Ok(Progress::Partial(p)) => emit(Event::AssetProgress(hash, p)),
                Ok(Progress::Done(b)) => emit(Event::Asset(hash, b)),
                Err(e) => return Err(e.to_string()),
            },
            _ => return Err(LOST.into()),
        }
    }
}
