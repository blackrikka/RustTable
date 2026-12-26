//! 저장 파일과 공용 저장소를 다루는 전용 스레드.
//!
//! 디스크는 가끔 오래 걸린다. 큰 파일을 쓰거나, 다른 창이 저장소를 쓰고 있거나, 디스크가 잠에서 깨는 때다.
//! 그동안 채팅과 토큰 이동이 멈추지 않도록 방은 일을 맡기기만 하고, 끝나면 이벤트로 듣는다.
use crate::{library::Library, store::Store};
use rt_core::{campaign::Campaign, table::AssetHash};
use std::{collections::BTreeSet, sync::mpsc};

pub struct Files { pub store: Option<Store>, pub library: Library }

type Job = Box<dyn FnOnce(&mut Files) + Send>;

/// 맡긴 순서대로 한다. 버려도 맡긴 일은 끝까지 한다.
pub struct Disk { jobs: Option<mpsc::Sender<Job>>, thread: Option<std::thread::JoinHandle<()>> }

impl Disk {
    pub fn new(mut f: Files) -> Disk {
        let (jobs, rx) = mpsc::channel::<Job>();
        let thread = std::thread::spawn(move || for job in rx { job(&mut f); });
        Disk { jobs: Some(jobs), thread: Some(thread) }
    }
    pub fn post(&self, f: impl FnOnce(&mut Files) + Send + 'static) { if let Some(j) = &self.jobs { let _ = j.send(Box::new(f)); } }
    /// 맡긴 일을 마치고 파일을 놓을 때까지 기다린다.
    pub fn close(&mut self) { self.jobs = None; if let Some(t) = self.thread.take() { let _ = t.join(); } }
    /// 끝날 때까지 기다린다. 방 전체가 바뀌는 드문 일에만 쓴다.
    pub fn call<T: Send + 'static>(&self, f: impl FnOnce(&mut Files) -> T + Send + 'static) -> Result<T, String> {
        let (tx, rx) = mpsc::channel();
        self.post(move |d| { let _ = tx.send(f(d)); });
        rx.recv().map_err(|_| "저장 작업이 멈췄습니다. 방을 다시 열어 주세요.".into())
    }
}

impl Files {
    /// 세션 파일에 든 에셋과 옛 라이브러리를 공용 저장소로 옮기고, 되돌릴 시점들까지 쓰는 에셋을 돌려준다.
    /// 옮기지 못한 것이 있으면 파일에 든 것을 지우지 않는다. `shared`는 저장소가 디스크에 있는가이다.
    pub fn adopt(&mut self, c: &mut Campaign, shared: bool) -> Result<BTreeSet<AssetHash>, String> {
        let Some(s) = &self.store else { return Ok(BTreeSet::new()) };
        let kept = s.used(c)?;
        for h in &kept { if !self.library.has(h) { if let Some(b) = s.asset(h).filter(|b| crate::hash_asset(b) == *h) { self.library.put_blob(h, &b)?; } } }
        if !c.library.is_empty() || !c.tracks.is_empty() {
            if !self.library.import(c, |h| s.asset(h))?.is_empty() { return Ok(kept); }
            c.library.clear();
        }
        let library = &self.library;
        s.collect_garbage(c, |h| !shared || library.has(h))?;
        Ok(kept)
    }

    pub fn asset(&self, h: &AssetHash) -> Option<Vec<u8>> { self.library.blob(h).or_else(|| self.store.as_ref()?.asset(h)) }
}
