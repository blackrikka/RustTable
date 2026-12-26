//! 저장 파일에 담기는 캠페인 전체.
use crate::{prop::*, room::*, sheet::{Sheet, Value}, table::*, tracker::Tracker};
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
    /// 옛 캠페인의 라이브러리. 열 때 공용 에셋으로 옮기고 비운다.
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
    /// 파티의 토큰들. 어느 페이지에 있든 상관없다.
    pub party: Vec<TokenId>,
    pub vars: BTreeMap<ItemId, RoomVar>,
    pub exts: BTreeMap<String, ExtState>,
    pub rules: Rules,
    /// 시트마다 저장해 둔 기본 토큰.
    pub defaults: BTreeMap<ItemId, Token>,
    /// 새 항목에 줄 번호. 종류를 가리지 않고 하나로 센다.
    pub next_id: ItemId,
}

impl Default for Campaign {
    fn default() -> Self {
        Campaign {
            name: String::new(), scenes: BTreeMap::from([(1, Scene::named("첫 페이지"))]), active: 1, places: BTreeMap::new(), props: BTreeMap::new(), library: vec![], library_ready: false, sheets: BTreeMap::new(), tracker: Tracker::default(),
            handouts: BTreeMap::new(), tracks: vec![], scripts: vec![], roster: BTreeSet::new(), party: vec![], vars: BTreeMap::new(), exts: BTreeMap::new(), rules: Rules::default(), defaults: BTreeMap::new(), next_id: 2,
        }
    }
}

impl Campaign {
    pub fn new_id(&mut self) -> ItemId { self.next_id += 1; self.next_id - 1 }
    /// 이 플레이어가 보는 페이지.
    pub fn page_of(&self, name: &str) -> ItemId { self.places.get(name).copied().filter(|p| self.scenes.contains_key(p)).unwrap_or(self.active) }
    pub fn assets(&self) -> BTreeSet<AssetHash> {
        self.scenes.values().flat_map(|s| s.assets()).chain(self.handouts.values().filter_map(|h| h.image)).chain(self.tracks.iter().map(|t| t.asset))
            .chain(self.props.values().flat_map(|p| p.assets())).chain(self.library.iter().map(|p| p.asset)).chain(self.defaults.values().filter_map(|t| t.image)).collect()
    }
    /// `from`에서 `to`로 가며 바뀐 것만 지금 상태에 옮긴다. 그 사이 다른 사람이 바꾼 것은 그대로 둔다.
    pub fn shift(&mut self, from: &Campaign, to: &Campaign) {
        fn map<V: PartialEq + Clone>(cur: &mut BTreeMap<ItemId, V>, from: &BTreeMap<ItemId, V>, to: &BTreeMap<ItemId, V>, part: impl Fn(&mut V, &V, &V)) {
            for k in from.keys().chain(to.keys()) {
                match (from.get(k), to.get(k)) {
                    (a, b) if a == b => {}
                    // 그 사이 지워진 것을 되살리지 않는다.
                    (Some(a), Some(b)) => if let Some(c) = cur.get_mut(k) { part(c, a, b); },
                    (None, Some(b)) => { cur.insert(*k, b.clone()); }
                    _ => { cur.remove(k); }
                }
            }
        }
        fn whole<V: Clone>(c: &mut V, _: &V, b: &V) { *c = b.clone(); }
        macro_rules! same { ($c:expr, $a:expr, $b:expr; $($f:ident)*) => { $(if $a.$f != $b.$f { $c.$f = $b.$f.clone(); })* } }
        for k in from.scenes.keys().chain(to.scenes.keys()).copied().collect::<BTreeSet<_>>() {
            match (from.scenes.get(&k), to.scenes.get(&k)) {
                (Some(a), Some(b)) => if let Some(c) = self.scenes.get_mut(&k) {
                    map(&mut c.tokens, &a.tokens, &b.tokens, Token::shift);
                    map(&mut c.walls, &a.walls, &b.walls, whole);
                    map(&mut c.lights, &a.lights, &b.lights, whole);
                    map(&mut c.drawings, &a.drawings, &b.drawings, whole);
                    same!(c, a, b; name map grid fog daylight weather size unit trim background still);
                },
                (None, Some(b)) => { self.scenes.insert(k, b.clone()); }
                _ => if self.scenes.len() > 1 { self.scenes.remove(&k); },
            }
        }
        if !self.scenes.contains_key(&self.active) { self.active = *self.scenes.keys().next().unwrap(); }
        self.places.retain(|_, p| self.scenes.contains_key(p));
        map(&mut self.props, &from.props, &to.props, Prop::shift);
        self.props.retain(|_, p| p.page.map_or(true, |p| self.scenes.contains_key(&p)));
        map(&mut self.sheets, &from.sheets, &to.sheets, Sheet::shift);
        map(&mut self.handouts, &from.handouts, &to.handouts, whole);
        map(&mut self.vars, &from.vars, &to.vars, whole);
        map(&mut self.defaults, &from.defaults, &to.defaults, whole);
        same!(self, from, to; tracker tracks scripts party exts rules);
    }
    /// 토큰과 오브젝트만 남긴 사본. 그림이 많은 세션도 가볍다. `self`는 그대로다.
    pub fn places_only(&mut self) -> Campaign {
        use std::mem::take;
        let scenes: Vec<_> = self.scenes.values_mut().map(|s| (take(&mut s.drawings), take(&mut s.walls), take(&mut s.lights))).collect();
        let rest = (take(&mut self.sheets), take(&mut self.handouts), take(&mut self.scripts), take(&mut self.library));
        let c = self.clone();
        for (s, x) in self.scenes.values_mut().zip(scenes) { (s.drawings, s.walls, s.lights) = x; }
        (self.sheets, self.handouts, self.scripts, self.library) = rest;
        c
    }
    /// 앞뒤 상태에서 똑같은 것을 덜어 낸다. 덜어 내도 [`Campaign::shift`]의 결과는 같다.
    pub fn trim(a: &mut Campaign, b: &mut Campaign) {
        fn map<V: PartialEq>(a: &mut BTreeMap<ItemId, V>, b: &mut BTreeMap<ItemId, V>) {
            let same: Vec<ItemId> = a.iter().filter(|(k, v)| b.get(k) == Some(v)).map(|(k, _)| *k).collect();
            for k in same { a.remove(&k); b.remove(&k); }
        }
        map(&mut a.scenes, &mut b.scenes);
        for (k, x) in &mut a.scenes { if let Some(y) = b.scenes.get_mut(k) { map(&mut x.tokens, &mut y.tokens); map(&mut x.walls, &mut y.walls); map(&mut x.lights, &mut y.lights); map(&mut x.drawings, &mut y.drawings); } }
        map(&mut a.props, &mut b.props);
        map(&mut a.sheets, &mut b.sheets);
        map(&mut a.handouts, &mut b.handouts);
        map(&mut a.vars, &mut b.vars);
        map(&mut a.defaults, &mut b.defaults);
    }
    /// 덜어 낸 앞뒤 상태 `(x, y)`에 이어진 변화 `(a, b)`를 붙인다.
    pub fn join(x: &mut Campaign, y: &mut Campaign, a: &Campaign, b: &Campaign) {
        fn map<V: Clone>(x: &mut BTreeMap<ItemId, V>, y: &mut BTreeMap<ItemId, V>, a: &BTreeMap<ItemId, V>, b: &BTreeMap<ItemId, V>) {
            for k in a.keys().chain(b.keys()) {
                if !x.contains_key(k) && !y.contains_key(k) { if let Some(v) = a.get(k) { x.insert(*k, v.clone()); } }
                match b.get(k) { Some(v) => { y.insert(*k, v.clone()); } None => { y.remove(k); } }
            }
        }
        macro_rules! same { ($c:expr, $a:expr, $b:expr; $($f:ident)*) => { $(if $a.$f != $b.$f { $c.$f = $b.$f.clone(); })* } }
        for k in a.scenes.keys().chain(b.scenes.keys()) {
            match (x.scenes.get_mut(k), y.scenes.get_mut(k), a.scenes.get(k), b.scenes.get(k)) {
                (Some(x), Some(y), Some(a), Some(b)) => {
                    map(&mut x.tokens, &mut y.tokens, &a.tokens, &b.tokens);
                    map(&mut x.walls, &mut y.walls, &a.walls, &b.walls);
                    map(&mut x.lights, &mut y.lights, &a.lights, &b.lights);
                    map(&mut x.drawings, &mut y.drawings, &a.drawings, &b.drawings);
                    same!(y, a, b; name map grid fog daylight weather size unit trim background still);
                }
                (None, None, a, b) => { if let Some(a) = a { x.scenes.insert(*k, a.clone()); } if let Some(b) = b { y.scenes.insert(*k, b.clone()); } }
                _ => {}
            }
        }
        map(&mut x.props, &mut y.props, &a.props, &b.props);
        map(&mut x.sheets, &mut y.sheets, &a.sheets, &b.sheets);
        map(&mut x.handouts, &mut y.handouts, &a.handouts, &b.handouts);
        map(&mut x.vars, &mut y.vars, &a.vars, &b.vars);
        map(&mut x.defaults, &mut y.defaults, &a.defaults, &b.defaults);
        same!(y, a, b; tracker tracks scripts party exts rules);
    }

    /// 상태 바를 연결한 시트의 값에 맞춘다. 바뀌었으면 참.
    pub fn sync_bars(sheets: &BTreeMap<ItemId, Sheet>, t: &mut Token) -> bool {
        let Some(s) = t.sheet.and_then(|i| sheets.get(&i)) else { return false };
        let mut changed = false;
        for b in &mut t.bars {
            let to = match b.field.as_ref().and_then(|f| s.field(f)).map(|f| &f.value) { Some(Value::Pool(a, m)) => (*a, Some(*m)), Some(Value::Number(n)) => (*n, b.max), _ => continue };
            if (b.now, b.max) != to { (b.now, b.max) = to; changed = true; }
        }
        changed
    }

    /// 에셋 하나를 다른 것으로 바꾼다. 잃어버린 파일을 다시 등록할 때 쓴다.
    pub fn replace_asset(&mut self, old: AssetHash, new: AssetHash) {
        let fix = |h: &mut AssetHash| if *h == old { *h = new; };
        for s in self.scenes.values_mut() {
            for m in s.map.iter_mut().chain(&mut s.background) { fix(&mut m.asset); }
            for h in s.tokens.values_mut().filter_map(|t| t.image.as_mut()) { fix(h); }
        }
        for h in self.defaults.values_mut().filter_map(|t| t.image.as_mut()).chain(self.handouts.values_mut().filter_map(|h| h.image.as_mut())) { fix(h); }
        for t in &mut self.tracks { fix(&mut t.asset); }
        for p in self.props.values_mut() {
            match &mut p.kind {
                PropKind::Image { front, back, .. } => { fix(front); if let Some(b) = back { fix(b); } }
                PropKind::Deck { cards, back, .. } => { for c in cards { fix(&mut c.front); } if let Some(b) = back { fix(b); } }
                _ => {}
            }
        }
    }

    /// 옛 형식의 값을 지금 형식으로 옮겨 읽는다.
    pub fn from_json(s: &str) -> Result<Campaign, String> {
        let bad = |e: serde_json::Error| format!("캠페인 내용을 읽을 수 없습니다: {e}");
        let mut v: serde_json::Value = serde_json::from_str(s).map_err(bad)?;
        // v0.6까지는 숨김과 토큰 아래 순서로 층을 대신했다.
        for p in v.get_mut("props").and_then(|p| p.as_object_mut()).into_iter().flat_map(|m| m.values_mut()).filter_map(|p| p.as_object_mut()) {
            if p.contains_key("layer") { continue; }
            let below = p.get("order").and_then(|o| o.as_i64()).is_some_and(|o| o < 0);
            let layer = if p.remove("hidden").and_then(|h| h.as_bool()) == Some(true) { Layer::Gm } else if below { Layer::Map } else { Layer::Token };
            p.insert("layer".into(), serde_json::to_value(layer).map_err(bad)?);
            p.insert("owner".into(), "".into());
        }
        serde_json::from_value::<Campaign>(v).map(Campaign::repair).map_err(bad)
    }

    /// 손상되거나 손으로 고친 파일을 열어도 활성 페이지가 항상 있게 한다.
    pub fn repair(mut self) -> Self {
        if self.scenes.is_empty() { self.scenes.insert(1, Scene::named("첫 페이지")); }
        if !self.scenes.contains_key(&self.active) { self.active = *self.scenes.keys().next().unwrap(); }
        let max = self.scenes.iter().flat_map(|(k, s)| [k].into_iter().chain(s.tokens.keys()).chain(s.walls.keys()).chain(s.lights.keys()).chain(s.drawings.keys()))
            .chain(self.sheets.keys()).chain(self.handouts.keys()).chain(self.props.keys()).chain(self.library.iter().map(|p| &p.id)).chain(self.vars.keys()).max().copied().unwrap_or(0);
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
                if !self.library.iter().any(|p| p.asset == asset && p.shelf == shelf) { let id = self.new_id(); self.library.push(Picture { id, shelf, name, asset, size, owner: String::new(), shared: false, secs: 0.0 }); }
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

    #[test]
    fn trimmed_and_joined_steps_undo_the_same() {
        let mut a = Campaign::default();
        for i in 5..9 { a.scenes.get_mut(&1).unwrap().tokens.insert(i, Token { id: i, ..Default::default() }); }
        a.sheets.insert(20, Sheet { id: 20, ..Sheet::templates().remove(0) });
        let at = |c: &mut Campaign, i: u32, x: f32| c.scenes.get_mut(&1).unwrap().tokens.get_mut(&i).unwrap().pos = [x, 0.0];
        let mut b = a.clone();
        at(&mut b, 5, 10.0);
        let (mut x, mut y) = (a.clone(), b.clone());
        Campaign::trim(&mut x, &mut y);
        assert!(x.scenes[&1].tokens.len() == 1 && x.sheets.is_empty());
        // 다른 사람이 6번을 옮기고, 내가 5번을 더 옮기며 시트를 고친다.
        at(&mut b, 6, 99.0);
        let mut c = b.clone();
        at(&mut c, 5, 30.0);
        c.sheets.get_mut(&20).unwrap().field_mut("체력").unwrap().value = Value::Pool(3, 10);
        let (mut p, mut q) = (b.clone(), c.clone());
        Campaign::trim(&mut p, &mut q);
        Campaign::join(&mut x, &mut y, &p, &q);
        // 그 사이 GM이 5번을 숨기고 시트의 다른 칸도 바뀌었다.
        c.scenes.get_mut(&1).unwrap().tokens.get_mut(&5).unwrap().layer = Layer::Gm;
        c.sheets.get_mut(&20).unwrap().field_mut("근력").unwrap().value = Value::Number(18);
        c.shift(&y, &x);
        let t = &c.scenes[&1].tokens;
        assert!(t[&5].pos == [0.0, 0.0] && t[&5].layer == Layer::Gm && t[&6].pos == [99.0, 0.0]);
        let v = |f: &str| c.sheets[&20].field(f).unwrap().value.clone();
        assert!(v("체력") == Value::Pool(10, 10) && v("근력") == Value::Number(18));
        c.scenes.get_mut(&1).unwrap().tokens.remove(&5);
        c.shift(&x, &y);
        assert!(!c.scenes[&1].tokens.contains_key(&5), "지운 토큰이 되살아남");
    }

    #[test]
    fn hidden_objects_of_old_files_become_gm_layer() {
        let old = |hidden: bool, order: i32| format!(r#"{{"id":3,"page":1,"name":"","pos":[0,0],"size":[50,50],"angle":0,"order":{order},"locked":false,"hidden":{hidden},"open":true,"kind":{{"Dice":{{"sides":6,"value":1}}}}}}"#);
        let c = Campaign::from_json(&format!(r#"{{"name":"옛","props":{{"3":{},"4":{},"5":{}}}}}"#, old(true, -2), old(false, -1), old(false, 4))).unwrap();
        assert_eq!([3, 4, 5].map(|i| c.props[&i].layer), [Layer::Gm, Layer::Map, Layer::Token]);
        assert_eq!(Campaign::from_json(&serde_json::to_string(&c).unwrap()).unwrap(), c);
    }

    #[test]
    fn bars_follow_the_sheet_and_assets_can_be_replaced() {
        let mut c = Campaign::default();
        c.sheets.insert(2, Sheet { id: 2, ..Sheet::templates().remove(0) });
        let mut t = Token { sheet: Some(2), image: Some([1; 32]), ..Default::default() };
        t.bars[0].field = Some("체력".into());
        t.bars[1].field = Some("방어도".into());
        assert!(Campaign::sync_bars(&c.sheets, &mut t) && !Campaign::sync_bars(&c.sheets, &mut t.clone()));
        assert_eq!((t.bars[0].text(), t.bars[1].text()), ("10/10".into(), "10".into()));
        c.scenes.get_mut(&1).unwrap().tokens.insert(5, t);
        c.replace_asset([1; 32], [2; 32]);
        assert!(c.assets().contains(&[2; 32]) && !c.assets().contains(&[1; 32]));
    }
}
