//! 룰 자동화용 Lua. 파일, 네트워크, 프로세스에는 손댈 수 없고 메모리와 시간도 제한된다.
//!
//! 명령을 부를 때마다 새 Lua 환경에서 스크립트를 읽고 실행한다. 스크립트가 바꾸려는 것은
//! [`Effect`]로 모아 두었다가 오류 없이 끝났을 때만 호스트가 한꺼번에 적용한다.
use mlua::{Function, HookTriggers, Lua, LuaOptions, StdLib, Value as LV, VmState};
use rt_core::{campaign::Script, dice::{self, Outcome, Roll}, room::{RoomVar, VarValue}, sheet::{Sheet, Value}, table::Player};
use std::{cell::RefCell, collections::BTreeMap, rc::Rc, time::{Duration, Instant}};

const MEMORY: usize = 16 * 1024 * 1024;
const TIME: Duration = Duration::from_millis(300);
const MAX_EFFECTS: usize = 100;

#[derive(Debug, PartialEq)]
pub enum Effect {
    Say(String),
    Roll(String, Roll),
    Set { sheet: u32, field: String, value: Value },
    Var(u32, VarValue),
}

struct State { sheets: Vec<Sheet>, vars: Vec<RoomVar>, effects: Vec<Effect> }

impl State {
    fn push(&mut self, e: Effect) -> mlua::Result<()> {
        if self.effects.len() >= MAX_EFFECTS { return Err(fail("한 명령이 너무 많은 일을 합니다")); }
        self.effects.push(e);
        Ok(())
    }
}

fn fail(s: impl Into<String>) -> mlua::Error { mlua::Error::runtime(s.into()) }

/// Lua 오류에서 사람이 읽을 첫 줄만 남긴다.
fn explain(name: &str, e: mlua::Error) -> String {
    let s = e.to_string();
    let line = s.lines().next().unwrap_or_default().trim_start_matches("runtime error: ").trim_start_matches("syntax error: ");
    format!("스크립트 '{name}' 오류: {line}")
}

/// 켜진 스크립트에 등록된 명령 이름들. 문법 오류를 미리 찾는 데도 쓴다.
pub fn check(s: &Script) -> Result<Vec<String>, String> {
    let st = Rc::new(RefCell::new(State { sheets: vec![], vars: vec![], effects: vec![] }));
    let (_lua, cmds) = load(s, &st)?;
    let cmds = cmds.borrow().keys().cloned().collect();
    Ok(cmds)
}

/// 명령을 실행한다. 등록한 스크립트가 없으면 `None`.
pub fn run(scripts: &[Script], sheets: Vec<Sheet>, vars: Vec<RoomVar>, who: &Player, name: &str, args: &str) -> Option<Result<Vec<Effect>, String>> {
    let st = Rc::new(RefCell::new(State { sheets, vars, effects: vec![] }));
    for s in scripts.iter().filter(|s| s.enabled) {
        let (lua, cmds) = match load(s, &st) { Ok(v) => v, Err(e) => return Some(Err(e)) };
        st.borrow_mut().effects.clear();
        let Some(f) = cmds.borrow().get(name).cloned() else { continue };
        let call = || -> mlua::Result<()> {
            let w = lua.create_table()?;
            w.set("name", who.name.as_str())?;
            w.set("gm", who.gm)?;
            f.call::<()>((args, w))
        };
        return Some(call().map(|_| std::mem::take(&mut st.borrow_mut().effects)).map_err(|e| explain(&s.name, e)));
    }
    None
}

type Commands = Rc<RefCell<BTreeMap<String, Function>>>;

fn load(s: &Script, st: &Rc<RefCell<State>>) -> Result<(Lua, Commands), String> {
    let cmds: Commands = Default::default();
    let lua = environment(st, &cmds).and_then(|lua| { lua.load(&s.source).set_name(format!("={}", s.name)).exec()?; Ok(lua) });
    lua.map(|l| (l, cmds)).map_err(|e| explain(&s.name, e))
}

fn environment(st: &Rc<RefCell<State>>, cmds: &Commands) -> mlua::Result<Lua> {
    let lua = Lua::new_with(StdLib::STRING | StdLib::TABLE | StdLib::MATH | StdLib::UTF8, LuaOptions::default())?;
    let g = lua.globals();
    // 기본 함수 중 파일을 읽거나 바이트코드를 실행하는 것을 없앤다.
    for f in ["dofile", "loadfile", "load", "collectgarbage", "print"] { g.set(f, LV::Nil)?; }
    lua.set_memory_limit(MEMORY)?;
    let end = Instant::now() + TIME;
    lua.set_hook(HookTriggers::new().every_nth_instruction(10_000), move |_, _| {
        if Instant::now() > end { Err(fail("실행 시간이 너무 깁니다")) } else { Ok(VmState::Continue) }
    })?;

    let rt = lua.create_table()?;
    let c = cmds.clone();
    rt.set("command", lua.create_function(move |_, (name, f): (String, Function)| {
        if name.is_empty() || name.contains(char::is_whitespace) { return Err(fail("명령 이름에는 공백을 쓸 수 없습니다")); }
        c.borrow_mut().insert(name, f);
        Ok(())
    })?)?;
    let s = st.clone();
    rt.set("say", lua.create_function(move |_, text: String| {
        let text: String = text.chars().take(crate::proto::MAX_CHAT).collect();
        s.borrow_mut().push(Effect::Say(text))
    })?)?;
    // roll은 채팅에 보이고, quiet은 결과만 돌려준다.
    for (name, show) in [("roll", true), ("quiet", false)] {
        let s = st.clone();
        rt.set(name, lua.create_function(move |lua, (expr, label): (String, Option<String>)| {
            let r = dice::roll(&expr, &mut rand::rngs::OsRng).map_err(fail)?;
            let t = lua.create_table()?;
            t.set("total", r.total)?;
            t.set("detail", r.detail.as_str())?;
            t.set("success", r.outcome.success(r.total))?;
            if let Outcome::Level(g) = r.outcome { t.set("level", g.name())?; }
            t.set("dice", r.dice.iter().map(|d| d.value).collect::<Vec<_>>())?;
            if show { s.borrow_mut().push(Effect::Roll(label.unwrap_or_default().chars().take(40).collect(), r))?; }
            Ok(t)
        })?)?;
    }
    let s = st.clone();
    // 체력 같은 칸은 현재값, 최댓값을 함께 돌려준다. 시트나 칸이 없으면 nil.
    rt.set("get", lua.create_function(move |lua, (sheet, field): (String, String)| {
        let s = s.borrow();
        let v = s.sheets.iter().find(|x| x.name == sheet).and_then(|x| x.field(&field)).map(|f| f.value.clone());
        Ok(match v {
            None => (LV::Nil, LV::Nil),
            Some(Value::Number(n)) => (LV::Integer(n), LV::Nil),
            Some(Value::Pool(a, b)) => (LV::Integer(a), LV::Integer(b)),
            Some(Value::Check(b)) => (LV::Boolean(b), LV::Nil),
            Some(Value::Text(t)) => (LV::String(lua.create_string(t)?), LV::Nil),
        })
    })?)?;
    let s = st.clone();
    rt.set("set", lua.create_function(move |_, (sheet, field, v): (String, String, LV)| {
        let mut s = s.borrow_mut();
        let sh = s.sheets.iter_mut().find(|x| x.name == sheet).ok_or_else(|| fail(format!("'{sheet}' 시트가 없습니다")))?;
        let id = sh.id;
        let f = sh.field_mut(&field).ok_or_else(|| fail(format!("'{sheet}' 시트에 '{field}' 칸이 없습니다")))?;
        let int = || match &v { LV::Integer(n) => Some(*n), LV::Number(n) if n.is_finite() => Some(n.floor() as i64), _ => None };
        let new = match &f.value {
            Value::Number(_) => int().map(Value::Number),
            Value::Pool(_, max) => int().map(|n| Value::Pool(n, *max)),
            Value::Check(_) => v.as_boolean().map(Value::Check),
            Value::Text(_) => v.to_string().ok().map(Value::Text),
        }.filter(Value::ok).ok_or_else(|| fail(format!("'{field}' 칸에 넣을 수 없는 값입니다")))?;
        f.value = new.clone();
        s.push(Effect::Set { sheet: id, field, value: new })
    })?)?;
    let s = st.clone();
    // 룸 변수. 이름만 주면 값을 돌려주고(없으면 nil), 값까지 주면 바꾼다.
    rt.set("var", lua.create_function(move |lua, (name, v): (String, Option<LV>)| {
        let mut s = s.borrow_mut();
        let Some(x) = s.vars.iter_mut().find(|x| x.name == name) else { return if v.is_some() { Err(fail(format!("'{name}' 룸 변수가 없습니다"))) } else { Ok(LV::Nil) } };
        if let Some(v) = v {
            let new = match (&x.value, &v) {
                (VarValue::Number(_), LV::Integer(n)) => Some(VarValue::Number(*n as f64)),
                (VarValue::Number(_), LV::Number(n)) => Some(VarValue::Number(*n)),
                (VarValue::Bool(_), LV::Boolean(b)) => Some(VarValue::Bool(*b)),
                (VarValue::Text(_), v) => v.to_string().ok().map(VarValue::Text),
                _ => None,
            }.filter(VarValue::ok).ok_or_else(|| fail(format!("'{name}' 룸 변수에 넣을 수 없는 값입니다")))?;
            x.value = new.clone();
            let id = x.id;
            s.push(Effect::Var(id, new))?;
            return Ok(v);
        }
        Ok(match &x.value { VarValue::Number(n) => if n.fract() == 0.0 { LV::Integer(*n as i64) } else { LV::Number(*n) }, VarValue::Bool(b) => LV::Boolean(*b), VarValue::Text(t) => LV::String(lua.create_string(t)?) })
    })?)?;
    g.set("rt", rt)?;
    Ok(lua)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rt_core::table::Control;

    fn script(src: &str) -> Script { Script { name: "시험".into(), source: src.into(), enabled: true } }
    fn go(src: &str, args: &str) -> Result<Vec<Effect>, String> {
        let mut s = Sheet::templates().remove(0);
        (s.id, s.name) = (7, "고블린".into());
        let var = RoomVar { id: 3, name: "경보".into(), value: VarValue::Number(2.0), read: Control::GmOnly, write: Control::GmOnly };
        run(&[script(src)], vec![s], vec![var], &Player { id: 1, name: "리아".into(), gm: false }, "공격", args).expect("명령이 있어야 한다")
    }

    #[test]
    fn damage_macro_updates_sheet() {
        let e = go(r#"
            rt.command("공격", function(args, who)
              local target = args
              local hit = rt.roll("5+10>=" .. rt.get(target, "방어도"), "명중")
              if hit.success then
                local hp, max = rt.get(target, "체력")
                rt.set(target, "체력", math.max(0, hp - 4))
                rt.say(who.name .. ": " .. rt.get(target, "체력") .. "/" .. max)
              end
            end)"#, "고블린").unwrap();
        assert!(matches!(&e[0], Effect::Roll(l, r) if l == "명중" && r.total == 15));
        assert_eq!(e[1], Effect::Set { sheet: 7, field: "체력".into(), value: Value::Pool(6, 10) });
        assert_eq!(e[2], Effect::Say("리아: 6/10".into()));
    }

    #[test]
    fn room_variables_are_reachable() {
        let e = go("rt.command('공격', function() rt.var('경보', rt.var('경보') + 1) rt.say(rt.var('경보') .. tostring(rt.var('없음'))) end)", "").unwrap();
        assert_eq!(e, [Effect::Var(3, VarValue::Number(3.0)), Effect::Say("3nil".into())]);
        assert!(go("rt.command('공격', function() rt.var('경보', true) end)", "").is_err());
    }

    #[test]
    fn sandbox_holds() {
        for name in ["os", "io", "require", "package", "debug", "load", "loadfile", "dofile"] {
            go(&format!("rt.command('공격', function() if {name} ~= nil then error('{name}') end end)"), "").unwrap();
        }
        let t = Instant::now();
        assert!(go("rt.command('공격', function() while true do end end)", "").unwrap_err().contains("시간"));
        assert!(go("rt.command('공격', function() pcall(function() while true do end end) while true do end end)", "").is_err());
        assert!(go("rt.command('공격', function() local t = {} for i=1,1e9 do t[i] = ('x'):rep(1e6) .. i end end)", "").is_err());
        assert!(t.elapsed() < Duration::from_secs(5));
        // 오류가 나면 앞서 한 일도 적용하지 않는다.
        assert!(go("rt.command('공격', function() rt.say('a') error('b') end)", "").is_err());
    }

    #[test]
    fn check_reports_commands_and_errors() {
        assert_eq!(check(&script("rt.command('가', function() end) rt.command('나', function() end)")).unwrap(), ["가", "나"]);
        assert!(check(&script("이건 lua가 아님")).is_err());
        assert!(run(&[], vec![], vec![], &Player { id: 1, name: "a".into(), gm: true }, "없음", "").is_none());
    }
}
