//! 맵 위에 놓는 물건(그림 패널, 주사위, 카드 덱, 타이머)과 에셋 라이브러리.
use crate::table::{valid_pos, AssetHash, ItemId, Player, Pt};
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
}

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
    /// 클수록 위. 0보다 작으면 토큰 아래에 놓인다.
    pub order: i32,
    pub locked: bool,
    /// GM에게만 보인다.
    pub hidden: bool,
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
            }
    }
    pub fn on(&self, page: ItemId) -> bool { self.page.map_or(true, |p| p == page) }

    /// 숨긴 것과 뒤집어 둔 카드의 앞면은 플레이어에게 보내지 않는다.
    pub fn view_for(&self, p: &Player) -> Option<Prop> {
        if p.gm { return Some(self.clone()); }
        if self.hidden { return None; }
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
pub enum Shelf { #[default] Front, Back, Character, Screen, ScreenBack, Marker, CutIn }

impl Shelf {
    pub const ALL: [(Shelf, &'static str); 7] = [
        (Shelf::Front, "전경"), (Shelf::Back, "배경"), (Shelf::Character, "캐릭터"), (Shelf::Screen, "스크린"), (Shelf::ScreenBack, "스크린 뒷면"), (Shelf::Marker, "마커"), (Shelf::CutIn, "컷인"),
    ];
    pub fn name(self) -> &'static str { Shelf::ALL.iter().find(|s| s.0 == self).unwrap().1 }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Picture { pub id: ItemId, pub shelf: Shelf, pub name: String, pub asset: AssetHash, pub size: [u32; 2] }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn face_down_cards_do_not_leak() {
        let p = Player { id: 1, name: "리아".into(), gm: false };
        let gm = Player { gm: true, ..p.clone() };
        let card = |n: u8| Card { front: [n; 32], name: format!("카드 {n}") };
        let base = Prop { id: 1, page: Some(3), name: "덱".into(), pos: [0.0; 2], size: [50.0; 2], angle: 0.0, order: 1, locked: false, hidden: false, open: true, kind: PropKind::Deck { cards: vec![card(1), card(2)], back: Some([9; 32]), up: false } };
        assert_eq!(base.view_for(&p).unwrap().assets(), [[9; 32]]);
        assert_eq!(base.view_for(&gm).unwrap(), base);
        let PropKind::Deck { cards, back, .. } = base.kind.clone() else { panic!() };
        let up = Prop { kind: PropKind::Deck { cards, back, up: true }, ..base.clone() };
        assert_eq!(up.view_for(&p).unwrap().assets(), [[2; 32], [9; 32]]);
        let image = Prop { kind: PropKind::Image { front: [5; 32], back: None, up: false, deck: None }, ..base.clone() };
        assert!(image.view_for(&p).unwrap().assets().is_empty() && image.assets() == [[5; 32]]);
        assert!(Prop { hidden: true, ..image.clone() }.view_for(&p).is_none());
        assert!(image.on(3) && !image.on(4) && Prop { page: None, ..image }.on(4));
    }
}
