//! 세션 전체가 함께 쓰는 것: 룸 변수, 확장의 상태, 플레이어 권한.
use crate::table::{Control, ItemId, Player};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum VarValue { Number(f64), Text(String), Bool(bool) }

impl VarValue {
    pub fn ok(&self) -> bool { match self { VarValue::Number(n) => n.is_finite() && n.abs() <= 1e12, VarValue::Text(t) => t.chars().count() <= 500, VarValue::Bool(_) => true } }
    pub fn same_kind(&self, o: &VarValue) -> bool { std::mem::discriminant(self) == std::mem::discriminant(o) }
    pub fn show(&self) -> String {
        match self { VarValue::Number(n) => format!("{n}"), VarValue::Text(t) => t.clone(), VarValue::Bool(b) => if *b { "참" } else { "거짓" }.into() }
    }
}

/// 룸 변수 하나. 읽고 쓸 수 있는 사람을 따로 정한다. 쓸 수 있으면 읽을 수도 있다.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RoomVar { pub id: ItemId, pub name: String, pub value: VarValue, pub read: Control, pub write: Control }

impl RoomVar {
    pub fn check(&self) -> Result<(), String> {
        let n = self.name.trim();
        if n.is_empty() || n.chars().count() > 30 { return Err("변수 이름은 1~30자여야 합니다".into()); }
        if n != self.name || n.contains(['{', '}']) { return Err("변수 이름에 중괄호나 앞뒤 공백을 쓸 수 없습니다".into()); }
        if !self.value.ok() { return Err("변수 값이 너무 길거나 큽니다".into()); }
        Ok(())
    }
    pub fn readable_by(&self, p: &Player) -> bool { self.read.allows(p) || self.write.allows(p) }
    /// 볼 수 없는 사람에게는 있다는 것도 알리지 않고, 다른 누가 볼 수 있는지도 빼고 준다.
    pub fn view_for(&self, p: &Player) -> Option<RoomVar> {
        if p.gm { return Some(self.clone()); }
        let mine = |c: &Control| if c.allows(p) { Control::Anyone } else { Control::GmOnly };
        self.readable_by(p).then(|| RoomVar { read: mine(&self.read), write: mine(&self.write), ..self.clone() })
    }
}

/// 굴림식의 `{이름}`을 변수 값으로 바꾼다. 볼 수 없는 변수는 없는 것으로 친다.
pub fn fill_vars<'a>(expr: &str, vars: impl Iterator<Item = &'a RoomVar> + Clone, p: &Player) -> Result<String, String> {
    let mut out = String::new();
    let mut rest = expr;
    while let Some(i) = rest.find('{') {
        out.push_str(&rest[..i]);
        let end = rest[i..].find('}').ok_or("굴림식에 닫는 중괄호 }가 없습니다")? + i;
        let name = rest[i + 1..end].trim();
        let v = vars.clone().find(|v| v.name == name && v.readable_by(p)).ok_or_else(|| format!("'{name}' 칸이나 룸 변수가 없습니다"))?;
        let n = match &v.value { VarValue::Number(n) => n.round() as i64, VarValue::Bool(b) => *b as i64, VarValue::Text(_) => return Err(format!("'{name}' 변수는 글자라서 굴림에 쓸 수 없습니다")) };
        out.push_str(&if n < 0 { format!("({n})") } else { n.to_string() });
        rest = &rest[end + 1..];
    }
    Ok(out + rest)
}

/// 확장 하나의 켜짐과 설정. 모르는 확장의 것도 지우지 않고 들고 있는다.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ExtState { pub on: bool, #[serde(default)] pub config: BTreeMap<String, VarValue> }

/// 플레이어에게 허락한 일.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Rules { /** 그림, 글, 핀을 놓는다 */ pub draw: bool, /** 공용 에셋에 올린다 */ pub upload: bool, /** 핑을 찍는다 */ pub ping: bool }
impl Default for Rules { fn default() -> Self { Rules { draw: true, upload: true, ping: true } } }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_variables_stay_hidden() {
        let p = Player { id: 1, name: "리아".into(), gm: false };
        let gm = Player { gm: true, ..p.clone() };
        let v = |name: &str, value, read, write| RoomVar { id: 1, name: name.into(), value, read, write };
        let all = [v("독", VarValue::Number(-3.0), Control::Anyone, Control::GmOnly), v("배신자", VarValue::Text("카일".into()), Control::GmOnly, Control::GmOnly), v("깃발", VarValue::Bool(true), Control::GmOnly, Control::Player("리아".into()))];
        assert!(all[1].view_for(&p).is_none() && all[1].view_for(&gm).is_some());
        assert_eq!(all[2].view_for(&p).unwrap().write, Control::Anyone);
        assert_eq!(fill_vars("1d6+{독}+{깃발}", all.iter(), &p).unwrap(), "1d6+(-3)+1");
        assert!(fill_vars("{배신자}", all.iter(), &p).unwrap_err().contains("없습니다"));
        assert!(fill_vars("{배신자}", all.iter(), &gm).unwrap_err().contains("글자"));
        assert!(v("a}", VarValue::Bool(true), Control::Anyone, Control::Anyone).check().is_err());
    }
}
