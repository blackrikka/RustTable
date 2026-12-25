//! 장면: 맵, 격자, 토큰, 벽, 조명, 그림. 호스트가 원본을 갖고, 클라이언트는 사본을 갖는다.
use crate::draw::Drawing;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub type PlayerId = u32;
pub type TokenId = u32;
pub type ItemId = u32;
/// 에셋(이미지, 소리) 내용의 BLAKE3 해시.
pub type AssetHash = [u8; 32];
pub type Pt = [f32; 2];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Player {
    pub id: PlayerId,
    pub name: String,
    pub gm: bool,
}

/// 누가 다룰 수 있는가. GM은 항상 가능하다.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Control {
    GmOnly,
    Anyone,
    /// 이름으로 지정하므로 플레이어가 재접속해도 유지된다.
    Player(String),
}

impl Control {
    pub fn allows(&self, p: &Player) -> bool {
        p.gm || match self {
            Control::GmOnly => false,
            Control::Anyone => true,
            Control::Player(n) => *n == p.name,
        }
    }
}

/// 토큰이 놓이는 층. 아래에서 위로 그린다.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Layer {
    /// 가구, 지형처럼 맵에 붙는 것. 플레이어는 보기만 한다.
    #[serde(rename = "Object")]
    Map,
    /// 누구나 옮기고 고칠 수 있다.
    #[default]
    Token,
    /// 숨겨진 적과 메모. 플레이어에게는 보내지도 않는다.
    Gm,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Token {
    pub id: TokenId,
    pub name: String,
    /// 중심 좌표 (맵 픽셀 단위).
    pub pos: Pt,
    /// 차지하는 칸 수.
    pub cells: f32,
    pub color: [u8; 3],
    pub image: Option<AssetHash>,
    /// 이 토큰의 시야를 함께 보는 사람. 옮기는 권한은 층이 정한다.
    pub control: Control,
    pub layer: Layer,
    /// 이 토큰의 눈으로 보는가. 주인의 화면에 시야가 열린다.
    pub sees: bool,
    /// 어둠 속에서도 보이는 거리 (칸).
    pub darkvision: f32,
    /// 들고 있는 빛의 거리 (칸). 0이면 없음.
    pub light: f32,
}

impl Default for Token {
    fn default() -> Self {
        Token {
            id: 0, name: "토큰".into(), pos: [0.0; 2], cells: 1.0, color: [201, 74, 48], image: None, control: Control::GmOnly,
            layer: Layer::Token, sees: true, darkvision: 0.0, light: 0.0,
        }
    }
}

impl Token {
    /// 옮기고 고칠 수 있는가.
    pub fn movable_by(&self, p: &Player) -> bool { p.gm || self.layer == Layer::Token }
    /// 이 사람의 토큰인가. 시야가 가려질 때 이 토큰의 눈으로 본다.
    pub fn owned_by(&self, p: &Player) -> bool { self.control.allows(p) }
    pub fn visible_to(&self, p: &Player) -> bool { p.gm || self.layer != Layer::Gm }
    pub fn valid(&self) -> bool {
        valid_pos(self.pos) && (0.25..=20.0).contains(&self.cells) && (0.0..=200.0).contains(&self.darkvision) && (0.0..=200.0).contains(&self.light)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MapImage {
    pub asset: AssetHash,
    pub name: String,
    pub size: [u32; 2],
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum GridKind {
    #[default]
    Square,
    /// 뾰족한 쪽이 위인 육각형. `cell`은 마주 보는 변 사이의 너비.
    Hex,
    None,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Grid {
    pub kind: GridKind,
    pub cell: f32,
    pub offset: Pt,
    pub show: bool,
    pub snap: bool,
    /// 한 칸이 나타내는 거리와 단위.
    pub scale: f32,
    pub unit: String,
}

impl Default for Grid {
    fn default() -> Self {
        Self { kind: GridKind::Square, cell: 70.0, offset: [0.0; 2], show: true, snap: true, scale: 5.0, unit: "ft".into() }
    }
}

const SQRT3: f32 = 1.732_050_8;

impl Grid {
    pub fn valid(&self) -> bool {
        (8.0..=1000.0).contains(&self.cell) && self.offset.iter().all(|v| v.is_finite() && v.abs() <= 1000.0)
            && (0.01..=10_000.0).contains(&self.scale) && self.unit.chars().count() <= 8
    }

    /// 육각 격자에서 `pos`가 속한 칸의 축 좌표.
    fn hex_at(&self, pos: Pt) -> (i32, i32) {
        let size = self.cell / SQRT3;
        let (x, y) = (pos[0] - self.offset[0], pos[1] - self.offset[1]);
        let (q, r) = ((SQRT3 / 3.0 * x - y / 3.0) / size, 2.0 / 3.0 * y / size);
        let s = -q - r;
        let (mut rq, mut rr, rs) = (q.round(), r.round(), s.round());
        let (dq, dr, ds) = ((rq - q).abs(), (rr - r).abs(), (rs - s).abs());
        if dq > dr && dq > ds { rq = -rr - rs } else if dr > ds { rr = -rq - rs }
        (rq as i32, rr as i32)
    }

    pub fn hex_center(&self, (q, r): (i32, i32)) -> Pt {
        let (q, r) = (q as f32, r as f32);
        [self.cell * (q + r / 2.0) + self.offset[0], self.cell / SQRT3 * 1.5 * r + self.offset[1]]
    }

    /// 토큰 중심을 칸에 맞춘다. 사각 격자에서 홀수 칸은 칸의 중앙에, 짝수 칸은 격자 교차점에 놓는다.
    pub fn snap(&self, pos: Pt, cells: f32) -> Pt {
        match self.kind {
            GridKind::None => pos,
            GridKind::Hex => self.hex_center(self.hex_at(pos)),
            GridKind::Square => {
                let even = cells >= 2.0 && (cells.round() as i32) % 2 == 0;
                std::array::from_fn(|i| {
                    let v = (pos[i] - self.offset[i]) / self.cell;
                    let s = if even { v.round() } else { v.floor() + 0.5 };
                    s * self.cell + self.offset[i]
                })
            }
        }
    }

    /// 두 지점 사이의 칸 수. 사각 격자에서는 대각선도 1칸으로 센다.
    pub fn distance(&self, a: Pt, b: Pt) -> f32 {
        match self.kind {
            GridKind::Square => {
                let c = |p: Pt, i: usize| ((p[i] - self.offset[i]) / self.cell).floor();
                (c(a, 0) - c(b, 0)).abs().max((c(a, 1) - c(b, 1)).abs())
            }
            GridKind::Hex => {
                let (a, b) = (self.hex_at(a), self.hex_at(b));
                let (dq, dr) = (a.0 - b.0, a.1 - b.1);
                ((dq.abs() + dr.abs() + (dq + dr).abs()) / 2) as f32
            }
            GridKind::None => (a[0] - b[0]).hypot(a[1] - b[1]) / self.cell,
        }
    }

    pub fn label(&self, cells: f32) -> String {
        let d = (cells * self.scale * 10.0).round() / 10.0;
        format!("{d}{}", self.unit)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum WallKind { Wall, Door { open: bool }, Window }

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Wall { pub a: Pt, pub b: Pt, pub kind: WallKind }

impl Wall {
    pub fn blocks_sight(&self) -> bool { matches!(self.kind, WallKind::Wall | WallKind::Door { open: false }) }
    pub fn blocks_move(&self) -> bool { self.kind != WallKind::Door { open: true } }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Light { pub pos: Pt, /** 칸 */ pub radius: f32, pub color: [u8; 3] }

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Weather {
    #[default]
    Clear,
    Rain,
    Snow,
    Fog,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Scene {
    pub name: String,
    pub map: Option<MapImage>,
    pub grid: Grid,
    pub tokens: BTreeMap<TokenId, Token>,
    pub walls: BTreeMap<ItemId, Wall>,
    pub lights: BTreeMap<ItemId, Light>,
    pub drawings: BTreeMap<ItemId, Drawing>,
    /// 켜면 플레이어는 자기 토큰이 보는 곳만 본다.
    pub fog: bool,
    /// 장면 전체가 밝은가. 끄면 빛과 암시야가 닿는 곳만 보인다.
    pub daylight: bool,
    pub weather: Weather,
    /// 맵의 폭과 높이 (기본 단위). 0이면 아직 정하지 않은 옛 장면이다.
    pub size: [f32; 2],
    /// 기본 단위 하나의 맵 픽셀 수.
    pub unit: f32,
    /// 이미지의 비율을 지키면서 맵을 채우고 남는 곳을 자른다. 끄면 맵 크기에 맞춰 늘인다.
    pub trim: bool,
    /// 맵 밖까지 화면 전체를 채우는 그림.
    pub background: Option<MapImage>,
}

pub const DEFAULT_SIZE: [f32; 2] = [64.0, 36.0];

/// 맵 설정과 분위기. 한꺼번에 주고받는다.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Setup {
    pub map: Option<MapImage>,
    pub background: Option<MapImage>,
    pub size: [f32; 2],
    pub unit: f32,
    pub trim: bool,
    pub grid: Grid,
    pub fog: bool,
    pub daylight: bool,
    pub weather: Weather,
}

impl Setup {
    pub fn valid(&self) -> bool {
        self.size.iter().all(|s| (1.0..=1000.0).contains(s)) && (4.0..=1000.0).contains(&self.unit) && self.size.iter().all(|s| s * self.unit <= MAX_COORD) && self.grid.valid()
            && [&self.map, &self.background].into_iter().flatten().all(|m| m.size.iter().all(|s| (1..=20_000).contains(s)))
    }
    /// 그림의 원래 크기를 맵 크기로 삼는다.
    pub fn fit_image(&mut self) {
        if let Some(m) = &self.map { self.size = m.size.map(|s| (s as f32 / self.unit).clamp(1.0, 1000.0)); }
    }
}

impl Scene {
    pub fn named(name: &str) -> Self { Scene { name: name.into(), daylight: true, size: DEFAULT_SIZE, unit: Grid::default().cell, trim: true, ..Default::default() } }

    /// 맵의 크기 (맵 픽셀).
    pub fn extent(&self) -> [f32; 2] { self.size.map(|s| s * self.unit) }

    pub fn setup(&self) -> Setup {
        Setup { map: self.map.clone(), background: self.background.clone(), size: self.size, unit: self.unit, trim: self.trim, grid: self.grid.clone(), fog: self.fog, daylight: self.daylight, weather: self.weather }
    }
    pub fn set_setup(&mut self, s: Setup) {
        (self.map, self.background, self.size, self.unit, self.trim) = (s.map, s.background, s.size, s.unit, s.trim);
        (self.grid, self.fog, self.daylight, self.weather) = (s.grid, s.fog, s.daylight, s.weather);
    }

    /// 크기가 없던 옛 장면은 그림의 크기를 그대로 맵 크기로 삼는다. 좌표는 바뀌지 않는다.
    pub fn upgrade(&mut self) {
        if self.unit < 4.0 { self.unit = self.grid.cell.clamp(8.0, 1000.0); }
        if self.size.iter().any(|s| *s < 1.0) {
            let mut s = self.setup();
            s.size = DEFAULT_SIZE;
            s.fit_image();
            self.size = s.size;
        }
    }

    /// 두 지점 사이를 벽이 막는가.
    pub fn move_blocked(&self, a: Pt, b: Pt) -> bool {
        self.walls.values().any(|w| w.blocks_move() && crate::sight::crosses(a, b, w.a, w.b))
    }

    pub fn assets(&self) -> impl Iterator<Item = AssetHash> + '_ {
        self.map.iter().chain(&self.background).map(|m| m.asset).chain(self.tokens.values().filter_map(|t| t.image))
    }

    /// 이 사람에게 보내도 되는 부분만 남긴다.
    pub fn view_for(&self, p: &Player) -> Scene {
        let mut s = self.clone();
        s.tokens.retain(|_, t| t.visible_to(p));
        s.drawings.retain(|_, d| p.gm || d.layer != Layer::Gm);
        s
    }
}

pub const MAX_COORD: f32 = 100_000.0;

pub fn valid_pos(p: Pt) -> bool {
    p.iter().all(|v| v.is_finite() && v.abs() <= MAX_COORD)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn square_snap() {
        let g = Grid { cell: 50.0, offset: [10.0, 0.0], ..Default::default() };
        assert_eq!(g.snap([70.0, 60.0], 1.0), [85.0, 75.0]);
        assert_eq!(g.snap([70.0, 60.0], 2.0), [60.0, 50.0]);
        assert_eq!(g.snap([70.0, 60.0], 0.5), [85.0, 75.0]);
        assert_eq!(g.snap([-5.0, -5.0], 1.0), [-15.0, -25.0]);
    }

    #[test]
    fn hex_snap_picks_nearest_center() {
        let g = Grid { kind: GridKind::Hex, cell: 60.0, offset: [7.0, -3.0], ..Default::default() };
        for i in 0..400 {
            let p = [(i * 37 % 500) as f32 - 250.0, (i * 91 % 500) as f32 - 250.0];
            let c = g.snap(p, 1.0);
            let d = |c: Pt| (c[0] - p[0]).hypot(c[1] - p[1]);
            for q in -8..8 { for r in -8..8 { assert!(d(c) <= d(g.hex_center((q, r))) + 0.01, "{p:?}"); } }
            assert_eq!(g.distance(p, c), 0.0);
        }
        assert_eq!(g.distance(g.hex_center((0, 0)), g.hex_center((2, -1))), 2.0);
        assert_eq!(g.distance(g.hex_center((0, 0)), g.hex_center((2, 1))), 3.0);
    }

    #[test]
    fn old_scenes_keep_their_size() {
        let mut s: Scene = serde_json::from_str(r#"{"name":"옛","map":{"asset":[0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0],"name":"m","size":[1400,700]},"grid":{"kind":"Square","cell":50,"offset":[0,0],"show":true,"snap":true,"scale":5,"unit":"ft"}}"#).unwrap();
        s.upgrade();
        assert_eq!((s.unit, s.size, s.extent()), (50.0, [28.0, 14.0], [1400.0, 700.0]));
        let n = Scene::named("새");
        assert!(n.size == [64.0, 36.0] && n.setup().valid());
        let mut u = n.setup();
        u.size = [0.0, 3.0];
        assert!(!u.valid());
        let mut c = n.clone();
        c.set_setup(s.setup());
        assert_eq!(c.setup(), s.setup());
    }

    #[test]
    fn distances() {
        let g = Grid { cell: 50.0, ..Default::default() };
        assert_eq!(g.distance([25.0, 25.0], [175.0, 75.0]), 3.0);
        assert_eq!(g.label(3.0), "15ft");
        let g = Grid { kind: GridKind::None, cell: 50.0, scale: 1.5, unit: "m".into(), ..Default::default() };
        assert_eq!(g.label(g.distance([0.0, 0.0], [30.0, 40.0])), "1.5m");
    }

    #[test]
    fn walls_doors_windows_block_movement() {
        let mut s = Scene::named("x");
        let mut put = |kind| { s.walls.insert(1, Wall { a: [10.0, -10.0], b: [10.0, 10.0], kind }); s.move_blocked([0.0, 0.0], [20.0, 0.0]) };
        assert!(put(WallKind::Wall) && put(WallKind::Window) && put(WallKind::Door { open: false }));
        assert!(!put(WallKind::Door { open: true }));
    }
}
