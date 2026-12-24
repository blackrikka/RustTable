//! Universal VTT(`.dd2vtt`, `.uvtt`, `.df2vtt`) 읽기.
use crate::table::*;
use base64::Engine;
use serde::Deserialize;

#[derive(Deserialize)]
struct File {
    resolution: Resolution,
    #[serde(default)] line_of_sight: Vec<Vec<P>>,
    #[serde(default)] objects_line_of_sight: Vec<Vec<P>>,
    #[serde(default)] portals: Vec<Portal>,
    #[serde(default)] lights: Vec<L>,
    image: String,
}
#[derive(Deserialize)]
struct Resolution { #[serde(default)] map_origin: P, pixels_per_grid: f32 }
#[derive(Deserialize, Clone, Copy, Default)]
struct P { x: f32, y: f32 }
#[derive(Deserialize)]
struct Portal { bounds: Vec<P>, #[serde(default = "yes")] closed: bool }
#[derive(Deserialize)]
struct L { position: P, range: f32, #[serde(default)] color: String }
fn yes() -> bool { true }

/// 맵 이미지 바이트와, 벽·문·조명이 채워진 장면을 돌려준다. 장면의 `map`은 비어 있다.
pub fn parse(json: &str) -> Result<(Vec<u8>, Scene), String> {
    let f: File = serde_json::from_str(json).map_err(|e| format!("Universal VTT 파일이 아닙니다: {e}"))?;
    let ppg = f.resolution.pixels_per_grid;
    if !(8.0..=1000.0).contains(&ppg) { return Err("한 칸 크기가 올바르지 않습니다".into()); }
    let b64: String = f.image.rsplit(',').next().unwrap_or_default().split_whitespace().collect();
    let image = base64::engine::general_purpose::STANDARD.decode(b64).map_err(|_| "맵 이미지를 읽을 수 없습니다")?;
    // 좌표는 칸 단위이고, 맵의 일부만 내보낸 파일은 원점이 0이 아니다.
    let o = f.resolution.map_origin;
    let px = |p: P| [(p.x - o.x) * ppg, (p.y - o.y) * ppg];
    let mut s = Scene::named("");
    s.grid.cell = ppg;
    // 문과 조명이 있는 맵은 시야를 쓰려고 만든 것이다.
    s.fog = !f.line_of_sight.is_empty();
    let mut id = 0;
    let mut add = |a: Pt, b: Pt, kind| if valid_pos(a) && valid_pos(b) && a != b { id += 1; s.walls.insert(id, Wall { a, b, kind }); };
    for line in f.line_of_sight.iter().chain(&f.objects_line_of_sight) {
        for w in line.windows(2) { add(px(w[0]), px(w[1]), WallKind::Wall); }
    }
    for p in &f.portals {
        if let [a, b] = p.bounds[..] { add(px(a), px(b), WallKind::Door { open: !p.closed }); }
    }
    for (i, l) in f.lights.iter().enumerate() {
        // 색은 AARRGGBB.
        let hex = l.color.trim_start_matches('#');
        let rgb = hex.get(hex.len().saturating_sub(6)..).and_then(|h| u32::from_str_radix(h, 16).ok()).unwrap_or(0xffe0b0);
        let pos = px(l.position);
        if valid_pos(pos) && l.range > 0.0 {
            s.lights.insert(i as ItemId + 1, Light { pos, radius: l.range.min(200.0), color: [(rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8] });
        }
    }
    Ok((image, s))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reads_walls_doors_lights_with_origin() {
        let j = r#"{"format":0.3,"resolution":{"map_origin":{"x":1,"y":2},"map_size":{"x":4,"y":4},"pixels_per_grid":50},
          "line_of_sight":[[{"x":1,"y":2},{"x":3,"y":2},{"x":3,"y":4}]],
          "portals":[{"position":{"x":3,"y":4.5},"bounds":[{"x":3,"y":4},{"x":3,"y":5}],"rotation":0,"closed":true,"freestanding":false}],
          "lights":[{"position":{"x":2,"y":3},"range":4,"intensity":1,"color":"ffff8040","shadows":true}],
          "image":"aGVsbG8="}"#;
        let (img, s) = parse(j).unwrap();
        assert_eq!(img, b"hello");
        assert_eq!(s.walls.len(), 3);
        assert_eq!((s.walls[&2].a, s.walls[&2].b), ([100.0, 0.0], [100.0, 100.0]));
        assert_eq!(s.walls[&3].kind, WallKind::Door { open: false });
        assert_eq!(s.lights[&1], Light { pos: [50.0, 50.0], radius: 4.0, color: [255, 128, 64] });
        assert!(s.fog && s.grid.cell == 50.0);
        assert!(parse("{}").is_err());
    }
}
