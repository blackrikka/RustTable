//! 길이 접두 프레임과 에셋 조각 전송.
//!
//! 큰 이미지를 한 덩어리로 보내면 그동안 채팅과 토큰 이동이 멈춘다. 그래서 에셋은 작은 조각으로
//! 나누고, 조각 사이마다 대기 중인 일반 메시지를 먼저 보낸다. 그것만으로는 운영체제와 공유기의
//! 대기열에 조각이 쌓여 뒤따르는 메시지가 늦어지므로, 받은 쪽의 확인을 보며 보내는 양을 [`Pacer`]가 맞춘다.
use crate::{pacer::Pacer, proto::MAX_ASSET};
use bincode::Options;
use rt_core::table::AssetHash;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::{
    collections::{HashMap, VecDeque},
    io,
    sync::{atomic::{AtomicU64, Ordering::Relaxed}, Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    sync::{mpsc, Notify},
    time::timeout,
};

/// 한 번에 모아 쓰는 일반 메시지 수.
const BATCH: usize = 64;
/// 인증 전에 받아 줄 최대 프레임.
pub const MAX_HELLO: usize = 1024;
pub const MAX_FRAME: usize = 32 * 1024 * 1024;
/// 이만큼 한 바이트도 오지 않으면 끊긴 것으로 본다. 핑이 2초마다 오가므로 조용할 까닭이 없다.
/// 클라이언트가 먼저 알아채고 돌아와야 호스트가 퇴장으로 치지 않는다.
pub const CLIENT_IDLE: Duration = Duration::from_secs(8);
pub const HOST_IDLE: Duration = Duration::from_secs(16);
const PING_EVERY: Duration = Duration::from_secs(2);

#[derive(Serialize, Deserialize)]
pub enum Frame<M> {
    Msg(M),
    Chunk { hash: AssetHash, total: u32, #[serde(with = "serde_bytes")] data: Vec<u8> },
    /// 에셋 조각을 이만큼(바이트) 받았다.
    Got(u64),
    /// 보낸 쪽의 시각(마이크로초). 받은 쪽은 방의 일을 기다리지 않고 `Pong`으로 바로 돌려준다.
    Ping(u64),
    Pong(u64),
}

pub type Blob = (AssetHash, Arc<Vec<u8>>);

/// 뒤에 온 메시지 때문에 보낼 까닭이 없어진 메시지를 고른다.
pub trait Outdated {
    /// 이어진 메시지들 안에서 뒤의 것이 앞의 것을 대신하는 열쇠. `None`이면 반드시 보낸다.
    fn replaces(&self) -> Option<u32> { None }
}

fn bad(e: impl ToString) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, e.to_string())
}

fn codec() -> impl Options {
    bincode::DefaultOptions::new().with_limit(MAX_FRAME as u64)
}

/// 큰 프레임은 오래 걸려도 조금씩 오고 있으면 기다린다.
async fn fill(r: &mut (impl AsyncRead + Unpin), buf: &mut [u8], idle: Duration) -> io::Result<()> {
    let mut at = 0;
    while at < buf.len() {
        match timeout(idle, r.read(&mut buf[at..])).await.map_err(|_| io::ErrorKind::TimedOut)?? {
            0 => return Err(io::ErrorKind::UnexpectedEof.into()),
            n => at += n,
        }
    }
    Ok(())
}

/// 도중에 취소하면 프레임 경계를 잃는다. 취소한 뒤에는 그 연결을 더 읽지 않는다.
pub async fn read<M: DeserializeOwned>(r: &mut (impl AsyncRead + Unpin), max: usize, idle: Duration) -> io::Result<Frame<M>> {
    let mut len = [0; 4];
    fill(r, &mut len, idle).await?;
    let len = u32::from_le_bytes(len) as usize;
    if len > max {
        return Err(bad("프레임이 너무 큽니다"));
    }
    let mut buf = vec![0; len];
    fill(r, &mut buf, idle).await?;
    codec().deserialize(&buf).map_err(bad)
}

fn put<M: Serialize>(buf: &mut Vec<u8>, f: &Frame<M>) -> io::Result<()> {
    let at = buf.len();
    buf.extend_from_slice(&[0; 4]);
    codec().serialize_into(&mut *buf, f).map_err(bad)?;
    let len = (buf.len() - at - 4) as u32;
    buf[at..at + 4].copy_from_slice(&len.to_le_bytes());
    Ok(())
}

pub async fn write<M: Serialize>(w: &mut (impl AsyncWrite + Unpin), f: &Frame<M>) -> io::Result<()> {
    let mut buf = vec![];
    put(&mut buf, f)?;
    w.write_all(&buf).await
}

/// 읽는 쪽이 쓰는 쪽에 알리는 것들. 쌓이지 않으므로 상대가 아무리 보내도 커지지 않는다.
#[derive(Default)]
pub struct Signals {
    /// 상대에게 받았다고 알려야 할 바이트.
    owed: AtomicU64,
    /// 상대가 받았다고 알려 온 바이트.
    acked: AtomicU64,
    pong: Mutex<Option<u64>>,
    wake: Notify,
}

impl Signals {
    pub fn received(&self, bytes: usize) { self.owed.fetch_add(bytes as u64, Relaxed); self.wake.notify_one(); }
    pub fn acked(&self, bytes: u64) { self.acked.fetch_add(bytes.min(MAX_ASSET as u64), Relaxed); self.wake.notify_one(); }
    pub fn answer(&self, t: u64) { *self.pong.lock().unwrap() = Some(t); self.wake.notify_one(); }
}

/// 두 채널을 소켓에 쓴다. 일반 메시지 채널이 닫히면 끝난다. `clock`이 있으면 그 시각을 담아 주기적으로 핑을 보낸다.
/// `near`는 GM과 호스트처럼 같은 PC 안의 연결인가이다.
///
/// `resend`에는 아직 다 도착하지 않은 에셋이 남는다. 다시 연결한 뒤 그대로 넘기면 처음부터 다시 보낸다.
pub async fn pump<M: Serialize + Outdated>(
    mut w: impl AsyncWrite + Unpin, msgs: &mut mpsc::Receiver<M>, blobs: &mut mpsc::UnboundedReceiver<Blob>,
    signals: &Signals, clock: Option<Instant>, near: bool, resend: &mut VecDeque<Blob>,
) -> io::Result<()> {
    let mut pacer = if near { Pacer::open(Instant::now()) } else { Pacer::new(Instant::now()) };
    let mut every = tokio::time::interval(PING_EVERY);
    every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    // (`resend` 안의 차례, 보낸 바이트)
    let mut sending: Option<usize> = (!resend.is_empty()).then_some(0);
    let mut buf = vec![];
    // 다 보냈지만 확인을 기다리는 에셋의 크기.
    let mut tail: VecDeque<usize> = VecDeque::new();
    let mut confirmed = 0usize;
    loop {
        buf.clear();
        if let Some(t) = signals.pong.lock().unwrap().take() { put(&mut buf, &Frame::<M>::Pong(t))?; }
        match signals.owed.swap(0, Relaxed) { 0 => {} n => put(&mut buf, &Frame::<M>::Got(n))? }
        if !buf.is_empty() { w.write_all(&buf).await?; }
        let got = (signals.acked.swap(0, Relaxed) as usize).min(pacer.out);
        if got > 0 {
            pacer.acked(got, Instant::now());
            confirmed += got;
            while tail.front().is_some_and(|n| confirmed >= *n) { confirmed -= tail.pop_front().unwrap(); resend.pop_front(); }
        }
        let next = sending.and_then(|at| { let (_, b) = resend.get(tail.len())?; Some(pacer.chunk().min(b.len() - at)) });
        tokio::select! {
            biased;
            _ = signals.wake.notified() => {}
            _ = every.tick(), if clock.is_some() => write(&mut w, &Frame::<M>::Ping(clock.unwrap().elapsed().as_micros() as u64)).await?,
            m = msgs.recv() => {
                let Some(m) = m else { return w.shutdown().await };
                let mut batch = vec![Some(m)];
                while batch.len() < BATCH { let Ok(m) = msgs.try_recv() else { break }; batch.push(Some(m)); }
                thin(&mut batch);
                buf.clear();
                for m in batch.into_iter().flatten() { put(&mut buf, &Frame::Msg(m))?; }
                w.write_all(&buf).await?;
            }
            Some(b) = blobs.recv(), if sending.is_none() => if !b.1.is_empty() { resend.push_back(b); sending = Some(0); },
            _ = std::future::ready(()), if next.is_some_and(|n| pacer.ready(n)) => {
                let (at, n) = (sending.unwrap(), next.unwrap());
                let (hash, bytes) = resend[tail.len()].clone();
                write(&mut w, &Frame::<M>::Chunk { hash, total: bytes.len() as u32, data: bytes[at..at + n].to_vec() }).await?;
                pacer.sent(n, Instant::now());
                sending = Some(at + n);
                if at + n == bytes.len() {
                    tail.push_back(bytes.len());
                    sending = (tail.len() < resend.len()).then_some(0);
                }
            }
        }
    }
}

/// 이어진 이동 메시지에서는 토큰마다 마지막 자리만 남긴다. 다른 메시지를 넘어서까지 합치지는 않는다.
fn thin<M: Outdated>(batch: &mut [Option<M>]) {
    let mut later: Vec<u32> = vec![];
    for m in batch.iter_mut().rev() {
        match m.as_ref().and_then(|m| m.replaces()) {
            Some(k) if later.contains(&k) => *m = None,
            Some(k) => later.push(k),
            None => later.clear(),
        }
    }
}

/// 받은 조각을 모아 해시까지 맞는 에셋만 내놓는다.
#[derive(Default)]
pub struct Assembler {
    parts: HashMap<AssetHash, Vec<u8>>,
}

pub enum Progress {
    Partial(f32),
    Done(Vec<u8>),
}

impl Assembler {
    pub fn push(&mut self, hash: AssetHash, total: u32, data: &[u8]) -> io::Result<Progress> {
        let total = total as usize;
        // 보내는 쪽은 한 번에 하나만 보내므로 동시에 여러 개가 쌓이면 잘못된 상대다.
        if total == 0 || total > MAX_ASSET || data.is_empty() || (self.parts.len() >= 2 && !self.parts.contains_key(&hash)) {
            return Err(bad("잘못된 에셋 조각"));
        }
        let buf = self.parts.entry(hash).or_default();
        if buf.len() + data.len() > total {
            return Err(bad("잘못된 에셋 조각"));
        }
        buf.extend_from_slice(data);
        if buf.len() < total {
            return Ok(Progress::Partial(buf.len() as f32 / total as f32));
        }
        let bytes = self.parts.remove(&hash).unwrap();
        if crate::hash_asset(&bytes) != hash {
            return Err(bad("에셋이 손상되었습니다"));
        }
        Ok(Progress::Done(bytes))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Move(u32, u32);
    impl Outdated for Move { fn replaces(&self) -> Option<u32> { (self.0 > 0).then_some(self.0) } }

    #[test]
    fn only_moves_in_a_row_are_merged() {
        let mut b: Vec<_> = [(1, 1), (2, 2), (1, 3), (0, 4), (1, 5), (1, 6)].map(|(a, b)| Some(Move(a, b))).into();
        thin(&mut b);
        assert_eq!(b.iter().flatten().map(|m| m.1).collect::<Vec<_>>(), [2, 3, 4, 6]);
    }
}
