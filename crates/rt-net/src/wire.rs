//! 길이 접두 프레임과 에셋 조각 전송.
//!
//! 큰 이미지를 한 덩어리로 보내면 그동안 채팅과 토큰 이동이 멈춘다. 그래서 에셋은
//! 작은 조각으로 나누고, 조각 사이마다 대기 중인 일반 메시지를 먼저 보낸다.
use crate::proto::MAX_ASSET;
use bincode::Options;
use rt_core::table::AssetHash;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::{collections::HashMap, io, sync::Arc};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    sync::mpsc,
};

const CHUNK: usize = 32 * 1024;
/// 인증 전에 받아 줄 최대 프레임.
pub const MAX_HELLO: usize = 1024;
pub const MAX_FRAME: usize = 32 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
pub enum Frame<M> {
    Msg(M),
    Chunk { hash: AssetHash, total: u32, #[serde(with = "serde_bytes")] data: Vec<u8> },
}

pub type Blob = (AssetHash, Arc<Vec<u8>>);

fn bad(e: impl ToString) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, e.to_string())
}

fn codec() -> impl Options {
    bincode::DefaultOptions::new().with_limit(MAX_FRAME as u64)
}

pub async fn read<M: DeserializeOwned>(r: &mut (impl AsyncRead + Unpin), max: usize) -> io::Result<Frame<M>> {
    let len = r.read_u32_le().await? as usize;
    if len > max {
        return Err(bad("프레임이 너무 큽니다"));
    }
    let mut buf = vec![0; len];
    r.read_exact(&mut buf).await?;
    codec().deserialize(&buf).map_err(bad)
}

pub async fn write<M: Serialize>(w: &mut (impl AsyncWrite + Unpin), f: &Frame<M>) -> io::Result<()> {
    let body = codec().serialize(f).map_err(bad)?;
    let mut buf = Vec::with_capacity(body.len() + 4);
    buf.extend_from_slice(&(body.len() as u32).to_le_bytes());
    buf.extend_from_slice(&body);
    w.write_all(&buf).await
}

/// 두 채널을 소켓에 쓴다. 일반 메시지 채널이 닫히면 끝난다.
pub async fn pump<M: Serialize>(
    mut w: impl AsyncWrite + Unpin,
    mut msgs: mpsc::Receiver<M>,
    mut blobs: mpsc::UnboundedReceiver<Blob>,
) -> io::Result<()> {
    let mut sending: Option<(Blob, usize)> = None;
    loop {
        tokio::select! {
            biased;
            m = msgs.recv() => match m {
                Some(m) => write(&mut w, &Frame::Msg(m)).await?,
                None => return w.shutdown().await,
            },
            Some(b) = blobs.recv(), if sending.is_none() => sending = Some((b, 0)),
            _ = std::future::ready(()), if sending.is_some() => {
                let ((hash, bytes), at) = sending.take().unwrap();
                let end = (at + CHUNK).min(bytes.len());
                let f = Frame::<M>::Chunk { hash, total: bytes.len() as u32, data: bytes[at..end].to_vec() };
                write(&mut w, &f).await?;
                if end < bytes.len() {
                    sending = Some(((hash, bytes), end));
                }
            }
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
