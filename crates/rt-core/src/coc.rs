//! 크툴루의 부름 7판: 탐사자 시트, 파생치, 구글 시트에서 내보낸 JSON 읽기.
use crate::{sheet::*, table::Control};
use serde_json::Value as Json;
use std::collections::BTreeSet;

/// (이름, 약칭)
pub const STATS: [(&str, &str); 8] = [("근력", "STR"), ("건강", "CON"), ("크기", "SIZ"), ("민첩", "DEX"), ("외모", "APP"), ("지능", "INT"), ("정신", "POW"), ("교육", "EDU")];
const PERSON: [&str; 6] = ["플레이어", "직업", "나이", "성별", "거주지", "출생지"];
const STORY: [&str; 10] = ["외모 묘사", "신념과 이념", "중요한 사람", "의미 있는 장소", "소중한 물건", "특징", "부상과 흉터", "공포증과 집착증", "마도서와 주문과 유물", "기이한 존재와의 조우"];
const GOODS: [&str; 5] = ["소지품", "소비 수준", "현금", "자산", "메모"];
/// 기능과 기본 성공률. 회피와 모국어는 특성치에서 나온다.
const SKILLS: [(&str, i64); 48] = [
    ("감정", 5), ("고고학", 1), ("과학", 1), ("관찰력", 25), ("근접전(격투)", 25), ("기계수리", 10), ("도약", 20), ("듣기", 20), ("말재주", 5), ("매혹", 15), ("법률", 5), ("변장", 5),
    ("비행기 조종", 1), ("사격(권총)", 20), ("사격(라이플/산탄총)", 25), ("생존술", 10), ("설득", 10), ("손놀림", 10), ("수영", 20), ("승마", 5), ("심리학", 10), ("언어(모국어)", 0), ("언어(외국어)", 1),
    ("역사", 5), ("열쇠공", 1), ("예술/공예", 5), ("오르기", 20), ("오컬트", 5), ("위협", 15), ("은밀행동", 20), ("응급처치", 30), ("의료", 1), ("인류학", 1), ("자동차 운전", 20), ("자료조사", 20),
    ("자연", 10), ("재력", 0), ("전기수리", 10), ("전자기기", 1), ("정신분석", 1), ("중장비 조작", 1), ("추적", 10), ("컴퓨터 사용", 5), ("크툴루 신화", 0), ("투척", 20), ("항법", 10), ("회피", 0), ("회계", 5),
];
/// 성장 판정을 할 수 없는 기능.
const NO_GROWTH: [&str; 2] = ["크툴루 신화", "재력"];

/// 시트마다 다르게 적는 이름들. 앞이 이 프로그램의 칸 이름이다.
const ALIASES: &[(&str, &[&str])] = &[
    ("근력", &["STR", "힘"]), ("건강", &["CON", "체질", "건강함"]), ("크기", &["SIZ", "체구"]), ("민첩", &["DEX", "민첩성"]), ("외모", &["APP", "매력"]),
    ("지능", &["INT", "지력", "지능/아이디어"]), ("정신", &["POW", "의지", "정신력"]), ("교육", &["EDU", "학력", "교육/지식"]),
    ("체력", &["HP", "생명력", "내구력"]), ("이성", &["SAN", "이성치", "산치", "SANITY"]), ("마력", &["MP", "마나", "매직포인트", "마력점수"]), ("행운", &["LUCK", "LUK", "운"]),
    ("이동력", &["MOV", "이동", "이동속도", "MOVE"]), ("피해 보너스", &["DB", "피해보너스", "데미지보너스", "대미지보너스", "피해 추가치"]), ("체격", &["BUILD", "빌드"]),
    ("이름", &["NAME", "탐사자명", "탐사자 이름", "캐릭터명", "캐릭터 이름", "성명", "탐사자"]), ("플레이어", &["PLAYER", "PL", "플레이어명", "플레이어 이름"]), ("직업", &["OCCUPATION", "JOB"]), ("나이", &["AGE", "연령"]),
    ("성별", &["SEX", "GENDER"]), ("거주지", &["RESIDENCE", "사는 곳", "현거주지"]), ("출생지", &["BIRTHPLACE", "출신지", "출신", "고향"]),
    ("관찰력", &["관찰", "SPOT HIDDEN", "발견"]), ("듣기", &["LISTEN", "청취"]), ("자료조사", &["LIBRARY USE", "도서관", "도서관 이용", "자료 조사"]), ("심리학", &["PSYCHOLOGY"]), ("은밀행동", &["STEALTH", "은밀", "은신"]),
    ("회피", &["DODGE"]), ("응급처치", &["FIRST AID"]), ("설득", &["PERSUADE"]), ("위협", &["INTIMIDATE", "협박"]), ("매혹", &["CHARM"]), ("말재주", &["FAST TALK", "속임수", "언변"]), ("오컬트", &["OCCULT"]),
    ("재력", &["CREDIT RATING", "신용", "재산"]), ("크툴루 신화", &["CTHULHU MYTHOS", "크툴루", "신화"]), ("손놀림", &["SLEIGHT OF HAND"]), ("오르기", &["CLIMB", "등반"]), ("도약", &["JUMP", "뛰기"]), ("수영", &["SWIM"]), ("투척", &["THROW", "던지기"]),
    ("추적", &["TRACK"]), ("항법", &["NAVIGATE", "네비게이션"]), ("승마", &["RIDE", "말타기"]), ("변장", &["DISGUISE"]), ("감정", &["APPRAISE"]), ("고고학", &["ARCHAEOLOGY"]), ("인류학", &["ANTHROPOLOGY"]), ("법률", &["LAW", "법"]),
    ("역사", &["HISTORY"]), ("의료", &["MEDICINE", "의학"]), ("자연", &["NATURAL WORLD", "자연학", "자연계"]), ("정신분석", &["PSYCHOANALYSIS"]), ("회계", &["ACCOUNTING"]), ("과학", &["SCIENCE"]), ("생존술", &["SURVIVAL", "생존"]),
    ("기계수리", &["MECHANICAL REPAIR", "기계 수리"]), ("전기수리", &["ELECTRICAL REPAIR", "전기 수리"]), ("전자기기", &["ELECTRONICS", "전자공학", "전자"]), ("컴퓨터 사용", &["COMPUTER USE", "컴퓨터"]), ("열쇠공", &["LOCKSMITH", "자물쇠", "열쇠"]),
    ("중장비 조작", &["OPERATE HEAVY MACHINERY", "중장비"]), ("자동차 운전", &["DRIVE AUTO", "운전", "자동차"]), ("비행기 조종", &["PILOT", "조종", "비행"]), ("예술/공예", &["ART/CRAFT", "예술", "공예", "예술과 공예"]),
    ("근접전(격투)", &["FIGHTING", "FIGHTING(BRAWL)", "근접전", "격투", "근접전 격투", "주먹질", "근접전(주먹)"]), ("사격(권총)", &["FIREARMS(HANDGUN)", "권총", "사격 권총"]),
    ("사격(라이플/산탄총)", &["FIREARMS(RIFLE/SHOTGUN)", "라이플", "산탄총", "사격(라이플)", "사격(산탄총)", "라이플/산탄총", "사격(소총)", "사격(소총/산탄총)", "사격(라이플/샷건)"]),
    ("언어(모국어)", &["LANGUAGE(OWN)", "모국어", "언어 모국어", "모국어(한국어)", "언어(한국어)"]), ("언어(외국어)", &["LANGUAGE(OTHER)", "외국어"]),
    ("외모 묘사", &["개인 묘사", "용모", "외형", "인상착의"]), ("신념과 이념", &["사상/신념", "이념/신념", "신념/이념", "사상과 신념", "이데올로기/신념", "신념"]), ("중요한 사람", &["중요한 인물", "소중한 사람", "중요인물"]), ("의미 있는 장소", &["중요한 장소", "의미있는 장소"]),
    ("소중한 물건", &["귀중한 물건", "귀중한 소지품", "보물", "소중한 소지품"]), ("특징", &["특성", "성격", "특색"]), ("부상과 흉터", &["부상/흉터", "흉터", "부상"]), ("공포증과 집착증", &["공포증/집착증", "공포증", "광기"]),
    ("마도서와 주문과 유물", &["신화 서적", "마도서", "주문", "크툴루 신화 서적, 주문, 유물", "신비한 서적, 주문, 유물"]), ("기이한 존재와의 조우", &["조우", "기이한 존재", "조우한 존재"]),
    ("소지품", &["장비", "장비와 소지품", "소지품/장비", "인벤토리"]), ("소비 수준", &["소비수준", "지출 수준", "SPENDING LEVEL"]), ("현금", &["CASH"]), ("자산", &["ASSETS"]), ("메모", &["MEMO", "비고", "노트", "배경", "캐릭터 설정"]),
];

pub fn template() -> Sheet {
    let sec = |t: &str, fields| Section { title: t.into(), fields };
    let text = |l: &&str| Field::new(l, Value::Text(String::new()), "");
    let percent = |l: &str, n| Field::new(l, Value::Number(n), &format!("cc<={{{l}}}"));
    let mut s = Sheet {
        id: 0, name: "CoC 7판 탐사자".into(), control: Control::GmOnly, system: System::Coc7,
        sections: vec![
            sec("인적사항", PERSON.iter().map(text).collect()),
            sec("특성치", STATS.iter().map(|(l, _)| percent(l, 50)).collect()),
            sec("상태", vec![Field::new("체력", Value::Pool(10, 10), ""), Field::new("이성", Value::Pool(50, 99), "cc<={이성}"), Field::new("마력", Value::Pool(10, 10), ""), percent("행운", 50)]),
            sec("파생치", vec![Field::new("이동력", Value::Number(8), ""), Field::new("피해 보너스", Value::Text("0".into()), ""), Field::new("체격", Value::Number(0), "")]),
            sec("기능", SKILLS.iter().map(|(l, n)| percent(l, *n)).collect()),
            sec("배경", STORY.iter().map(text).collect()),
            sec("소지품", GOODS.iter().map(text).collect()),
        ],
        weapons: vec![Weapon { name: "맨손".into(), skill: "근접전(격투)".into(), damage: "1d3+DB".into(), range: "접촉".into(), uses: "1".into(), ..Default::default() }],
    };
    for (l, v) in derived(&s) { set(&mut s, l, v); }
    s
}

fn set(s: &mut Sheet, label: &str, v: Value) { if let Some(f) = s.field_mut(label) { f.value = v; } }
pub fn number(s: &Sheet, label: &str) -> i64 {
    match s.field(label).map(|f| &f.value) { Some(Value::Number(n) | Value::Pool(n, _)) => *n, _ => 0 }
}
/// 성장 표시를 할 수 있는 기능인가.
pub fn can_grow(label: &str) -> bool { !NO_GROWTH.contains(&label) }

/// 피해 보너스와 체격. 근력과 크기의 합으로 정한다.
pub fn build(sum: i64) -> (String, i64) {
    match sum {
        ..=64 => ("-2".into(), -2),
        65..=84 => ("-1".into(), -1),
        85..=124 => ("0".into(), 0),
        125..=164 => ("+1d4".into(), 1),
        165..=204 => ("+1d6".into(), 2),
        n => { let k = (n - 205) / 80 + 2; (format!("+{k}d6"), k + 1) }
    }
}

/// 특성치에서 나오는 값들. 현재 체력과 마력은 가득 찬 것으로 본다.
pub fn derived(s: &Sheet) -> Vec<(&'static str, Value)> {
    let n = |l| number(s, l);
    let (str_, siz, dex) = (n("근력"), n("크기"), n("민첩"));
    let age = match s.field("나이").map(|f| &f.value) { Some(Value::Text(t)) => first_number(t).unwrap_or(0), _ => 0 };
    let slow = if age >= 40 { (age.min(89) - 30) / 10 } else { 0 };
    let mov = if str_ < siz && dex < siz { 7 } else if str_ > siz && dex > siz { 9 } else { 8 };
    let (db, size) = build(str_ + siz);
    let (hp, mp) = ((n("건강") + siz) / 10, n("정신") / 5);
    vec![
        ("체력", Value::Pool(hp, hp)), ("마력", Value::Pool(mp, mp)), ("이성", Value::Pool(n("정신"), 99 - n("크툴루 신화"))),
        ("이동력", Value::Number((mov - slow).max(0))), ("피해 보너스", Value::Text(db)), ("체격", Value::Number(size)),
        ("회피", Value::Number(n("민첩") / 2)), ("언어(모국어)", Value::Number(n("교육"))),
    ]
}

/// 특성치를 고친 뒤 누르는 다시 계산. 깎인 체력, 이성, 마력과 이미 올린 기능은 지킨다.
pub fn recalculate(s: &mut Sheet) {
    for (l, new) in derived(s) {
        let Some(f) = s.field_mut(l) else { continue };
        f.value = match (&f.value, new) {
            (Value::Pool(now, old), Value::Pool(_, max)) => Value::Pool(if l != "이성" && now == old { max } else { (*now).min(max) }, max),
            (Value::Number(a), Value::Number(b)) if l == "회피" || l == "언어(모국어)" => Value::Number(*a.max(&b)),
            (_, v) => v,
        };
    }
}

/// 무기 피해식의 DB를 이 탐사자의 피해 보너스로 바꾼다.
pub fn damage(s: &Sheet, w: &Weapon) -> String {
    let db = match s.field("피해 보너스").map(|f| &f.value) { Some(Value::Text(t)) => t.trim().trim_start_matches('+').to_lowercase(), _ => String::new() };
    let db = if db.is_empty() || db == "없음" { "0".into() } else { db };
    w.damage.to_lowercase().replace("db", &format!("({db})"))
}

/// 비교용 이름: 공백과 기호를 빼고 소문자로 만든다.
fn norm(s: &str) -> String { s.chars().filter(|c| c.is_alphanumeric()).flat_map(|c| c.to_lowercase()).collect() }

fn canonical(label: &str) -> Option<&'static str> {
    let k = norm(label);
    let names = STATS.iter().map(|s| s.0).chain(PERSON).chain(STORY).chain(GOODS).chain(SKILLS.iter().map(|s| s.0));
    names.into_iter().find(|n| norm(n) == k).or_else(|| ALIASES.iter().find(|(n, a)| norm(n) == k || a.iter().any(|a| norm(a) == k)).map(|a| a.0)).or_else(|| {
        // "근력(STR)"처럼 둘을 함께 적은 것. 기능의 괄호는 전문 분야라서 풀지 않는다.
        let (out, inside) = label.split_once(['(', '（'])?;
        [out, inside].into_iter().find_map(canonical).filter(|n| !SKILLS.iter().any(|s| s.0 == *n))
    })
}

fn first_number(s: &str) -> Option<i64> {
    let s = s.trim_start_matches(['+', '(', ' ']);
    let end = s.char_indices().find(|(i, c)| !(c.is_ascii_digit() || (*i == 0 && *c == '-'))).map_or(s.len(), |x| x.0);
    s[..end].parse().ok()
}
fn as_number(v: &Json) -> Option<i64> {
    match v { Json::Number(n) => n.as_f64().map(|f| f.floor() as i64), Json::String(s) => first_number(s.trim()), Json::Object(o) => pick(o, &["값", "value", "합계", "total", "현재"]).and_then(as_number), _ => None }
}
/// 현재값과, 적혀 있으면 최댓값.
fn as_pool(v: &Json) -> Option<(i64, Option<i64>)> {
    match v {
        Json::String(s) => { let (a, b) = s.split_once('/').map_or((s.as_str(), None), |(a, b)| (a, first_number(b.trim()))); Some((first_number(a.trim())?, b)) }
        Json::Object(o) => Some((pick(o, &["현재", "value", "current", "값"]).and_then(as_number)?, pick(o, &["최대", "max", "maximum"]).and_then(as_number).filter(|n| *n > 0))),
        v => Some((as_number(v)?, None)),
    }
}
fn as_text(v: &Json) -> Option<String> { match v { Json::String(s) => Some(s.trim().to_string()), Json::Number(n) => Some(n.to_string()), Json::Bool(b) => Some(b.to_string()), _ => None } }
fn pick<'a>(o: &'a serde_json::Map<String, Json>, names: &[&str]) -> Option<&'a Json> { o.iter().find(|(k, _)| names.iter().any(|n| norm(n) == norm(k))).map(|x| x.1) }

/// 읽은 결과와, 어디에 넣을지 몰라 건너뛴 항목.
#[derive(Clone, Debug)]
pub struct Import { pub sheet: Sheet, pub read: usize, pub skipped: Vec<String> }

struct Reader { s: Sheet, done: BTreeSet<String>, skipped: Vec<String> }

impl Reader {
    fn put(&mut self, label: &str, v: &Json, skill: bool) {
        if matches!(v, Json::Null) || as_text(v).is_some_and(|t| t.is_empty()) { return; }
        let label = label.trim();
        let name = canonical(label);
        if name == Some("이름") {
            if let Some(t) = as_text(v).filter(|_| self.done.insert("이름".into())) { self.s.name = t.chars().take(40).collect(); }
            return;
        }
        let name = name.unwrap_or(label);
        if self.done.contains(name) { return; }
        let new = match self.s.field(name).map(|f| &f.value) {
            Some(Value::Number(_)) => as_number(v).map(Value::Number),
            Some(Value::Pool(_, max)) => as_pool(v).map(|(n, m)| Value::Pool(n, m.unwrap_or(n.max(*max)))),
            Some(Value::Text(_)) => as_text(v).map(|t| Value::Text(t.chars().take(4000).collect())),
            Some(Value::Check(_)) => None,
            // 모르는 기능은 새 칸으로 넣는다.
            None if skill && label.chars().count() <= 40 && !label.contains(['{', '}']) => as_number(v).map(|n| {
                if let Some(x) = self.s.sections.iter_mut().find(|x| x.title == "기능") { x.fields.push(Field::new(label, Value::Number(0), &format!("cc<={{{label}}}"))); }
                Value::Number(n)
            }),
            None => None,
        };
        match new.filter(Value::ok) {
            Some(v) => { set(&mut self.s, name, v); self.done.insert(name.into()); }
            None => if self.skipped.len() < 200 { self.skipped.push(label.chars().take(40).collect()) },
        }
    }

    fn weapons(&mut self, list: &[Json]) {
        for w in list.iter().filter_map(|w| w.as_object()).take(30) {
            let t = |names: &[&str]| pick(w, names).and_then(as_text).unwrap_or_default().chars().take(60).collect::<String>();
            let skill = t(&["기능", "skill", "사용 기능"]);
            let w = Weapon {
                name: t(&["이름", "무기", "무기명", "name", "weapon"]), skill: canonical(&skill).map_or(skill, |s| s.into()), damage: t(&["피해", "피해량", "damage", "데미지", "대미지"]),
                range: t(&["사거리", "거리", "range"]), uses: t(&["횟수", "공격 횟수", "attacks", "공격횟수"]), ammo: t(&["장탄", "장탄수", "탄약", "ammo", "탄창"]), malfunction: t(&["고장", "고장률", "malfunction", "고장치"]),
            };
            if !w.name.is_empty() && !self.s.weapons.iter().any(|x| x.name == w.name) { self.s.weapons.push(w); }
        }
    }

    fn object(&mut self, o: &serde_json::Map<String, Json>, skill: bool, depth: u32) {
        for (k, v) in o {
            match v {
                // 현재값과 최댓값처럼 값 하나를 나눠 적은 것은 묶음이 아니다.
                Json::Object(x) if depth < 4 && !(as_number(v).is_some() || as_pool(v).is_some()) => self.object(x, skill || ["기능", "skills", "기능치"].contains(&norm(k).as_str()), depth + 1),
                Json::Array(a) if ["무기", "weapons", "weapon"].contains(&norm(k).as_str()) => self.weapons(a),
                Json::Array(a) => for x in a.iter().filter_map(|x| x.as_object()) {
                    if let (Some(l), Some(v)) = (pick(x, &["이름", "name", "label", "항목"]).and_then(as_text), pick(x, &["값", "value", "합계", "total"])) { self.put(&l, v, skill || ["기능", "skills"].contains(&norm(k).as_str())); }
                },
                v => self.put(k, v, skill),
            }
        }
    }

    /// 코코포리아 캐릭터 말의 채팅 명령: `CC<=60 관찰력`.
    fn commands(&mut self, text: &str, params: &[(String, Json)]) {
        for line in text.lines() {
            let Some((head, rest)) = line.trim().split_once("<=") else { continue };
            if !head.to_lowercase().starts_with("cc") { continue; }
            let rest = rest.trim();
            let (v, name) = if let Some(r) = rest.strip_prefix('{') {
                let Some((p, name)) = r.split_once('}') else { continue };
                let Some(v) = params.iter().find(|x| x.0 == p).map(|x| x.1.clone()) else { continue };
                (v, name)
            } else {
                let end = rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len());
                let Ok(n) = rest[..end].parse::<i64>() else { continue };
                (Json::from(n), &rest[end..])
            };
            // 특성치에 배수를 곱하는 줄은 기능이 아니다.
            if name.trim_start().starts_with(['*', '/', '+', '-']) { continue; }
            let name = name.trim().trim_matches(|c: char| "【】[]「」<>〈〉".contains(c)).trim();
            if name.is_empty() || ["아이디어", "영감", "지식", "san체크", "이성체크", "이성판정", "정신력판정"].contains(&norm(name).as_str()) { continue; }
            self.put(name, &v, true);
        }
    }
}

/// 이 프로그램의 시트 파일, 구글 시트 스크립트가 만든 JSON, 코코포리아 말 데이터를 읽는다.
pub fn import(text: &str) -> Result<Import, String> {
    let v: Json = serde_json::from_str(text.trim().trim_start_matches('\u{feff}')).map_err(|e| format!("JSON 형식이 아닙니다 ({}번째 줄). 처음 {{ 부터 마지막 }} 까지 모두 복사했는지 확인하세요.", e.line()))?;
    let o = v.as_object().ok_or("시트가 들어 있는 JSON이 아닙니다")?;
    if o.contains_key("sections") {
        let sheet = Sheet::from_json(text.trim().trim_start_matches('\u{feff}'))?;
        return Ok(Import { read: sheet.sections.iter().map(|s| s.fields.len()).sum(), sheet, skipped: vec![] });
    }
    let mut r = Reader { s: template(), done: BTreeSet::new(), skipped: vec![] };
    r.s.name = "이름 없는 탐사자".into();
    if let Some(d) = v.get("data").and_then(|d| d.as_object()).filter(|_| v.get("kind").is_some()) {
        let mut params = vec![];
        if let Some(n) = d.get("name") { r.put("이름", n, false); }
        if let Some(n) = d.get("memo") { r.put("메모", n, false); }
        for key in ["params", "status"] {
            for x in d.get(key).and_then(|x| x.as_array()).into_iter().flatten().filter_map(|x| x.as_object()) {
                let Some(l) = x.get("label").and_then(as_text) else { continue };
                params.push((l.clone(), x.get("value").cloned().unwrap_or_default()));
                let v = if key == "status" { x_value(x) } else { x.get("value").cloned().unwrap_or_default() };
                r.put(&l, &v, false);
            }
        }
        r.commands(d.get("commands").and_then(|c| c.as_str()).unwrap_or_default(), &params);
    } else {
        r.object(o, false, 0);
    }
    if r.done.is_empty() { return Err("탐사자 정보를 찾지 못했습니다. 근력, 건강 같은 항목 이름이 있는지 확인하세요.".into()); }
    // 적혀 있지 않은 파생치는 규칙대로 채운다.
    for (l, v) in derived(&r.s) {
        let given = r.done.contains(l);
        let Some(f) = r.s.field_mut(l) else { continue };
        f.value = match (&f.value, v) {
            (Value::Pool(n, m), Value::Pool(_, max)) if given => Value::Pool(*n, if l == "이성" { max } else if *m == 10 && *n <= 10 { max.max(*n) } else { *m }),
            (old, _) if given => old.clone(),
            (_, v) => v,
        };
    }
    let read = r.done.len();
    r.s.check()?;
    Ok(Import { sheet: r.s, read, skipped: r.skipped })
}

fn x_value(x: &serde_json::Map<String, Json>) -> Json { Json::Object(x.iter().filter(|(k, _)| *k != "label").map(|(k, v)| (k.clone(), v.clone())).collect()) }

/// 구글 시트의 Apps Script에 붙여 넣을 코드. 항목 이름표는 이 파일의 표에서 만든다.
pub fn apps_script() -> String {
    let mut labels = serde_json::Map::new();
    let kind = |n: &str| if PERSON.contains(&n) || STORY.contains(&n) || GOODS.contains(&n) || n == "이름" || n == "피해 보너스" { "글" } else if ["체력", "이성", "마력"].contains(&n) { "현재/최대" } else { "수" };
    let all = STATS.iter().map(|s| s.0).chain(PERSON).chain(STORY).chain(GOODS).chain(SKILLS.iter().map(|s| s.0)).chain(ALIASES.iter().map(|a| a.0));
    for n in all {
        for a in [n].into_iter().chain(ALIASES.iter().filter(|x| x.0 == n).flat_map(|x| x.1.iter().copied())) {
            labels.entry(norm(a)).or_insert_with(|| Json::from(vec![n, kind(n)]));
        }
    }
    include_str!("sheet_export.js").replace("/*LABELS*/{}", &Json::Object(labels).to_string())
}

/// 손으로 만들거나 다른 도구로 바꿀 때 참고할 예.
pub const EXAMPLE: &str = r#"{
  "이름": "이하늘", "직업": "기자", "나이": 29,
  "근력": 50, "건강": 60, "크기": 55, "민첩": 70,
  "외모": 65, "지능": 80, "정신": 60, "교육": 75,
  "행운": 55, "체력": "9/11", "이성": 58, "마력": 12,
  "기능": { "관찰력": 65, "자료조사": 70, "언어(영어)": 40 },
  "무기": [ { "이름": "38구경 리볼버", "기능": "사격(권총)", "피해": "1d10", "장탄": "6" } ],
  "소지품": "수첩, 카메라"
}"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn derived_values_follow_the_rules() {
        for (sum, want) in [(64, ("-2", -2)), (65, ("-1", -1)), (84, ("-1", -1)), (85, ("0", 0)), (125, ("+1d4", 1)), (164, ("+1d4", 1)), (165, ("+1d6", 2)), (204, ("+1d6", 2)), (245, ("+2d6", 3)), (285, ("+3d6", 4))] {
            assert_eq!(build(sum), (want.0.to_string(), want.1), "{sum}");
        }
        assert_eq!(build(205), ("+2d6".into(), 3));
        let mut s = template();
        for (l, n) in [("근력", 80), ("크기", 60), ("민첩", 70), ("건강", 55), ("정신", 63), ("교육", 71)] { set(&mut s, l, Value::Number(n)); }
        recalculate(&mut s);
        let v = |s: &Sheet, l: &str| s.field(l).unwrap().value.clone();
        assert_eq!((v(&s, "체력"), v(&s, "마력"), v(&s, "이동력"), v(&s, "피해 보너스")), (Value::Pool(11, 11), Value::Pool(12, 12), Value::Number(9), Value::Text("+1d4".into())));
        assert_eq!((v(&s, "회피"), v(&s, "언어(모국어)")), (Value::Number(35), Value::Number(71)));
        // 다친 몸과 올려 둔 기능은 다시 계산해도 그대로다.
        set(&mut s, "체력", Value::Pool(4, 11));
        set(&mut s, "회피", Value::Number(60));
        set(&mut s, "이성", Value::Pool(41, 99));
        set(&mut s, "크툴루 신화", Value::Number(5));
        set(&mut s, "나이", Value::Text("52세".into()));
        recalculate(&mut s);
        assert_eq!((v(&s, "체력"), v(&s, "회피"), v(&s, "이성"), v(&s, "이동력")), (Value::Pool(4, 11), Value::Number(60), Value::Pool(41, 94), Value::Number(7)));
        assert_eq!(damage(&s, &s.weapons[0]), "1d3+(1d4)");
    }

    #[test]
    fn labels_are_unique_and_the_example_reads() {
        let t = template();
        let mut seen = BTreeSet::new();
        for f in t.sections.iter().flat_map(|s| &s.fields) { assert!(seen.insert(f.label.clone()), "{}", f.label); }
        let i = import(EXAMPLE).unwrap();
        assert!(i.skipped.is_empty(), "{:?}", i.skipped);
        let v = |l: &str| i.sheet.field(l).unwrap().value.clone();
        assert_eq!((i.sheet.name.as_str(), v("근력"), v("체력"), v("이성"), v("마력")), ("이하늘", Value::Number(50), Value::Pool(9, 11), Value::Pool(58, 99), Value::Pool(12, 12)));
        assert_eq!((v("언어(영어)"), v("회피"), v("나이")), (Value::Number(40), Value::Number(35), Value::Text("29".into())));
        assert_eq!((i.sheet.weapons.len(), i.sheet.weapons[1].skill.as_str()), (2, "사격(권총)"));
        // 내보낸 시트도 그대로 다시 읽는다.
        assert_eq!(import(&i.sheet.to_json()).unwrap().sheet, i.sheet);
    }

    #[test]
    fn english_and_ccfolia_names_are_understood() {
        let i = import(r#"{"Name":"Ann","stats":{"STR":"65 (32/13)","근력":1,"건강(CON)":40,"Siz":50},"HP":{"current":3,"max":9},"skills":{"Spot Hidden":"55%","사격(석궁)":33},"키":170}"#).unwrap();
        let v = |i: &Import, l: &str| i.sheet.field(l).unwrap().value.clone();
        assert_eq!((v(&i, "근력"), v(&i, "건강"), v(&i, "크기"), v(&i, "체력"), v(&i, "관찰력"), v(&i, "사격(석궁)"), v(&i, "사격(권총)")), (Value::Number(65), Value::Number(40), Value::Number(50), Value::Pool(3, 9), Value::Number(55), Value::Number(33), Value::Number(20)));
        assert_eq!(i.skipped, ["키"]);
        let c = r#"{"kind":"character","data":{"name":"박탐정","memo":"사립탐정","status":[{"label":"HP","value":11,"max":13},{"label":"SAN","value":48,"max":99}],"params":[{"label":"STR","value":"70"},{"label":"DEX","value":"45"}],
            "commands":"CC<={SAN} 【SAN 체크】\nCC<=75 【관찰력】\nCCB<=40 권총\nCC<={DEX}*5 민첩x5\nCC<=80 아이디어\n1d3+{DB} 피해"}}"#;
        let i = import(c).unwrap();
        assert_eq!((i.sheet.name.as_str(), v(&i, "체력"), v(&i, "이성"), v(&i, "근력"), v(&i, "관찰력"), v(&i, "사격(권총)")), ("박탐정", Value::Pool(11, 13), Value::Pool(48, 99), Value::Number(70), Value::Number(75), Value::Number(40)));
        assert!(i.sheet.field("아이디어").is_none() && i.skipped.is_empty(), "{:?}", i.skipped);
        for bad in ["", "[]", "{", r#"{"가":"나"}"#] { assert!(import(bad).is_err(), "{bad}"); }
    }

    #[test]
    fn script_has_every_label() {
        let s = apps_script();
        assert!(!s.contains("/*LABELS*/") && s.contains(r#""str":["근력","수"]"#) && s.contains(r#""hp":["체력","현재/최대"]"#));
        if let Ok(p) = std::env::var("RUSTTABLE_SCRIPT_OUT") { std::fs::write(p, s).unwrap(); }
    }
}
