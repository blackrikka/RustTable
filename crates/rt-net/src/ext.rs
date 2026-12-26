//! 게임의 확장. 프로그램에 함께 들어 있는 모듈만 등록되고, 사용자가 올린 코드는 여기서 돌지 않는다.
//!
//! 새 확장은 [`Module`]을 만들어 [`ALL`]에 넣으면 된다. 모듈은 일어난 일([`Event`])을 보고
//! 할 일([`Act`])을 돌려주기만 하고, 실제로 상태를 고치는 것은 호스트다.
use rt_core::{campaign::Campaign, dice::{Grade, Outcome, Roll}, room::{ExtState, VarValue}, table::Token};
use std::collections::BTreeMap;

pub enum Event<'a> {
    /// 모두에게 보이는 굴림.
    Rolled { who: &'a str, roll: &'a Roll },
    /// 전투의 라운드나 차례가 바뀌었다.
    Turn,
    /// 토큰의 상태 바가 바뀌었다.
    Bars { old: &'a Token, new: &'a Token },
}

#[derive(Debug, PartialEq)]
pub enum Act {
    Announce(String),
    /// 룸 변수를 바꾼다. 없으면 모두가 볼 수 있게 만든다.
    Var(String, VarValue),
    /// 전투 순서에 있는 토큰에 상태를 걸거나 푼다.
    Condition { token: u32, name: String, on: bool },
}

pub struct Setting { pub key: &'static str, pub name: &'static str, pub about: &'static str, value: Default_ }
enum Default_ { Bool(bool), Text(&'static str), Number(f64) }
impl Setting { pub fn default(&self) -> VarValue { match self.value { Default_::Bool(b) => VarValue::Bool(b), Default_::Text(t) => VarValue::Text(t.into()), Default_::Number(n) => VarValue::Number(n) } } }

pub struct Module {
    pub id: &'static str, pub name: &'static str, pub about: &'static str, pub version: &'static str,
    pub settings: &'static [Setting],
    run: fn(&Event, &Campaign, &Config) -> Vec<Act>,
}

pub struct Config<'a>(&'a Module, &'a BTreeMap<String, VarValue>);
impl Config<'_> {
    pub fn get(&self, key: &str) -> VarValue {
        let d = self.0.settings.iter().find(|s| s.key == key).map(|s| s.default()).unwrap_or(VarValue::Bool(false));
        self.1.get(key).filter(|v| v.same_kind(&d)).cloned().unwrap_or(d)
    }
    fn on(&self, key: &str) -> bool { self.get(key) == VarValue::Bool(true) }
    fn text(&self, key: &str) -> String { self.get(key).show() }
    fn number(&self, key: &str) -> f64 { match self.get(key) { VarValue::Number(n) => n, _ => 0.0 } }
}

pub static ALL: &[Module] = &[
    Module {
        id: "turns", name: "차례 알림", about: "전투의 차례가 바뀌면 채팅에 누구 차례인지 알립니다.", version: "1.0",
        settings: &[Setting { key: "round", name: "라운드가 바뀔 때만", about: "차례마다 알리지 않고 새 라운드가 시작될 때만 알립니다", value: Default_::Bool(false) }],
        run: |e, c, cfg| {
            let (Event::Turn, Some(x)) = (e, c.tracker.current()) else { return vec![] };
            let mut v = vec![];
            if c.tracker.turn == 0 { v.push(Act::Announce(format!("{}라운드가 시작됩니다", c.tracker.round))); }
            // 숨긴 참가자의 차례는 알리지 않는다.
            if !cfg.on("round") && !x.hidden { v.push(Act::Announce(format!("{}의 차례입니다", x.name))); }
            v
        },
    },
    Module {
        id: "roundvars", name: "전투 룸 변수", about: "지금 라운드와 차례를 룸 변수로 적어 굴림식과 스크립트에서 쓸 수 있게 합니다.", version: "1.0",
        settings: &[
            Setting { key: "round", name: "라운드 변수 이름", about: "숫자 변수. 전투가 없으면 0입니다", value: Default_::Text("라운드") },
            Setting { key: "turn", name: "차례 변수 이름", about: "글자 변수. 숨긴 참가자의 차례에는 비워 둡니다", value: Default_::Text("차례") },
        ],
        run: |e, c, cfg| {
            if !matches!(e, Event::Turn) { return vec![]; }
            let who = c.tracker.current().filter(|x| !x.hidden).map(|x| x.name.clone()).unwrap_or_default();
            [(cfg.text("round"), VarValue::Number(c.tracker.round as f64)), (cfg.text("turn"), VarValue::Text(who))].into_iter().filter(|(n, _)| !n.trim().is_empty()).map(|(n, v)| Act::Var(n.trim().into(), v)).collect()
        },
    },
    Module {
        id: "down", name: "전투 불능 표시", about: "토큰의 첫 번째 상태 바가 0이 되면 전투 순서에 상태를 걸고, 회복하면 풉니다.", version: "1.0",
        settings: &[
            Setting { key: "name", name: "상태 이름", about: "20자까지", value: Default_::Text("전투 불능") },
            Setting { key: "say", name: "채팅으로 알리기", about: "상태 바가 모두에게 보이는 토큰만 알립니다", value: Default_::Bool(true) },
            Setting { key: "at", name: "기준 값", about: "이 값 이하가 되면 전투 불능으로 봅니다", value: Default_::Number(0.0) },
        ],
        run: |e, _, cfg| {
            let Event::Bars { old, new } = e else { return vec![] };
            let low = |t: &Token| t.bars[0].on && t.bars[0].now as f64 <= cfg.number("at");
            if !old.bars[0].on || low(old) == low(new) { return vec![]; }
            let name: String = cfg.text("name").trim().chars().take(20).collect();
            if name.is_empty() { return vec![]; }
            let mut v = vec![Act::Condition { token: new.id, name: name.clone(), on: low(new) }];
            let public = new.layer != rt_core::table::Layer::Gm && new.show_name && new.bars[0].view == rt_core::table::Share::All;
            if cfg.on("say") && public { v.push(Act::Announce(if low(new) { format!("{}: {name}", new.name) } else { format!("{}: {name}에서 벗어남", new.name) })); }
            v
        },
    },
    Module {
        id: "crits", name: "대성공·대실패 알림", about: "d20 한 개의 20과 1, CoC 판정의 대성공과 대실패를 채팅에 크게 알립니다.", version: "1.0",
        settings: &[
            Setting { key: "good", name: "대성공 문구", about: "비우면 알리지 않습니다", value: Default_::Text("대성공!") },
            Setting { key: "bad", name: "대실패 문구", about: "비우면 알리지 않습니다", value: Default_::Text("대실패!") },
        ],
        run: |e, _, cfg| {
            let Event::Rolled { who, roll } = e else { return vec![] };
            let kept: Vec<_> = roll.dice.iter().filter(|d| d.kept && d.sides == 20).collect();
            let good = match (&roll.outcome, &kept[..]) {
                (Outcome::Level(Grade::Critical), _) => true,
                (Outcome::Level(Grade::Fumble), _) => false,
                (_, [d]) if d.value == 20 => true,
                (_, [d]) if d.value == 1 => false,
                _ => return vec![],
            };
            let t = cfg.text(if good { "good" } else { "bad" });
            if t.trim().is_empty() { vec![] } else { vec![Act::Announce(format!("{who}: {}", t.trim()))] }
        },
    },
];

pub fn find(id: &str) -> Option<&'static Module> { ALL.iter().find(|m| m.id == id) }

pub fn check(id: &str, s: &ExtState) -> Result<(), String> {
    let m = find(id).ok_or("등록되지 않은 확장입니다")?;
    let ok = s.config.iter().all(|(k, v)| v.ok() && m.settings.iter().any(|x| x.key == k && x.default().same_kind(v)));
    if ok { Ok(()) } else { Err("확장 설정이 올바르지 않습니다".into()) }
}

/// 켜 둔 확장들이 이 일을 보고 하려는 것.
pub fn run(c: &Campaign, e: &Event) -> Vec<Act> {
    ALL.iter().filter_map(|m| Some((m, c.exts.get(m.id).filter(|s| s.on)?))).flat_map(|(m, s)| (m.run)(e, c, &Config(m, &s.config))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rt_core::{dice::Die, table::*, tracker::*};

    #[test]
    fn modules_only_act_when_enabled() {
        let mut c = Campaign::default();
        c.tracker = Tracker { entries: vec![Entry { name: "매복자".into(), init: 9, token: None, hidden: true, conditions: vec![] }, Entry { name: "리아".into(), init: 3, token: Some(4), hidden: false, conditions: vec![] }], round: 2, turn: 0 };
        assert!(run(&c, &Event::Turn).is_empty());
        for id in ["turns", "roundvars"] { c.exts.insert(id.into(), ExtState { on: true, ..Default::default() }); }
        // 숨긴 참가자의 이름은 나오지 않는다.
        assert_eq!(run(&c, &Event::Turn), [Act::Announce("2라운드가 시작됩니다".into()), Act::Var("라운드".into(), VarValue::Number(2.0)), Act::Var("차례".into(), VarValue::Text("".into()))]);
        c.tracker.turn = 1;
        assert!(run(&c, &Event::Turn).contains(&Act::Announce("리아의 차례입니다".into())));
        c.exts = [("down".to_string(), ExtState { on: true, config: [("say".to_string(), VarValue::Bool(false))].into() })].into();
        let t = |now| { let mut t = Token { id: 4, ..Default::default() }; t.bars[0] = Bar { on: true, now, max: Some(5), ..Default::default() }; t };
        assert_eq!(run(&c, &Event::Bars { old: &t(3), new: &t(0) }), [Act::Condition { token: 4, name: "전투 불능".into(), on: true }]);
        assert!(run(&c, &Event::Bars { old: &t(0), new: &t(-2) }).is_empty());
        c.exts = [("crits".to_string(), ExtState { on: true, ..Default::default() })].into();
        let r = |v| Roll { expr: "1d20".into(), detail: String::new(), total: v as i64, outcome: Outcome::Sum, dice: vec![Die { sides: 20, value: v, kept: true }] };
        assert_eq!(run(&c, &Event::Rolled { who: "리아", roll: &r(20) }), [Act::Announce("리아: 대성공!".into())]);
        assert!(run(&c, &Event::Rolled { who: "리아", roll: &r(11) }).is_empty());
        assert!(check("없음", &ExtState::default()).is_err() && check("turns", &ExtState { on: true, config: [("round".to_string(), VarValue::Number(1.0))].into() }).is_err());
    }
}
