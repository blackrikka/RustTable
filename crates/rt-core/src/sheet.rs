//! 룰에 매이지 않는 캐릭터 시트. 칸의 구성 자체가 데이터라서 JSON으로 주고받을 수 있다.
use crate::table::{Control, ItemId};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Value {
    Number(i64),
    /// 현재값과 최댓값 (체력, 마력).
    Pool(i64, i64),
    Text(String),
    Check(bool),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Field {
    pub label: String,
    pub value: Value,
    /// 누르면 굴릴 식. `{칸 이름}`은 그 칸의 값으로 바뀐다.
    #[serde(default)]
    pub roll: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Section { pub title: String, pub fields: Vec<Field> }

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Sheet {
    #[serde(default)]
    pub id: ItemId,
    pub name: String,
    #[serde(default = "gm_only")]
    pub control: Control,
    pub sections: Vec<Section>,
}

fn gm_only() -> Control { Control::GmOnly }

impl Sheet {
    pub fn field(&self, label: &str) -> Option<&Field> { self.sections.iter().flat_map(|s| &s.fields).find(|f| f.label == label) }
    pub fn field_mut(&mut self, label: &str) -> Option<&mut Field> { self.sections.iter_mut().flat_map(|s| &mut s.fields).find(|f| f.label == label) }

    /// 굴림식의 `{칸 이름}`을 값으로 바꾼다.
    pub fn fill(&self, expr: &str) -> Result<String, String> {
        let mut out = String::new();
        let mut rest = expr;
        while let Some(i) = rest.find('{') {
            out.push_str(&rest[..i]);
            let end = rest[i..].find('}').ok_or("굴림식에 닫는 중괄호 }가 없습니다")? + i;
            let name = rest[i + 1..end].trim();
            let v = match self.field(name).map(|f| &f.value) {
                Some(Value::Number(n)) | Some(Value::Pool(n, _)) => *n,
                Some(Value::Check(b)) => *b as i64,
                Some(Value::Text(_)) => return Err(format!("'{name}' 칸은 글자라서 굴림에 쓸 수 없습니다")),
                None => return Err(format!("시트에 '{name}' 칸이 없습니다")),
            };
            out.push_str(&if v < 0 { format!("({v})") } else { v.to_string() });
            rest = &rest[end + 1..];
        }
        Ok(out + rest)
    }

    pub fn check(&self) -> Result<(), String> {
        let long = |s: &str, n: usize| s.chars().count() > n;
        let fields = self.sections.iter().map(|s| s.fields.len()).sum::<usize>();
        if self.name.trim().is_empty() || long(&self.name, 40) { return Err("시트 이름은 1~40자여야 합니다".into()); }
        if self.sections.len() > 40 || fields > 400 { return Err("시트가 너무 큽니다 (묶음 40개, 칸 400개까지)".into()); }
        for s in &self.sections {
            if long(&s.title, 40) || s.fields.iter().any(|f| long(&f.label, 40) || long(&f.roll, 200) || !f.value.ok()) {
                return Err("시트에 너무 긴 글이나 큰 수가 있습니다".into());
            }
        }
        Ok(())
    }

    pub fn from_json(s: &str) -> Result<Sheet, String> {
        let s: Sheet = serde_json::from_str(s).map_err(|e| format!("시트 파일을 읽을 수 없습니다: {e}"))?;
        s.check().map(|_| s)
    }
    pub fn to_json(&self) -> String { serde_json::to_string_pretty(self).unwrap_or_default() }

    /// 처음 고를 수 있는 양식.
    pub fn templates() -> Vec<Sheet> {
        let num = |l: &str, n, roll: &str| Field { label: l.into(), value: Value::Number(n), roll: roll.into() };
        let pool = |l: &str, n| Field { label: l.into(), value: Value::Pool(n, n), roll: String::new() };
        let text = |l: &str| Field { label: l.into(), value: Value::Text(String::new()), roll: String::new() };
        let sec = |t: &str, fields| Section { title: t.into(), fields };
        let sheet = |name: &str, sections| Sheet { id: 0, name: name.into(), control: Control::GmOnly, sections };
        let ability = |l: &str| num(l, 10, &format!("1d20+({{{l}}}-10)/2"));
        let percent = |l: &str, n| num(l, n, &format!("1d100<={{{l}}}"));
        vec![
            sheet("d20 판타지", vec![
                sec("전투", vec![pool("체력", 10), num("방어도", 10, ""), num("숙련", 2, ""), num("이니셔티브", 0, "1d20+{이니셔티브}")]),
                sec("능력치", ["근력", "민첩", "건강", "지능", "지혜", "매력"].map(ability).to_vec()),
                sec("공격", vec![Field { label: "근접 공격".into(), value: Value::Text("명중 굴림".into()), roll: "1d20+({근력}-10)/2+{숙련}".into() }, Field { label: "근접 피해".into(), value: Value::Text("장검 1d8".into()), roll: "1d8+({근력}-10)/2".into() }]),
                sec("기록", vec![text("종족과 직업"), text("소지품"), text("메모")]),
            ]),
            sheet("d100 조사", vec![
                sec("상태", vec![pool("체력", 10), pool("이성", 50), pool("마력", 10), percent("행운", 50)]),
                sec("특성", [("근력", 50), ("건강", 50), ("민첩", 50), ("지능", 50), ("정신", 50), ("외모", 50), ("교육", 50)].map(|(l, n)| percent(l, n)).to_vec()),
                sec("기능", [("관찰력", 25), ("듣기", 20), ("자료조사", 20), ("심리학", 10), ("은밀행동", 20), ("격투", 25)].map(|(l, n)| percent(l, n)).to_vec()),
                sec("기록", vec![text("직업"), text("소지품"), text("메모")]),
            ]),
            sheet("빈 시트", vec![sec("기본", vec![num("수치", 0, "")])]),
        ]
    }
}

impl Value {
    pub fn ok(&self) -> bool {
        let n = |v: i64| v.abs() <= 1_000_000;
        match self { Value::Number(a) => n(*a), Value::Pool(a, b) => n(*a) && n(*b), Value::Text(t) => t.chars().count() <= 4000, Value::Check(_) => true }
    }
    pub fn same_kind(&self, o: &Value) -> bool { std::mem::discriminant(self) == std::mem::discriminant(o) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::SeedableRng;

    #[test]
    fn every_template_roll_works_and_survives_json() {
        let mut rng = rand::rngs::StdRng::seed_from_u64(1);
        for t in Sheet::templates() {
            assert_eq!(Sheet::from_json(&t.to_json()).unwrap(), t);
            for f in t.sections.iter().flat_map(|s| &s.fields).filter(|f| !f.roll.is_empty()) {
                crate::dice::roll(&t.fill(&f.roll).unwrap(), &mut rng).unwrap();
            }
        }
    }

    #[test]
    fn fill_replaces_values() {
        let mut s = Sheet::templates().remove(0);
        s.field_mut("근력").unwrap().value = Value::Number(7);
        s.field_mut("숙련").unwrap().value = Value::Number(-1);
        assert_eq!(s.fill("1d20+({근력}-10)/2+{숙련}").unwrap(), "1d20+(7-10)/2+(-1)");
        assert_eq!(s.fill("{체력}").unwrap(), "10");
        assert!(s.fill("{없음}").is_err() && s.fill("{근력").is_err() && s.fill("{메모}").is_err());
    }
}
