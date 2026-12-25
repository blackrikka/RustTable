//! 저장 파일에 담기는 캠페인 전체.
use crate::{sheet::Sheet, table::*, tracker::Tracker};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// GM이 나눠 주는 편지, 지도, 단서.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Handout {
    pub id: ItemId,
    pub title: String,
    pub text: String,
    pub image: Option<AssetHash>,
    /// 모두에게 공개했는가.
    pub shared: bool,
    /// 따로 알려 준 플레이어 이름들. 전체 공개를 거둬도 이 사람들은 계속 안다.
    #[serde(default)]
    pub to: BTreeSet<String>,
    /// 플레이어 이름별 메모. 본인과 GM만 본다.
    pub notes: BTreeMap<String, String>,
}

impl Handout {
    pub fn known_to(&self, name: &str) -> bool { self.shared || self.to.contains(name) }
    /// 플레이어에게는 다른 누가 아는지 알려 주지 않는다.
    pub fn view_for(&self, p: &Player) -> Option<Handout> {
        if p.gm { return Some(self.clone()); }
        let mut h = self.clone();
        h.notes.retain(|n, _| *n == p.name);
        h.to.retain(|n| *n == p.name);
        self.known_to(&p.name).then_some(h)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Track { pub asset: AssetHash, pub name: String, /** 짧은 효과음인가 */ pub effect: bool, pub secs: f32 }

/// 플레이어 채팅에서 `/이름`으로 부르는 Lua 스크립트.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Script { pub name: String, pub source: String, pub enabled: bool }

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Campaign {
    pub name: String,
    pub scenes: BTreeMap<ItemId, Scene>,
    pub active: ItemId,
    pub sheets: BTreeMap<ItemId, Sheet>,
    pub tracker: Tracker,
    pub handouts: BTreeMap<ItemId, Handout>,
    pub tracks: Vec<Track>,
    pub scripts: Vec<Script>,
    /// 이 캠페인에 들어온 적이 있는 플레이어 이름.
    pub roster: BTreeSet<String>,
    /// 새 항목에 줄 번호. 종류를 가리지 않고 하나로 센다.
    pub next_id: ItemId,
}

impl Default for Campaign {
    fn default() -> Self {
        Campaign {
            name: String::new(), scenes: BTreeMap::from([(1, Scene::named("첫 장면"))]), active: 1, sheets: BTreeMap::new(), tracker: Tracker::default(),
            handouts: BTreeMap::new(), tracks: vec![], scripts: vec![], roster: BTreeSet::new(), next_id: 2,
        }
    }
}

impl Campaign {
    pub fn new_id(&mut self) -> ItemId { self.next_id += 1; self.next_id - 1 }
    pub fn scene(&self) -> &Scene { &self.scenes[&self.active] }
    pub fn scene_mut(&mut self) -> &mut Scene { self.scenes.get_mut(&self.active).expect("활성 장면은 항상 있다") }
    pub fn assets(&self) -> BTreeSet<AssetHash> {
        self.scenes.values().flat_map(|s| s.assets()).chain(self.handouts.values().filter_map(|h| h.image)).chain(self.tracks.iter().map(|t| t.asset)).collect()
    }
    /// 손상되거나 손으로 고친 파일을 열어도 `scene()`이 실패하지 않게 한다.
    pub fn repair(mut self) -> Self {
        if self.scenes.is_empty() { self.scenes.insert(1, Scene::named("첫 장면")); }
        if !self.scenes.contains_key(&self.active) { self.active = *self.scenes.keys().next().unwrap(); }
        let max = self.scenes.iter().flat_map(|(k, s)| [k].into_iter().chain(s.tokens.keys()).chain(s.walls.keys()).chain(s.lights.keys()).chain(s.drawings.keys()))
            .chain(self.sheets.keys()).chain(self.handouts.keys()).max().copied().unwrap_or(0);
        self.next_id = self.next_id.max(max + 1);
        self
    }
}
