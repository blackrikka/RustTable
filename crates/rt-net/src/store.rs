//! 캠페인 저장 파일(`.rtable`). 상태는 JSON 한 덩어리로, 이미지와 소리는 따로 담은 SQLite 파일이다.
use crate::proto::{ChatEntry, SnapshotInfo};
use rt_core::{campaign::Campaign, table::{valid_pos, AssetHash}};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use std::{collections::{BTreeSet, HashSet}, path::{Path, PathBuf}, time::{Duration, SystemTime, UNIX_EPOCH}};

pub const FORMAT: i64 = 4;
/// 자동 스냅샷을 몇 개까지 남길지. 직접 만든 스냅샷은 지우지 않는다.
const KEEP_AUTO: i64 = 24;
/// 다른 창이 열고 있는 파일인지 알아보는 데 쓰는 시간.
const LOCK_WAIT: Duration = Duration::from_millis(500);
pub const AUTO_LABEL: &str = "자동";

pub struct Store { db: Connection }

pub(crate) fn err(e: rusqlite::Error) -> String {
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
        // 옛 형식이면 고치기 전에 파일을 통째로 복사해 둔다. 복사하지 못하면 열지 않는다.
        if path.exists() {
            let old = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).and_then(|db| { db.busy_timeout(LOCK_WAIT)?; db.query_row("SELECT v FROM meta WHERE k='format'", [], |r| r.get::<_, i64>(0)) }).ok();
            if let Some(f) = old.filter(|f| *f < FORMAT) {
                let to = backup_path(path, f);
                if !to.exists() {
                    let tmp = to.with_extension("tmp");
                    std::fs::copy(path, &tmp).and_then(|_| std::fs::rename(&tmp, &to)).map_err(|e| { let _ = std::fs::remove_file(&tmp); format!("새 형식으로 옮기기 전에 백업을 만들지 못했습니다: {e}") })?;
                }
            }
        }
        let db = Connection::open(path).map_err(err)?;
        db.busy_timeout(LOCK_WAIT).map_err(err)?;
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
        let campaign = Campaign::from_json(&state)?;
        let log = s.meta::<String>("log")?.and_then(|l| serde_json::from_str(&l).ok()).unwrap_or_default();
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

    pub fn assets(&self) -> Result<HashSet<AssetHash>, String> { Ok(hashes(&self.db, "assets")?.into_iter().collect()) }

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
        Campaign::from_json(&s.ok_or("이 스냅샷은 더 이상 없습니다")?)
    }

    /// 현재 상태와 모든 스냅샷에서 쓰는 에셋.
    pub fn used(&self, c: &Campaign) -> Result<BTreeSet<AssetHash>, String> {
        let mut used = c.assets();
        for s in self.snapshots() { used.extend(self.load_snapshot(s.id)?.assets()); }
        Ok(used)
    }

    /// 어디서도 쓰지 않고, 공용 저장소에도 있는 에셋만 이 파일에서 지운다.
    pub fn collect_garbage(&self, c: &Campaign, elsewhere: impl Fn(&AssetHash) -> bool) -> Result<(), String> {
        // 읽지 못하는 스냅샷이 하나라도 있으면 무엇이 쓰이는지 알 수 없으므로 지우지 않는다.
        let Ok(used) = self.used(c) else { return Ok(()) };
        for h in hashes(&self.db, "assets")?.iter().filter(|h| !used.contains(*h) && elsewhere(h)) { self.db.execute("DELETE FROM assets WHERE hash=?1", [&h[..]]).map_err(err)?; }
        Ok(())
    }

    /// 상태, 채팅, 되돌릴 시점을 새 파일 하나로 내보낸다. `asset`이 있으면 쓰이는 에셋도 담는다.
    /// 다 쓴 뒤에 이름을 바꾸므로 도중에 실패해도 반쯤 쓴 파일이 남지 않는다.
    pub fn export(&self, c: &Campaign, log: &[ChatEntry], path: &Path, asset: Option<&dyn Fn(&AssetHash) -> Option<Vec<u8>>>) -> Result<Vec<AssetHash>, String> {
        let snaps: Vec<_> = self.snapshots().into_iter().rev().filter_map(|s| Some((s.time, s.label, self.load_snapshot(s.id).ok()?))).collect();
        export(c, log, snaps, path, asset)
    }
}

type Snap = (i64, String, Campaign);
pub fn export(c: &Campaign, log: &[ChatEntry], snaps: Vec<Snap>, path: &Path, asset: Option<&dyn Fn(&AssetHash) -> Option<Vec<u8>>>) -> Result<Vec<AssetHash>, String> {
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    let _ = std::fs::remove_file(&tmp);
    let write = || -> Result<Vec<AssetHash>, String> {
        let (mut s, _) = Store::open(&tmp)?;
        let mut used = c.assets();
        s.db.execute_batch("BEGIN").map_err(err)?;
        for (time, label, old) in snaps {
            used.extend(old.assets());
            let state = serde_json::to_string(&old).map_err(|e| e.to_string())?;
            s.db.execute("INSERT INTO snapshots(time,label,auto,state) VALUES(?1,?2,?3,?4)", params![time, label, label == AUTO_LABEL, state]).map_err(err)?;
        }
        let mut lost = vec![];
        if let Some(f) = asset { for h in used { match f(&h) { Some(b) => s.put_asset(&h, &b)?, None => lost.push(h) } } }
        s.db.execute_batch("COMMIT").map_err(err)?;
        s.save(c, log)?;
        Ok(lost)
    };
    let r = write().and_then(|l| std::fs::rename(&tmp, path).map(|_| l).map_err(|e| format!("파일을 저장할 수 없습니다: {e}")));
    if r.is_err() { let _ = std::fs::remove_file(&tmp); }
    r
}

/// 세션 파일을 고치지 않고 읽기만 한다.
pub struct Reader { db: Connection }

impl Reader {
    pub fn open(path: &Path) -> Result<Reader, String> {
        let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX).map_err(err)?;
        let f: Option<i64> = db.query_row("SELECT v FROM meta WHERE k='format'", [], |r| r.get(0)).optional().map_err(|e| match e.sqlite_error_code() { Some(rusqlite::ErrorCode::Unknown) | None => "RustTable 세션 파일이 아닙니다.".into(), _ => err(e) })?;
        match f {
            Some(f) if f > FORMAT => Err("더 새로운 버전의 RustTable에서 저장한 세션입니다. 프로그램을 업데이트해 주세요.".into()),
            Some(_) => Ok(Reader { db }),
            None => Err("RustTable 세션 파일이 아닙니다.".into()),
        }
    }
    fn meta(&self, k: &str) -> Result<Option<String>, String> { self.db.query_row("SELECT v FROM meta WHERE k=?1", [k], |r| r.get(0)).optional().map_err(err) }
    pub fn campaign(&self) -> Result<Campaign, String> {
        let c = Campaign::from_json(&self.meta("state")?.ok_or("세션 내용이 들어 있지 않은 파일입니다")?)?;
        check(&c).map(|_| c)
    }
    pub fn log(&self) -> Vec<ChatEntry> { self.meta("log").ok().flatten().and_then(|l| serde_json::from_str(&l).ok()).unwrap_or_default() }
    pub fn snapshots(&self) -> Vec<Snap> {
        let list = || -> rusqlite::Result<Vec<(i64, String, String)>> { let mut q = self.db.prepare("SELECT time,label,state FROM snapshots ORDER BY id")?; let v = q.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect(); v };
        list().unwrap_or_default().into_iter().filter_map(|(t, l, s)| Some((t, l, Campaign::from_json(&s).ok()?))).collect()
    }
    pub fn used(&self) -> Result<BTreeSet<AssetHash>, String> { let mut u = self.campaign()?.assets(); u.extend(self.snapshots().iter().flat_map(|s| s.2.assets())); Ok(u) }
    /// 내용이 해시와 맞는 것만 돌려준다.
    pub fn asset(&self, h: &AssetHash) -> Option<Vec<u8>> { self.db.query_row("SELECT data FROM assets WHERE hash=?1", [&h[..]], |r| r.get(0)).optional().ok().flatten().filter(|b: &Vec<u8>| crate::hash_asset(b) == *h) }
    pub fn assets(&self) -> Vec<AssetHash> { hashes(&self.db, "assets").unwrap_or_default() }
}

pub(crate) fn hashes(db: &Connection, table: &str) -> Result<Vec<AssetHash>, String> {
    let mut q = db.prepare(&format!("SELECT hash FROM {table}")).map_err(err)?;
    let all: Vec<Vec<u8>> = q.query_map([], |r| r.get(0)).map_err(err)?.filter_map(|r| r.ok()).collect();
    Ok(all.iter().filter_map(|h| AssetHash::try_from(&h[..]).ok()).collect())
}

/// 밖에서 온 파일의 값이 이 프로그램이 다루는 범위 안에 있는지 본다.
fn check(c: &Campaign) -> Result<(), String> {
    let bad = |what: &str| Err(format!("세션 파일의 내용이 올바르지 않습니다: {what}"));
    if c.name.chars().count() > 200 || c.scenes.len() > 1000 { return bad("세션 정보"); }
    for (k, s) in &c.scenes {
        if !s.setup().valid() { return bad("맵 설정"); }
        if s.tokens.iter().any(|(i, t)| t.id != *i || !t.valid()) { return bad("토큰"); }
        if s.drawings.values().any(|d| !d.valid()) { return bad("그림"); }
        if s.walls.values().any(|w| !valid_pos(w.a) || !valid_pos(w.b)) || s.lights.values().any(|l| !valid_pos(l.pos)) || *k == 0 { return bad("벽과 조명"); }
    }
    if c.props.iter().any(|(i, p)| p.id != *i || !p.valid()) { return bad("오브젝트"); }
    if c.sheets.iter().any(|(i, s)| s.id != *i || s.check().is_err()) { return bad("캐릭터 시트"); }
    if !c.tracker.valid() { return bad("전투 순서"); }
    if c.vars.values().any(|v| v.check().is_err()) { return bad("룸 변수"); }
    Ok(())
}

/// 저장 파일을 새 형식으로 올리기 전에 그대로 복사해 둔 파일.
pub fn backup_path(p: &Path, format: i64) -> PathBuf { let mut n = p.as_os_str().to_owned(); n.push(format!(".v{format}-backup")); n.into() }
