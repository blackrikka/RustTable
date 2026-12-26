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
    /// 성장 판정을 할 기능으로 표시했는가 (CoC).
    #[serde(default)]
    pub mark: bool,
}

impl Field {
    pub fn new(label: &str, value: Value, roll: &str) -> Field { Field { label: label.into(), value, roll: roll.into(), mark: false } }
}

/// 시트를 보여 주는 방식.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum System {
    #[default]
    Free,
    /// 크툴루의 부름 7판.
    Coc7,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Weapon {
    pub name: String,
    /// 명중에 쓰는 기능의 칸 이름.
    pub skill: String,
    /// 피해식. `DB`는 피해 보너스로 바뀐다.
    pub damage: String,
    pub range: String,
    pub uses: String,
    pub ammo: String,
    pub malfunction: String,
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
    #[serde(default)]
    pub system: System,
    #[serde(default)]
    pub weapons: Vec<Weapon>,
}

fn gm_only() -> Control { Control::GmOnly }

impl Sheet {
    pub fn field(&self, label: &str) -> Option<&Field> { self.sections.iter().flat_map(|s| &s.fields).find(|f| f.label == label) }
    pub fn field_mut(&mut self, label: &str) -> Option<&mut Field> { self.sections.iter_mut().flat_map(|s| &mut s.fields).find(|f| f.label == label) }

    /// `from`에서 `to`로 가며 바뀐 칸만 옮긴다. 칸의 구성이 달라졌으면 통째로 바꾼다.
    pub fn shift(&mut self, from: &Sheet, to: &Sheet) {
        let shape = |s: &Sheet| s.sections.iter().map(|x| (x.title.clone(), x.fields.iter().map(|f| f.label.clone()).collect::<Vec<_>>())).collect::<Vec<_>>();
        if shape(self) != shape(to) || shape(from) != shape(to) { *self = to.clone(); return; }
        macro_rules! each { ($($f:ident)*) => { $(if from.$f != to.$f { self.$f = to.$f.clone(); })* } }
        each!(name control system weapons);
        for ((c, a), b) in self.sections.iter_mut().zip(&from.sections).zip(&to.sections) {
            for ((c, a), b) in c.fields.iter_mut().zip(&a.fields).zip(&b.fields) { if a != b { *c = b.clone(); } }
        }
    }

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
                // 시트에 없는 이름은 룸 변수일 수 있으므로 호스트가 풀게 둔다.
                None => { out.push_str(&rest[i..=end]); rest = &rest[end + 1..]; continue }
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
        if self.weapons.len() > 30 || self.weapons.iter().any(|w| [&w.name, &w.skill, &w.damage, &w.range, &w.uses, &w.ammo, &w.malfunction].iter().any(|t| long(t, 60))) { return Err("무기는 30개까지, 칸마다 60자까지 쓸 수 있습니다".into()); }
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
        let num = |l: &str, n, roll: &str| Field::new(l, Value::Number(n), roll);
        let pool = |l: &str, n| Field::new(l, Value::Pool(n, n), "");
        let text = |l: &str| Field::new(l, Value::Text(String::new()), "");
        let sec = |t: &str, fields| Section { title: t.into(), fields };
        let sheet = |name: &str, sections| Sheet { id: 0, name: name.into(), control: Control::GmOnly, sections, system: System::Free, weapons: vec![] };
        let ability = |l: &str| num(l, 10, &format!("1d20+({{{l}}}-10)/2"));
        vec![
            sheet("d20 판타지", vec![
                sec("전투", vec![pool("체력", 10), num("방어도", 10, ""), num("숙련", 2, ""), num("이니셔티브", 0, "1d20+{이니셔티브}")]),
                sec("능력치", ["근력", "민첩", "건강", "지능", "지혜", "매력"].map(ability).to_vec()),
                sec("공격", vec![Field::new("근접 공격", Value::Text("명중 굴림".into()), "1d20+({근력}-10)/2+{숙련}"), Field::new("근접 피해", Value::Text("장검 1d8".into()), "1d8+({근력}-10)/2")]),
                sec("기록", vec![text("종족과 직업"), text("소지품"), text("메모")]),
            ]),
            crate::coc::template(),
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
        assert!(s.fill("{없음}+{근력}").unwrap() == "{없음}+7" && s.fill("{근력").is_err() && s.fill("{메모}").is_err());
    }
}
