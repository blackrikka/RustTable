//! 그림판: 붓, 도형, 문질러 지우기.
use crate::{sight, table::{valid_pos, Layer, Pt}};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Shape {
    Free(Vec<Pt>),
    Circle { center: Pt, edge: Pt },
    /// 길이만큼 벌어지는 원뿔 (끝 폭 = 길이).
    Cone { from: Pt, to: Pt },
    Line { from: Pt, to: Pt },
    Rect { from: Pt, to: Pt },
}

pub const MAX_STROKE: usize = 500;

fn dist(a: Pt, b: Pt) -> f32 { (a[0] - b[0]).hypot(a[1] - b[1]) }

impl Shape {
    pub fn points(&self) -> Vec<Pt> {
        match self {
            Shape::Free(p) => p.clone(),
            Shape::Circle { center: a, edge: b } | Shape::Cone { from: a, to: b } | Shape::Line { from: a, to: b } | Shape::Rect { from: a, to: b } => vec![*a, *b],
        }
    }
    pub fn valid(&self) -> bool {
        let p = self.points();
        (2..=MAX_STROKE).contains(&p.len()) && p.iter().all(|p| valid_pos(*p))
    }
    /// 안을 채울 수 있는 도형인가.
    pub fn closed(&self) -> bool { !matches!(self, Shape::Free(_) | Shape::Line { .. }) }
    /// 원뿔의 세 꼭짓점.
    pub fn cone(from: Pt, to: Pt) -> [Pt; 3] {
        let (dx, dy) = (to[0] - from[0], to[1] - from[1]);
        [from, [to[0] - dy * 0.5, to[1] + dx * 0.5], [to[0] + dy * 0.5, to[1] - dx * 0.5]]
    }
    /// 테두리를 잇는 점들. 닫힌 도형은 처음 점으로 돌아온다.
    pub fn outline(&self) -> Vec<Pt> {
        match self {
            Shape::Free(p) => p.clone(),
            Shape::Line { from, to } => vec![*from, *to],
            Shape::Circle { center, edge } => {
                let r = dist(*center, *edge);
                (0..=72).map(|i| { let a = i as f32 / 72.0 * std::f32::consts::TAU; [center[0] + r * a.cos(), center[1] + r * a.sin()] }).collect()
            }
            Shape::Cone { from, to } => { let c = Shape::cone(*from, *to); vec![c[0], c[1], c[2], c[0]] }
            Shape::Rect { from: a, to: b } => vec![*a, [b[0], a[1]], *b, [a[0], b[1]], *a],
        }
    }
    pub fn shifted(&self, d: Pt) -> Shape {
        let m = |p: &Pt| [p[0] + d[0], p[1] + d[1]];
        match self {
            Shape::Free(p) => Shape::Free(p.iter().map(m).collect()),
            Shape::Circle { center, edge } => Shape::Circle { center: m(center), edge: m(edge) },
            Shape::Cone { from, to } => Shape::Cone { from: m(from), to: m(to) },
            Shape::Line { from, to } => Shape::Line { from: m(from), to: m(to) },
            Shape::Rect { from, to } => Shape::Rect { from: m(from), to: m(to) },
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Brush {
    #[default]
    Pen,
    /// 넓고 비치는 형광펜.
    Marker,
    /// 가장자리가 번지는 에어브러시.
    Air,
    /// 거친 분필.
    Chalk,
    Dashed,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Drawing {
    pub owner: String,
    pub color: [u8; 3],
    pub shape: Shape,
    #[serde(default)]
    pub layer: Layer,
    #[serde(default)]
    pub brush: Brush,
    /// 선 굵기 (맵 픽셀).
    #[serde(default = "old_width")]
    pub width: f32,
    #[serde(default = "one")]
    pub opacity: f32,
    /// 안쪽을 채우는 진하기. 0이면 비운다.
    #[serde(default = "old_fill")]
    pub fill: f32,
    /// 테두리를 그리는가. 테두리만 지운 도형은 안쪽만 남는다.
    #[serde(default = "yes")]
    pub line: bool,
    /// 점마다 남은 진하기. 비어 있으면 모두 온전하다.
    #[serde(default)]
    pub fade: Vec<f32>,
    /// 같은 층의 그림 안에서 클수록 위.
    #[serde(default)]
    pub order: i32,
}

fn old_width() -> f32 { 4.0 }
fn old_fill() -> f32 { 0.28 }
fn one() -> f32 { 1.0 }
fn yes() -> bool { true }

impl Drawing {
    pub fn new(shape: Shape, color: [u8; 3]) -> Drawing {
        Drawing { owner: String::new(), color, shape, layer: Layer::Token, brush: Brush::Pen, width: old_width(), opacity: 1.0, fill: 0.0, line: true, fade: vec![], order: 0 }
    }
    pub fn valid(&self) -> bool {
        self.shape.valid() && (0.1..=2000.0).contains(&self.width) && (0.0..=1.0).contains(&self.opacity) && (0.0..=1.0).contains(&self.fill)
            && (self.fade.is_empty() || (self.fade.len() == self.shape.points().len() && self.fade.iter().all(|f| (0.0..=1.0).contains(f))))
    }

    fn contains(&self, p: Pt) -> bool {
        let o = self.shape.outline();
        self.shape.closed() && o.windows(2).filter(|w| (w[0][1] > p[1]) != (w[1][1] > p[1]) && p[0] < (w[1][0] - w[0][0]) * (p[1] - w[0][1]) / (w[1][1] - w[0][1]) + w[0][0]).count() % 2 == 1
    }

    /// `p`에서 `d` 안에 이 그림이 있는가.
    pub fn touches(&self, p: Pt, d: f32) -> bool {
        let d = d.max(self.width * 0.5);
        (self.fill > 0.0 && self.contains(p)) || (self.line && self.shape.outline().windows(2).any(|w| sight::near_segment(p, w[0], w[1], d)))
    }

    /// 지우개로 문지른 뒤 남는 그림들. 닿지 않았으면 `None`.
    /// 선은 닿은 곳만 옅어지다가 끊기고, 채운 안쪽은 전체가 옅어진다.
    pub fn rub(&self, path: &[Pt], radius: f32, strength: f32) -> Option<Vec<Drawing>> {
        const GONE: f32 = 0.06;
        let reach = radius.max(self.width * 0.3);
        let keep = 1.0 - strength.clamp(0.0, 1.0);
        let on_path = |p: Pt| match path {
            [one] => dist(p, *one) <= reach,
            _ => path.windows(2).any(|w| sight::near_segment(p, w[0], w[1], reach)),
        };
        let outline = self.shape.outline();
        let bounds = |v: &[Pt]| v.iter().fold([f32::MAX, f32::MAX, f32::MIN, f32::MIN], |b, p| [b[0].min(p[0]), b[1].min(p[1]), b[2].max(p[0]), b[3].max(p[1])]);
        let (a, b) = (bounds(&outline), bounds(path));
        if a[0] > b[2] + reach || b[0] > a[2] + reach || a[1] > b[3] + reach || b[1] > a[3] + reach { return None; }

        let inside = self.fill > 0.0 && path.iter().any(|p| self.contains(*p));
        let mut hit = false;
        let mut runs: Vec<(Vec<Pt>, Vec<f32>)> = vec![];
        if self.line {
            // 점이 성긴 선도 지우개 자리만 지워지도록 먼저 잘게 나눈다.
            let step = (reach * 0.4).max(1.0);
            let mut pts: Vec<(Pt, f32)> = vec![];
            for (i, w) in outline.windows(2).enumerate() {
                let f = self.fade.get(i).copied().unwrap_or(1.0);
                pts.push((w[0], f));
                let len = dist(w[0], w[1]);
                let n = ((len / step) as usize).min(400);
                let (sa, sb) = (bounds(w), b);
                if sa[0] > sb[2] + reach || sb[0] > sa[2] + reach || sa[1] > sb[3] + reach || sb[1] > sa[3] + reach { continue; }
                for k in 1..n { let t = k as f32 / n as f32; pts.push(([w[0][0] + (w[1][0] - w[0][0]) * t, w[0][1] + (w[1][1] - w[0][1]) * t], f)); }
            }
            pts.push((*outline.last()?, self.fade.last().copied().unwrap_or(1.0)));
            let mut run = (vec![], vec![]);
            for (p, mut f) in pts {
                if on_path(p) { hit = true; f *= keep; }
                if f < GONE {
                    if run.0.len() > 1 { runs.push(std::mem::take(&mut run)); } else { run = (vec![], vec![]); }
                    continue;
                }
                run.0.push(p);
                run.1.push(f);
                if run.0.len() == MAX_STROKE { runs.push(run); run = (vec![p], vec![f]); }
            }
            if run.0.len() > 1 { runs.push(run); }
        }
        if !hit && !inside { return None; }
        let mut out = vec![];
        let fill = if inside { self.fill * keep } else { self.fill };
        if self.shape.closed() && fill >= 0.02 { out.push(Drawing { fill, line: self.line && !hit, ..self.clone() }); }
        if hit || !self.shape.closed() {
            out.extend(runs.into_iter().map(|(p, f)| Drawing { shape: Shape::Free(p), fill: 0.0, fade: if f.iter().all(|f| *f >= 1.0) { vec![] } else { f }, ..self.clone() }));
        } else if fill < 0.02 {
            out.push(Drawing { fill: 0.0, ..self.clone() });
        }
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line() -> Drawing { Drawing { width: 2.0, ..Drawing::new(Shape::Line { from: [0.0, 0.0], to: [100.0, 0.0] }, [0; 3]) } }

    #[test]
    fn rubbing_cuts_or_fades_only_what_it_touches() {
        let d = line();
        assert!(d.rub(&[[50.0, 40.0]], 10.0, 1.0).is_none());
        let v = d.rub(&[[50.0, -20.0], [50.0, 20.0]], 10.0, 1.0).unwrap();
        assert_eq!(v.len(), 2);
        let end = |d: &Drawing| *d.shape.points().last().unwrap();
        assert!((30.0..=41.0).contains(&end(&v[0])[0]) && v[1].shape.points()[0][0] >= 59.0 && end(&v[1]) == [100.0, 0.0]);
        assert!(v.iter().all(|d| d.valid() && d.fade.is_empty()));
        // 반만 지우면 끊기지 않고 옅어지며, 여러 번 문지르면 끊긴다.
        let mut v = d.rub(&[[50.0, 0.0]], 10.0, 0.5).unwrap();
        assert_eq!(v.len(), 1);
        let f = |d: &Drawing| d.fade.iter().cloned().fold(1.0, f32::min);
        assert!(f(&v[0]) == 0.5 && v[0].fade[0] == 1.0 && v[0].valid());
        for _ in 0..4 { v = v.iter().flat_map(|d| d.rub(&[[50.0, 0.0]], 10.0, 0.5).unwrap_or(vec![d.clone()])).collect(); }
        assert_eq!(v.len(), 2);
        // 선 전체를 지우면 아무것도 남지 않는다.
        assert!(d.rub(&[[0.0, 0.0], [100.0, 0.0]], 5.0, 1.0).unwrap().is_empty());
    }

    #[test]
    fn filled_shapes_fade_and_lose_their_edge() {
        let c = Drawing { fill: 0.4, ..Drawing::new(Shape::Rect { from: [0.0, 0.0], to: [100.0, 100.0] }, [0; 3]) };
        assert!(c.touches([50.0, 50.0], 1.0) && !c.touches([150.0, 50.0], 1.0));
        let v = c.rub(&[[50.0, 50.0]], 5.0, 0.5).unwrap();
        assert!(v.len() == 1 && v[0].line && (v[0].fill - 0.2).abs() < 0.001);
        let v = c.rub(&[[50.0, 0.0]], 5.0, 1.0).unwrap();
        assert!(v.iter().any(|d| !d.line && d.fill > 0.0) || v.len() >= 2);
        let empty = Drawing { fill: 0.0, ..c.clone() };
        assert!(!empty.touches([50.0, 50.0], 1.0) && empty.rub(&[[50.0, 50.0]], 5.0, 1.0).is_none());
        let v = c.rub(&[[50.0, 50.0]], 5.0, 1.0).unwrap();
        assert!(v.len() == 1 && v[0].fill == 0.0 && v[0].line);
        assert_eq!(c.shape.shifted([5.0, 1.0]), Shape::Rect { from: [5.0, 1.0], to: [105.0, 101.0] });
    }

    #[test]
    fn old_drawings_still_open() {
        let d: Drawing = serde_json::from_str(r#"{"owner":"리아","color":[1,2,3],"shape":{"Circle":{"center":[0,0],"edge":[5,0]}}}"#).unwrap();
        assert!(d.valid() && d.line && d.fill > 0.0 && d.layer == Layer::Token);
    }
}
