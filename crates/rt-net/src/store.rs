//! 캠페인 저장 파일(`.rtable`). 상태는 JSON 한 덩어리로, 이미지와 소리는 따로 담은 SQLite 파일이다.
use crate::proto::{ChatEntry, SnapshotInfo};
use rt_core::{campaign::Campaign, table::AssetHash};
use rusqlite::{params, Connection, OptionalExtension};
use std::{collections::BTreeSet, path::Path, time::{SystemTime, UNIX_EPOCH}};

const FORMAT: i64 = 2;
/// 자동 스냅샷을 몇 개까지 남길지. 직접 만든 스냅샷은 지우지 않는다.
const KEEP_AUTO: i64 = 24;
pub const AUTO_LABEL: &str = "자동";

pub struct Store { db: Connection }

fn err(e: rusqlite::Error) -> String {
    match e.sqlite_error_code() {
        Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked) => "이 캠페인은 이미 다른 창에서 열려 있습니다.".into(),
        Some(rusqlite::ErrorCode::NotADatabase) => "RustTable 캠페인 파일이 아닙니다.".into(),
        Some(rusqlite::ErrorCode::DiskFull) => "디스크 공간이 부족해 저장하지 못했습니다.".into(),
        _ => format!("캠페인 파일 오류: {e}"),
    }
}

impl Store {
    /// 파일이 없으면 만든다. 이미 저장된 캠페인이 있으면 함께 돌려준다.
    pub fn open(path: &Path) -> Result<(Store, Option<(Campaign, Vec<ChatEntry>)>), String> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("폴더를 만들 수 없습니다: {e}"))?;
        }
        let db = Connection::open(path).map_err(err)?;
        // 두 창이 같은 파일을 열어 서로 덮어쓰는 일을 막는다.
        db.execute_batch(
            "PRAGMA locking_mode=EXCLUSIVE; PRAGMA journal_mode=DELETE; PRAGMA synchronous=FULL; BEGIN EXCLUSIVE;
             CREATE TABLE IF NOT EXISTS meta(k TEXT PRIMARY KEY, v);
             CREATE TABLE IF NOT EXISTS assets(hash BLOB PRIMARY KEY, data BLOB NOT NULL);
             CREATE TABLE IF NOT EXISTS snapshots(id INTEGER PRIMARY KEY AUTOINCREMENT, time INTEGER NOT NULL, label TEXT NOT NULL, auto INTEGER NOT NULL, state TEXT NOT NULL);
             COMMIT;").map_err(err)?;
        let s = Store { db };
        match s.meta::<i64>("format")? {
            Some(f) if f > FORMAT => return Err("더 새로운 버전의 RustTable에서 저장한 캠페인입니다. 프로그램을 업데이트해 주세요.".into()),
            // 옛 버전이 열어 새로 생긴 값을 지우지 않게 번호를 올려 둔다.
            Some(f) if f < FORMAT => s.set_meta("format", FORMAT)?,
            Some(_) => {}
            None => s.set_meta("format", FORMAT)?,
        }
        let Some(state) = s.meta::<String>("state")? else { return Ok((s, None)) };
        let campaign = parse(&state)?;
        let log = s.meta::<String>("log")?.and_then(|l| serde_json::from_str(&l).ok()).unwrap_or_default();
        s.collect_garbage(&campaign)?;
        Ok((s, Some((campaign, log))))
    }

    fn meta<T: rusqlite::types::FromSql>(&self, k: &str) -> Result<Option<T>, String> {
        self.db.query_row("SELECT v FROM meta WHERE k=?1", [k], |r| r.get(0)).optional().map_err(err)
    }
    fn set_meta(&self, k: &str, v: impl rusqlite::ToSql) -> Result<(), String> {
        self.db.execute("INSERT INTO meta VALUES(?1,?2) ON CONFLICT(k) DO UPDATE SET v=?2", params![k, v]).map(drop).map_err(err)
    }

    pub fn save(&mut self, c: &Campaign, log: &[ChatEntry]) -> Result<(), String> {
        let state = serde_json::to_string(c).map_err(|e| e.to_string())?;
        let log = serde_json::to_string(log).map_err(|e| e.to_string())?;
        // 상태와 채팅이 서로 다른 시점으로 남지 않게 한 번에 쓴다.
        self.db.execute_batch("BEGIN").map_err(err)?;
        let r = self.set_meta("state", state).and_then(|_| self.set_meta("log", log)).and_then(|_| self.db.execute_batch("COMMIT").map_err(err));
        if r.is_err() { let _ = self.db.execute_batch("ROLLBACK"); }
        r
    }

    pub fn put_asset(&self, h: &AssetHash, data: &[u8]) -> Result<(), String> {
        self.db.execute("INSERT OR IGNORE INTO assets VALUES(?1,?2)", params![&h[..], data]).map(drop).map_err(err)
    }
    pub fn asset(&self, h: &AssetHash) -> Option<Vec<u8>> {
        self.db.query_row("SELECT data FROM assets WHERE hash=?1", [&h[..]], |r| r.get(0)).optional().ok().flatten()
    }

    pub fn snapshots(&self) -> Vec<SnapshotInfo> {
        let list = |db: &Connection| -> rusqlite::Result<Vec<SnapshotInfo>> {
            let mut q = db.prepare("SELECT id,time,label FROM snapshots ORDER BY id DESC")?;
            let v = q.query_map([], |r| Ok(SnapshotInfo { id: r.get(0)?, time: r.get(1)?, label: r.get(2)? }))?.collect();
            v
        };
        list(&self.db).unwrap_or_default()
    }

    pub fn snapshot(&self, c: &Campaign, label: &str, auto: bool) -> Result<(), String> {
        let state = serde_json::to_string(c).map_err(|e| e.to_string())?;
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
        self.db.execute("INSERT INTO snapshots(time,label,auto,state) VALUES(?1,?2,?3,?4)", params![now, label, auto, state]).map_err(err)?;
        self.db.execute("DELETE FROM snapshots WHERE auto=1 AND id NOT IN (SELECT id FROM snapshots WHERE auto=1 ORDER BY id DESC LIMIT ?1)", [KEEP_AUTO]).map(drop).map_err(err)
    }

    pub fn load_snapshot(&self, id: i64) -> Result<Campaign, String> {
        let s: Option<String> = self.db.query_row("SELECT state FROM snapshots WHERE id=?1", [id], |r| r.get(0)).optional().map_err(err)?;
        parse(&s.ok_or("이 스냅샷은 더 이상 없습니다")?)
    }

    /// 현재 상태와 모든 스냅샷 어디서도 쓰지 않는 에셋을 지운다.
    fn collect_garbage(&self, c: &Campaign) -> Result<(), String> {
        let mut used: BTreeSet<AssetHash> = c.assets();
        for s in self.snapshots() {
            // 읽지 못하는 스냅샷이 하나라도 있으면 무엇이 쓰이는지 알 수 없으므로 지우지 않는다.
            match self.load_snapshot(s.id) { Ok(c) => used.extend(c.assets()), Err(_) => return Ok(()) }
        }
        let mut q = self.db.prepare("SELECT hash FROM assets").map_err(err)?;
        let all: Vec<Vec<u8>> = q.query_map([], |r| r.get(0)).map_err(err)?.filter_map(|r| r.ok()).collect();
        for h in all.iter().filter(|h| !<&AssetHash>::try_from(&h[..]).is_ok_and(|h| used.contains(h))) {
            self.db.execute("DELETE FROM assets WHERE hash=?1", [&h[..]]).map_err(err)?;
        }
        Ok(())
    }
}

fn parse(s: &str) -> Result<Campaign, String> {
    serde_json::from_str::<Campaign>(s).map(Campaign::repair).map_err(|e| format!("캠페인 내용을 읽을 수 없습니다: {e}"))
}
