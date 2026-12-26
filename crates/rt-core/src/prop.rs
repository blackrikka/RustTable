//! 맵 위에 놓는 물건(그림 패널, 주사위, 카드 덱, 타이머, 글, 핀)과 에셋 라이브러리.
use crate::table::{valid_pos, AssetHash, ItemId, Layer, Player, Pt};
use serde::{Deserialize, Serialize};

/// 가려진 그림 자리에 넣는 값. 진짜 해시와 겹치지 않는다.
pub const NO_ASSET: AssetHash = [0; 32];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Card { pub front: AssetHash, pub name: String }

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum PropKind {
    /// 그림 한 장. 뒤집을 수 있고, 덱에서 뽑은 카드이면 `deck`이 있다.
    Image { front: AssetHash, back: Option<AssetHash>, up: bool, deck: Option<ItemId> },
    Dice { sides: u32, value: u32 },
    /// 마지막 카드가 맨 위다.
    Deck { cards: Vec<Card>, back: Option<AssetHash>, up: bool },
    /// `left`는 이 값을 보낸 순간에 남은 시간(초).
    Timer { total: f32, left: f32, running: bool },
    Text(Text),
    /// 맵에 계속 남는 표시. `text`는 마우스를 올리면 보인다.
    Pin { color: [u8; 3], text: String },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Face { #[default] Gothic, Serif, Mono }
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Align { Left, #[default] Center, Right }

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Text { pub text: String, /** 글자 크기 (맵 픽셀) */ pub size: f32, pub face: Face, pub color: [u8; 3], pub bold: bool, pub italic: bool, pub underline: bool, pub align: Align, pub opacity: f32 }
impl Default for Text { fn default() -> Self { Text { text: String::new(), size: 40.0, face: Face::Gothic, color: [255, 255, 255], bold: false, italic: false, underline: false, align: Align::Center, opacity: 1.0 } } }

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Prop {
    pub id: ItemId,
    /// 이 페이지에서만 보인다. 없으면 모든 페이지에 보인다.
    pub page: Option<ItemId>,
    pub name: String,
    /// 중심과 크기 (맵 픽셀).
    pub pos: Pt,
    pub size: Pt,
    /// 시계 방향 각도(도).
    pub angle: f32,
    /// 같은 층 안에서 클수록 위.
    pub order: i32,
    pub locked: bool,
    pub layer: Layer,
    /// 놓은 사람. 플레이어는 자기가 놓은 글과 핀만 고친다.
    pub owner: String,
    /// 플레이어도 굴리고 뽑고 뒤집을 수 있다.
    pub open: bool,
    pub kind: PropKind,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum PropAct {
    Roll, Flip, Shuffle, Draw,
    /// 그림 패널을 덱에 넣는다.
    Put(ItemId),
    /// 뽑아 둔 카드를 모두 덱으로 되돌린다.
    Gather,
    Start, Pause, Reset,
    /// 덱의 카드를 더하고 뺀다 (GM만). 뺄 때는 맨 아래부터 센 순서.
    Add(Card), Remove(u32),
}

pub const DICE: [u32; 7] = [4, 6, 8, 10, 12, 20, 100];

impl Prop {
    pub fn valid(&self) -> bool {
        valid_pos(self.pos) && self.size.iter().all(|s| (4.0..=20_000.0).contains(s)) && self.angle.is_finite() && self.name.chars().count() <= 60 && self.order.abs() < 1_000_000
            && match &self.kind {
                PropKind::Image { .. } => true,
                PropKind::Dice { sides, value } => (2..=1000).contains(sides) && (1..=*sides).contains(value),
                PropKind::Deck { cards, .. } => cards.len() <= 500 && cards.iter().all(|c| c.name.chars().count() <= 60),
                PropKind::Timer { total, left, .. } => (1.0..=359_999.0).contains(total) && (0.0..=359_999.0).contains(left),
                PropKind::Text(t) => (1..=1000).contains(&t.text.chars().count()) && (2.0..=2000.0).contains(&t.size) && (0.05..=1.0).contains(&t.opacity),
                PropKind::Pin { text, .. } => text.chars().count() <= 500,
            }
    }
    pub fn on(&self, page: ItemId) -> bool { self.page.map_or(true, |p| p == page) }

    pub fn hidden(&self) -> bool { self.layer == Layer::Gm }
    /// 옮기고 고칠 수 있는가. 잠금은 따로 본다.
    pub fn movable_by(&self, p: &Player) -> bool { p.gm || (self.layer == Layer::Token && (self.open || self.mine(p))) }
    /// 플레이어가 직접 놓은 글이나 핀.
    pub fn mine(&self, p: &Player) -> bool { p.gm || (self.owner == p.name && self.layer == Layer::Token && matches!(self.kind, PropKind::Text(_) | PropKind::Pin { .. })) }
    /// `from`에서 `to`로 가며 바뀐 항목만 옮긴다.
    pub fn shift(&mut self, from: &Prop, to: &Prop) {
        macro_rules! each { ($($f:ident)*) => { $(if from.$f != to.$f { self.$f = to.$f.clone(); })* } }
        each!(page name pos size angle order locked layer open kind);
    }

    /// 숨긴 것과 뒤집어 둔 카드의 앞면은 플레이어에게 보내지 않는다.
    pub fn view_for(&self, p: &Player) -> Option<Prop> {
        if p.gm { return Some(self.clone()); }
        if self.hidden() { return None; }
        let mut s = self.clone();
        match &mut s.kind {
            PropKind::Image { front, up: false, .. } => *front = NO_ASSET,
            PropKind::Deck { cards, up, .. } => {
                let n = cards.len();
                for (i, c) in cards.iter_mut().enumerate() { if !*up || i + 1 < n { *c = Card { front: NO_ASSET, name: String::new() }; } }
            }
            _ => {}
        }
        Some(s)
    }

    pub fn assets(&self) -> Vec<AssetHash> {
        let v = match &self.kind {
            PropKind::Image { front, back, .. } => [Some(*front), *back].into_iter().flatten().collect(),
            PropKind::Deck { cards, back, .. } => cards.iter().map(|c| c.front).chain(*back).collect(),
            _ => vec![],
        };
        v.into_iter().filter(|h| *h != NO_ASSET).collect()
    }
}

/// 라이브러리의 분류.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Shelf { #[default] Front, Back, Character, Screen, ScreenBack, Marker, CutIn, Music, Sound }

impl Shelf {
    pub const ALL: [(Shelf, &'static str); 9] = [
        (Shelf::Front, "전경"), (Shelf::Back, "배경"), (Shelf::Character, "캐릭터"), (Shelf::Screen, "스크린"), (Shelf::ScreenBack, "스크린 뒷면"), (Shelf::Marker, "마커"), (Shelf::CutIn, "컷인"), (Shelf::Music, "음악"), (Shelf::Sound, "효과음"),
    ];
    pub fn audio(self) -> bool { matches!(self, Shelf::Music | Shelf::Sound) }
    pub fn name(self) -> &'static str { Shelf::ALL.iter().find(|s| s.0 == self).unwrap().1 }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Picture {
    pub id: ItemId, pub shelf: Shelf, pub name: String, pub asset: AssetHash, pub size: [u32; 2],
    /// 올린 사람. 이 사람과 GM만 고치고 지운다.
    #[serde(default)]
    pub owner: String,
    /// 서버에 들어오는 모두가 보고 쓸 수 있는가. 아니면 올린 사람과 GM만 본다.
    #[serde(default)]
    pub shared: bool,
    /// 소리의 길이.
    #[serde(default)]
    pub secs: f32,
}
impl Picture {
    pub fn seen_by(&self, p: &Player) -> bool { p.gm || self.shared || self.owner == p.name }
    pub fn owned_by(&self, p: &Player) -> bool { p.gm || (!self.owner.is_empty() && self.owner == p.name) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn face_down_cards_do_not_leak() {
        let p = Player { id: 1, name: "리아".into(), gm: false };
        let gm = Player { gm: true, ..p.clone() };
        let card = |n: u8| Card { front: [n; 32], name: format!("카드 {n}") };
        let base = Prop { id: 1, page: Some(3), name: "덱".into(), pos: [0.0; 2], size: [50.0; 2], angle: 0.0, order: 1, locked: false, layer: Layer::Token, owner: String::new(), open: true, kind: PropKind::Deck { cards: vec![card(1), card(2)], back: Some([9; 32]), up: false } };
        assert_eq!(base.view_for(&p).unwrap().assets(), [[9; 32]]);
        assert_eq!(base.view_for(&gm).unwrap(), base);
        let PropKind::Deck { cards, back, .. } = base.kind.clone() else { panic!() };
        let up = Prop { kind: PropKind::Deck { cards, back, up: true }, ..base.clone() };
        assert_eq!(up.view_for(&p).unwrap().assets(), [[2; 32], [9; 32]]);
        let image = Prop { kind: PropKind::Image { front: [5; 32], back: None, up: false, deck: None }, ..base.clone() };
        assert!(image.view_for(&p).unwrap().assets().is_empty() && image.assets() == [[5; 32]]);
        assert!(Prop { layer: Layer::Gm, ..image.clone() }.view_for(&p).is_none());
        assert!(image.on(3) && !image.on(4) && Prop { page: None, ..image }.on(4));
    }
}
