//! 저장 파일에 담기는 캠페인 전체.
use crate::{prop::*, sheet::Sheet, table::*, tracker::Tracker};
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
pub struct Track {
    pub asset: AssetHash,
    pub name: String,
    /// 음악과 겹쳐 나는 효과음인가.
    pub effect: bool,
    pub secs: f32,
    #[serde(default = "full")]
    pub volume: f32,
    /// 끝나면 다시 트는가. 정하지 않았으면 음악만 반복한다.
    #[serde(default)]
    pub repeat: Option<bool>,
}
fn full() -> f32 { 1.0 }

impl Track { pub fn repeats(&self) -> bool { self.repeat.unwrap_or(!self.effect) } }

/// 플레이어 채팅에서 `/이름`으로 부르는 Lua 스크립트.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Script { pub name: String, pub source: String, pub enabled: bool }

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Campaign {
    pub name: String,
    /// 페이지들.
    pub scenes: BTreeMap<ItemId, Scene>,
    /// 따로 보내지 않은 플레이어가 모두 보는 페이지.
    pub active: ItemId,
    /// 혼자 다른 페이지를 보는 플레이어 이름.
    pub places: BTreeMap<String, ItemId>,
    /// 맵 위의 물건. 모든 페이지에 보이는 것도 있어 페이지 밖에 둔다.
    pub props: BTreeMap<ItemId, Prop>,
    pub library: Vec<Picture>,
    /// 옛 캠페인의 그림을 라이브러리에 옮겨 담았는가.
    pub library_ready: bool,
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
            name: String::new(), scenes: BTreeMap::from([(1, Scene::named("첫 페이지"))]), active: 1, places: BTreeMap::new(), props: BTreeMap::new(), library: vec![], library_ready: false, sheets: BTreeMap::new(), tracker: Tracker::default(),
            handouts: BTreeMap::new(), tracks: vec![], scripts: vec![], roster: BTreeSet::new(), next_id: 2,
        }
    }
}

impl Campaign {
    pub fn new_id(&mut self) -> ItemId { self.next_id += 1; self.next_id - 1 }
    /// 이 플레이어가 보는 페이지.
    pub fn page_of(&self, name: &str) -> ItemId { self.places.get(name).copied().filter(|p| self.scenes.contains_key(p)).unwrap_or(self.active) }
    pub fn assets(&self) -> BTreeSet<AssetHash> {
        self.scenes.values().flat_map(|s| s.assets()).chain(self.handouts.values().filter_map(|h| h.image)).chain(self.tracks.iter().map(|t| t.asset))
            .chain(self.props.values().flat_map(|p| p.assets())).chain(self.library.iter().map(|p| p.asset)).collect()
    }
    /// `from`에서 `to`로 가며 바뀐 것만 지금 상태에 옮긴다. 그 사이 다른 사람이 바꾼 것은 그대로 둔다.
    pub fn shift(&mut self, from: &Campaign, to: &Campaign) {
        fn map<V: PartialEq + Clone>(cur: &mut BTreeMap<ItemId, V>, from: &BTreeMap<ItemId, V>, to: &BTreeMap<ItemId, V>) {
            for k in from.keys().chain(to.keys()) {
                if from.get(k) == to.get(k) { continue; }
                match to.get(k) { Some(v) => { cur.insert(*k, v.clone()); } None => { cur.remove(k); } }
            }
        }
        macro_rules! same { ($c:expr, $a:expr, $b:expr; $($f:ident)*) => { $(if $a.$f != $b.$f { $c.$f = $b.$f.clone(); })* } }
        for k in from.scenes.keys().chain(to.scenes.keys()).copied().collect::<BTreeSet<_>>() {
            match (from.scenes.get(&k), to.scenes.get(&k)) {
                (Some(a), Some(b)) => if let Some(c) = self.scenes.get_mut(&k) {
                    map(&mut c.tokens, &a.tokens, &b.tokens);
                    map(&mut c.walls, &a.walls, &b.walls);
                    map(&mut c.lights, &a.lights, &b.lights);
                    map(&mut c.drawings, &a.drawings, &b.drawings);
                    same!(c, a, b; name map grid fog daylight weather size unit trim background);
                },
                (None, Some(b)) => { self.scenes.insert(k, b.clone()); }
                _ => if self.scenes.len() > 1 { self.scenes.remove(&k); },
            }
        }
        if !self.scenes.contains_key(&self.active) { self.active = *self.scenes.keys().next().unwrap(); }
        self.places.retain(|_, p| self.scenes.contains_key(p));
        map(&mut self.props, &from.props, &to.props);
        self.props.retain(|_, p| p.page.map_or(true, |p| self.scenes.contains_key(&p)));
        map(&mut self.sheets, &from.sheets, &to.sheets);
        map(&mut self.handouts, &from.handouts, &to.handouts);
        same!(self, from, to; tracker library tracks scripts);
    }
    /// 손상되거나 손으로 고친 파일을 열어도 활성 페이지가 항상 있게 한다.
    pub fn repair(mut self) -> Self {
        if self.scenes.is_empty() { self.scenes.insert(1, Scene::named("첫 페이지")); }
        if !self.scenes.contains_key(&self.active) { self.active = *self.scenes.keys().next().unwrap(); }
        let max = self.scenes.iter().flat_map(|(k, s)| [k].into_iter().chain(s.tokens.keys()).chain(s.walls.keys()).chain(s.lights.keys()).chain(s.drawings.keys()))
            .chain(self.sheets.keys()).chain(self.handouts.keys()).chain(self.props.keys()).chain(self.library.iter().map(|p| &p.id)).max().copied().unwrap_or(0);
        self.next_id = self.next_id.max(max + 1);
        for s in self.scenes.values_mut() { s.upgrade(); }
        self.places.retain(|_, p| self.scenes.contains_key(p));
        self.props.retain(|_, p| p.page.map_or(true, |p| self.scenes.contains_key(&p)));
        if !std::mem::replace(&mut self.library_ready, true) {
            let mut found: Vec<(Shelf, String, AssetHash, [u32; 2])> = vec![];
            for s in self.scenes.values() {
                found.extend(s.map.iter().map(|m| (Shelf::Front, m.name.clone(), m.asset, m.size)));
                found.extend(s.tokens.values().filter_map(|t| Some((Shelf::Character, t.name.clone(), t.image?, [0, 0]))));
            }
            for (shelf, name, asset, size) in found {
                if !self.library.iter().any(|p| p.asset == asset && p.shelf == shelf) { let id = self.new_id(); self.library.push(Picture { id, shelf, name, asset, size }); }
            }
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn undo_keeps_what_others_did() {
        let mut a = Campaign::default();
        a.scenes.get_mut(&1).unwrap().tokens.insert(5, Token { id: 5, name: "고블린".into(), ..Default::default() });
        let mut b = a.clone();
        b.scenes.get_mut(&1).unwrap().tokens.remove(&5);
        b.scenes.insert(7, Scene::named("지하"));
        b.active = 7;
        // 그 뒤에 플레이어가 새 토큰을 놓았다.
        let mut now = b.clone();
        now.scenes.get_mut(&1).unwrap().tokens.insert(6, Token { id: 6, name: "리아".into(), ..Default::default() });
        now.shift(&b, &a);
        assert!(now.scenes[&1].tokens.len() == 2 && now.scenes.len() == 1 && now.active == 1);
        now.shift(&a, &b);
        assert!(now.scenes[&1].tokens.keys().eq([&6]) && now.scenes.contains_key(&7));
    }

    #[test]
    fn old_campaign_pictures_move_into_the_library() {
        let mut c = Campaign::default();
        let s = c.scenes.get_mut(&1).unwrap();
        s.map = Some(MapImage { asset: [1; 32], name: "성".into(), size: [100, 50] });
        for (i, h) in [(5, 2), (6, 2)] { s.tokens.insert(i, Token { id: i, name: "늑대".into(), image: Some([h; 32]), ..Default::default() }); }
        let c = c.repair();
        assert_eq!(c.library.iter().map(|p| (p.shelf, p.asset[0])).collect::<Vec<_>>(), [(Shelf::Front, 1), (Shelf::Character, 2)]);
        let n = c.library.len();
        assert_eq!(c.repair().library.len(), n);
    }
}
