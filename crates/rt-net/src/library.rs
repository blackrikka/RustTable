//! 이 PC에서 여는 모든 세션이 함께 쓰는 에셋 저장소. 원본은 내용의 해시로 한 번만 담고,
//! 목록(이름, 분류, 올린 사람)과 어느 세션이 쓰는지를 따로 적는다.
use crate::store::{self, err};
use rt_core::{campaign::Campaign, prop::{Picture, Shelf}, table::AssetHash};
use rusqlite::{params, Connection, OptionalExtension};
use std::{collections::{BTreeSet, HashSet}, path::{Path, PathBuf}, time::Duration};

const FORMAT: i64 = 1;
pub const FILE: &str = "공용 에셋.rtassets";

pub struct Library { db: Connection, seen: i64 }

fn shelf_text(s: Shelf) -> String { serde_json::to_string(&s).unwrap_or_default() }

fn picture(r: &rusqlite::Row) -> rusqlite::Result<Option<Picture>> {
    let (asset, shelf): (Vec<u8>, String) = (r.get(1)?, r.get(2)?);
    let (Ok(asset), Ok(shelf)) = (AssetHash::try_from(&asset[..]), serde_json::from_str(&shelf)) else { return Ok(None) };
    Ok(Some(Picture { id: r.get(0)?, asset, shelf, name: r.get(3)?, owner: r.get(4)?, size: [r.get(5)?, r.get(6)?], secs: r.get::<_, f64>(7)? as f32, shared: r.get(8)? }))
}
const COLUMNS: &str = "id,asset,shelf,name,owner,w,h,secs,shared";

impl Library {
    /// 자리를 정하지 않으면 메모리에만 둔다.
    pub fn open(path: Option<&Path>) -> Result<Library, String> {
        let bad = |e| format!("공용 에셋 저장소를 열 수 없습니다. {}", err(e));
        if let Some(d) = path.and_then(|p| p.parent()) { std::fs::create_dir_all(d).map_err(|e| format!("폴더를 만들 수 없습니다: {e}"))?; }
        let db = match path { Some(p) => Connection::open(p), None => Connection::open_in_memory() }.map_err(bad)?;
        // 여러 세션이 한꺼번에 열어도 잠깐 기다렸다가 쓴다.
        db.busy_timeout(Duration::from_secs(10)).map_err(bad)?;
        db.execute_batch(
            "PRAGMA journal_mode=DELETE; PRAGMA synchronous=FULL; BEGIN IMMEDIATE;
             CREATE TABLE IF NOT EXISTS meta(k TEXT PRIMARY KEY, v);
             CREATE TABLE IF NOT EXISTS blobs(hash BLOB PRIMARY KEY, data BLOB NOT NULL);
             CREATE TABLE IF NOT EXISTS items(id INTEGER PRIMARY KEY AUTOINCREMENT, asset BLOB NOT NULL, shelf TEXT NOT NULL, name TEXT NOT NULL, owner TEXT NOT NULL, w INTEGER NOT NULL, h INTEGER NOT NULL, secs REAL NOT NULL, shared INTEGER NOT NULL);
             CREATE INDEX IF NOT EXISTS items_asset ON items(asset);
             CREATE TABLE IF NOT EXISTS uses(session TEXT NOT NULL, hash BLOB NOT NULL, PRIMARY KEY(session, hash));
             CREATE INDEX IF NOT EXISTS uses_hash ON uses(hash);
             CREATE TABLE IF NOT EXISTS imported(session TEXT PRIMARY KEY, stamp INTEGER NOT NULL);
             COMMIT;").map_err(bad)?;
        db.execute("INSERT OR IGNORE INTO meta VALUES('format',?1)", [FORMAT]).map_err(bad)?;
        let f: i64 = db.query_row("SELECT v FROM meta WHERE k='format'", [], |r| r.get(0)).map_err(bad)?;
        if f > FORMAT { return Err("공용 에셋 저장소가 더 새로운 버전의 RustTable에서 만들어졌습니다. 프로그램을 업데이트해 주세요.".into()); }
        let mut l = Library { db, seen: 0 };
        l.changed();
        Ok(l)
    }

    /// 다른 창이 저장소를 고쳤으면 참. 내가 고친 것은 치지 않는다.
    pub fn changed(&mut self) -> bool {
        let v = self.db.query_row("PRAGMA data_version", [], |r| r.get(0)).unwrap_or(self.seen);
        std::mem::replace(&mut self.seen, v) != v
    }

    pub fn items(&self) -> Vec<Picture> {
        let list = || -> rusqlite::Result<Vec<Picture>> {
            let mut q = self.db.prepare(&format!("SELECT {COLUMNS} FROM items ORDER BY id"))?;
            let v = q.query_map([], picture)?.filter_map(|r| r.transpose()).collect();
            v
        };
        list().unwrap_or_default()
    }
    pub fn item(&self, id: u32) -> Option<Picture> { self.db.query_row(&format!("SELECT {COLUMNS} FROM items WHERE id=?1"), [id], picture).optional().ok()??  }
    /// 원본이 들어 있는 모든 에셋.
    pub fn hashes(&self) -> HashSet<AssetHash> { store::hashes(&self.db, "blobs").unwrap_or_default().into_iter().collect() }
    pub fn count(&self) -> usize { self.db.query_row("SELECT COUNT(*) FROM items", [], |r| r.get::<_, i64>(0)).unwrap_or(0) as usize }

    pub fn add(&self, p: &Picture) -> Result<Picture, String> {
        self.db.execute("INSERT INTO items(asset,shelf,name,owner,w,h,secs,shared) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)", params![&p.asset[..], shelf_text(p.shelf), p.name, p.owner, p.size[0], p.size[1], p.secs as f64, p.shared]).map_err(err)?;
        Ok(Picture { id: self.db.last_insert_rowid() as u32, ..p.clone() })
    }
    pub fn edit(&self, p: &Picture) -> Result<(), String> {
        self.db.execute("UPDATE items SET name=?2, shelf=?3, shared=?4 WHERE id=?1", params![p.id, p.name, shelf_text(p.shelf), p.shared]).map(drop).map_err(err)
    }
    /// 목록에서 뺀다. 원본은 어디서도 쓰지 않을 때만 지운다. 원본을 남겼으면 쓰는 세션 수를 돌려준다.
    pub fn remove(&self, p: &Picture, in_use: bool) -> Result<usize, String> {
        self.db.execute("DELETE FROM items WHERE id=?1", [p.id]).map_err(err)?;
        let n = self.users(&p.asset);
        let listed: i64 = self.db.query_row("SELECT COUNT(*) FROM items WHERE asset=?1", [&p.asset[..]], |r| r.get(0)).map_err(err)?;
        if n == 0 && listed == 0 && !in_use { self.db.execute("DELETE FROM blobs WHERE hash=?1", [&p.asset[..]]).map_err(err)?; }
        Ok(n)
    }

    pub fn put_blob(&self, h: &AssetHash, data: &[u8]) -> Result<(), String> {
        self.db.execute("INSERT OR IGNORE INTO blobs VALUES(?1,?2)", params![&h[..], data]).map(drop).map_err(err)
    }
    pub fn blob(&self, h: &AssetHash) -> Option<Vec<u8>> { self.db.query_row("SELECT data FROM blobs WHERE hash=?1", [&h[..]], |r| r.get(0)).optional().ok().flatten() }
    pub fn has(&self, h: &AssetHash) -> bool { self.db.query_row("SELECT 1 FROM blobs WHERE hash=?1", [&h[..]], |_| Ok(())).optional().ok().flatten().is_some() }

    /// 이 에셋을 쓰는 세션 수.
    pub fn users(&self, h: &AssetHash) -> usize { self.db.query_row("SELECT COUNT(*) FROM uses WHERE hash=?1", [&h[..]], |r| r.get::<_, i64>(0)).unwrap_or(0) as usize }
    pub fn set_uses(&mut self, session: &str, used: &BTreeSet<AssetHash>) -> Result<(), String> {
        let t = self.db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(err)?;
        t.execute("DELETE FROM uses WHERE session=?1", [session]).map_err(err)?;
        for h in used { t.execute("INSERT INTO uses VALUES(?1,?2)", params![session, &h[..]]).map_err(err)?; }
        t.commit().map_err(err)
    }

    /// 세션 파일 하나의 라이브러리와 음원을 옮겨 담는다. 옮기지 못한 자료의 이름을 돌려준다.
    /// 그때는 GM만 보던 자료이므로 GM이 공유할 때까지 다른 사람에게 보이지 않게 둔다.
    pub fn import(&mut self, c: &Campaign, read: impl Fn(&AssetHash) -> Option<Vec<u8>>) -> Result<Vec<String>, String> {
        let mut list = c.library.clone();
        list.extend(c.tracks.iter().map(|t| Picture { id: 0, shelf: if t.effect { Shelf::Sound } else { Shelf::Music }, name: t.name.clone(), asset: t.asset, size: [0, 0], owner: String::new(), shared: false, secs: t.secs }));
        let t = self.db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(err)?;
        let mut lost = vec![];
        let has = |h: &AssetHash| t.query_row("SELECT 1 FROM blobs WHERE hash=?1", [&h[..]], |_| Ok(())).optional().map(|r| r.is_some()).map_err(err);
        for h in c.assets() {
            if has(&h)? { continue; }
            if let Some(b) = read(&h).filter(|b| crate::hash_asset(b) == h) { t.execute("INSERT OR IGNORE INTO blobs VALUES(?1,?2)", params![&h[..], b]).map_err(err)?; }
        }
        for p in list {
            if !has(&p.asset)? { lost.push(p.name); continue; }
            let shelf = shelf_text(p.shelf);
            let known = t.query_row("SELECT 1 FROM items WHERE asset=?1 AND shelf=?2", params![&p.asset[..], shelf], |_| Ok(())).optional().map_err(err)?.is_some();
            if !known { t.execute("INSERT INTO items(asset,shelf,name,owner,w,h,secs,shared) VALUES(?1,?2,?3,'',?4,?5,?6,0)", params![&p.asset[..], shelf, p.name, p.size[0], p.size[1], p.secs as f64]).map_err(err)?; }
        }
        t.commit().map_err(err)?;
        Ok(lost)
    }
}

/// 같은 폴더의 다른 세션 파일들에서 에셋을 옮겨 담는다. 세션 파일은 읽기만 한다.
pub fn import_folder(library: &Path, skip: &Path) {
    let Some(dir) = library.parent() else { return };
    let Ok(mut lib) = Library::open(Some(library)) else { return };
    let files = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|f| f.path()).filter(|p| p.extension().is_some_and(|e| e == "rtable") && p != skip);
    for p in files {
        let stamp = std::fs::metadata(&p).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis() as i64);
        let key = session_key(&p);
        if lib.db.query_row("SELECT 1 FROM imported WHERE session=?1 AND stamp=?2", params![key, stamp], |_| Ok(())).is_ok() { continue; }
        // 열려 있거나 읽을 수 없는 파일은 다음에 다시 해 본다.
        let Ok(f) = store::Reader::open(&p) else { continue };
        let Ok((c, used)) = f.campaign().and_then(|c| Ok((c, f.used()?))) else { continue };
        if !lib.import(&c, |h| f.asset(h)).is_ok_and(|lost| lost.is_empty()) || lib.set_uses(&key, &used).is_err() { continue; }
        let _ = lib.db.execute("INSERT OR REPLACE INTO imported VALUES(?1,?2)", params![key, stamp]);
    }
}

pub fn session_key(p: &Path) -> String { std::path::absolute(p).unwrap_or_else(|_| PathBuf::from(p)).to_string_lossy().to_lowercase() }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_original_many_entries_and_safe_removal() {
        let mut l = Library::open(None).unwrap();
        let data = b"picture".to_vec();
        let h = crate::hash_asset(&data);
        l.put_blob(&h, &data).unwrap();
        l.put_blob(&h, &data).unwrap();
        let p = Picture { id: 0, shelf: Shelf::Front, name: "성".into(), asset: h, size: [3, 4], owner: "리아".into(), shared: true, secs: 0.0 };
        let (a, b) = (l.add(&p).unwrap(), l.add(&Picture { shelf: Shelf::Marker, ..p.clone() }).unwrap());
        assert_eq!(l.items(), [a.clone(), b.clone()]);
        l.edit(&Picture { name: "낡은 성".into(), shared: false, ..a.clone() }).unwrap();
        assert!(l.item(a.id).is_some_and(|x| x.name == "낡은 성" && !x.shared && x.owner == "리아"));
        l.set_uses("다른 세션", &[h].into()).unwrap();
        assert_eq!((l.remove(&a, false).unwrap(), l.has(&h)), (1, true));
        assert!(l.remove(&b, false).unwrap() == 1 && l.has(&h), "쓰는 세션이 있으면 원본을 남긴다");
        l.set_uses("다른 세션", &BTreeSet::new()).unwrap();
        let c = l.add(&p).unwrap();
        assert!(l.remove(&c, true).unwrap() == 0 && l.has(&h));
        let c = l.add(&p).unwrap();
        assert!(l.remove(&c, false).unwrap() == 0 && !l.has(&h) && l.items().is_empty());
    }
}
