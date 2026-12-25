//! 주사위 식 파서와 굴림.
//!
//! ```text
//! 판정   := 합 (비교 합)?
//! 합     := 곱 (('+'|'-') 곱)*
//! 곱     := 단항 (('*'|'/') 단항)*
//! 단항   := '-' 단항 | 수 | 주사위 | '(' 판정 ')'
//! 주사위 := 수? 'd' (수|'%') '!'? (('kh'|'kl'|'dh'|'dl') 수?)?
//! ```
//! 비교의 왼쪽이 주사위 하나뿐이면 조건을 만족한 개수를 세고(`5d10>=8`),
//! 계산식이면 전체 합을 목표와 비교한다(`1d20+5>=15`).
use rand::Rng;
use serde::{Deserialize, Serialize};
use std::fmt::Write;

/// 식 하나가 굴릴 수 있는 주사위 수(폭발 포함).
const MAX_DICE: u32 = 1000;
const MAX_SIDES: u32 = 1_000_000;
const MAX_LEN: usize = 200;
const MAX_DEPTH: u32 = 32;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Cmp { Ge, Le, Gt, Lt, Eq }

impl Cmp {
    fn test(self, a: i64, b: i64) -> bool {
        match self {
            Cmp::Ge => a >= b,
            Cmp::Le => a <= b,
            Cmp::Gt => a > b,
            Cmp::Lt => a < b,
            Cmp::Eq => a == b,
        }
    }
    fn sym(self) -> &'static str {
        match self { Cmp::Ge => "≥", Cmp::Le => "≤", Cmp::Gt => ">", Cmp::Lt => "<", Cmp::Eq => "=" }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Keep { High(u32), Low(u32) }

#[derive(Clone, Copy, Debug, PartialEq)]
struct Dice { count: u32, sides: u32, explode: bool, keep: Option<Keep> }

#[derive(Clone, Debug, PartialEq)]
enum Expr {
    Num(i64),
    Dice(Dice),
    Neg(Box<Expr>),
    Bin(char, Box<Expr>, Box<Expr>),
    Check(Box<Expr>, Cmp, Box<Expr>),
}

/// 굴림 결과. 호스트가 만들어 모든 참가자에게 같은 값을 보낸다.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Roll {
    pub expr: String,
    /// 눈을 펼친 풀이. 제외한 눈은 `~3~`, 폭발한 눈은 `10!`로 적는다.
    pub detail: String,
    pub total: i64,
    pub outcome: Outcome,
    /// 굴린 눈 하나하나. 3D 주사위가 이 값대로 멈춘다.
    pub dice: Vec<Die>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Die { pub sides: u32, pub value: u32, pub kept: bool }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Outcome {
    /// 합계
    Sum,
    /// 성공 개수 (`total`이 개수)
    Successes,
    /// 목표 달성 여부 (`total`은 굴린 합)
    Check(bool),
    /// CoC 7판 판정 (`total`은 굴린 값)
    Level(Grade),
}

/// CoC 7판의 성공 단계. 낮은 것부터 늘어놓았다.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Grade { Fumble, Fail, Regular, Hard, Extreme, Critical }

impl Grade {
    pub fn of(roll: i64, target: i64) -> Grade {
        // 성공률이 50 미만이면 96부터 대실패다.
        let fumble = if target < 50 { 96 } else { 100 };
        match roll {
            1 => Grade::Critical,
            r if r >= fumble => Grade::Fumble,
            r if r <= target / 5 => Grade::Extreme,
            r if r <= target / 2 => Grade::Hard,
            r if r <= target => Grade::Regular,
            _ => Grade::Fail,
        }
    }
    pub fn success(self) -> bool { self >= Grade::Regular }
    pub fn name(self) -> &'static str {
        match self { Grade::Fumble => "대실패", Grade::Fail => "실패", Grade::Regular => "보통 성공", Grade::Hard => "어려운 성공", Grade::Extreme => "극단적 성공", Grade::Critical => "대성공" }
    }
}

impl Outcome {
    pub fn success(self, total: i64) -> bool {
        match self { Outcome::Sum => true, Outcome::Successes => total > 0, Outcome::Check(ok) => ok, Outcome::Level(g) => g.success() }
    }
}

/// `cc<=65`, `cc(1)<=65`(보너스 주사위), `cc(-1)<=65`(페널티 주사위).
fn call(src: &str, rng: &mut impl Rng) -> Option<Result<Roll, String>> {
    let s: String = src.chars().filter(|c| !c.is_whitespace()).map(|c| c.to_ascii_lowercase()).collect();
    let (head, target) = s.strip_prefix("cc")?.split_once("<=")?;
    Some((|| {
        let bonus: i64 = match head { "" => 0, h => h.strip_prefix('(').and_then(|h| h.strip_suffix(')')).and_then(|h| h.parse().ok()).ok_or("보너스 주사위는 cc(1)<=65, 페널티 주사위는 cc(-1)<=65 처럼 적어 주세요")? };
        if bonus.abs() > 5 { return Err("보너스와 페널티 주사위는 5개까지입니다".to_string()); }
        let mut ev = Eval { rng, left: 0, detail: String::new(), dice: vec![] };
        let target = parse(target)?;
        // 목표에는 숫자 계산만 쓸 수 있다.
        let target = ev.eval(&target).map_err(|e| if e.contains("주사위") { "CoC 판정의 목표에는 주사위를 쓸 수 없습니다".into() } else { e })?;
        let unit = ev.rng.gen_range(0..10);
        let all: Vec<i64> = (0..=bonus.abs()).map(|_| match ev.rng.gen_range(0..10) * 10 + unit { 0 => 100, n => n }).collect();
        let total = if bonus < 0 { *all.iter().max().unwrap() } else { *all.iter().min().unwrap() };
        let used = all.iter().position(|v| *v == total).unwrap();
        let dice = all.iter().enumerate().map(|(i, v)| Die { sides: 100, value: *v as u32, kept: i == used }).collect();
        let list: Vec<String> = all.iter().enumerate().map(|(i, v)| if i == used { v.to_string() } else { format!("~{v}~") }).collect();
        let kind = match bonus { 0 => String::new(), b if b > 0 => format!(" 보너스 {b}"), b => format!(" 페널티 {}", -b) };
        Ok(Roll { expr: src.trim().to_string(), detail: format!("[{}]{kind} ≤ {target} (어려움 {}, 극단 {})", list.join(", "), target / 2, target / 5), total, outcome: Outcome::Level(Grade::of(total, target)), dice })
    })())
}

/// 이 식에서 나올 수 있는 가장 큰 값. 대실패한 이성 판정에 쓴다.
pub fn highest(src: &str) -> Result<i64, String> {
    fn max(e: &Expr) -> i64 {
        match e {
            Expr::Num(n) => *n,
            Expr::Dice(d) => d.keep.map_or(d.count, |k| match k { Keep::High(n) | Keep::Low(n) => n.min(d.count) }) as i64 * d.sides as i64,
            Expr::Neg(e) => -max(e),
            Expr::Bin(op, a, b) => { let (a, b) = (max(a), max(b)); match op { '+' => a.saturating_add(b), '-' => a.saturating_sub(b), '*' => a.saturating_mul(b), _ => a.checked_div_euclid(b).unwrap_or(0) } }
            Expr::Check(..) => 1,
        }
    }
    parse(src).map(|e| max(&e))
}

pub fn roll(src: &str, rng: &mut impl Rng) -> Result<Roll, String> {
    if let Some(r) = call(src, rng) { return r; }
    let expr = parse(src)?;
    let mut ev = Eval { rng, left: MAX_DICE, detail: String::new(), dice: vec![] };
    let (total, outcome) = match &expr {
        Expr::Check(l, c, r) => ev.check(l, *c, r)?,
        e => (ev.eval(e)?, Outcome::Sum),
    };
    Ok(Roll { expr: src.trim().to_string(), detail: ev.detail, total, outcome, dice: ev.dice })
}

struct Eval<'a, R> { rng: &'a mut R, left: u32, detail: String, dice: Vec<Die> }

const OVERFLOW: &str = "계산 결과가 너무 큽니다";

impl<R: Rng> Eval<'_, R> {
    fn eval(&mut self, e: &Expr) -> Result<i64, String> {
        match e {
            Expr::Num(n) => {
                let _ = write!(self.detail, "{n}");
                Ok(*n)
            }
            Expr::Dice(d) => Ok(self.dice(d)?.iter().sum()),
            Expr::Neg(e) => {
                self.detail.push('-');
                self.eval(e)?.checked_neg().ok_or_else(|| OVERFLOW.into())
            }
            Expr::Bin(op, l, r) => {
                let mul = matches!(op, '*' | '/');
                let a = self.side(l, mul)?;
                let _ = write!(self.detail, " {} ", match op { '*' => '×', '/' => '÷', c => *c });
                let b = self.side(r, mul || *op == '-')?;
                match op {
                    '+' => a.checked_add(b),
                    '-' => a.checked_sub(b),
                    '*' => a.checked_mul(b),
                    _ if b == 0 => return Err("0으로 나눌 수 없습니다".into()),
                    // 내림 나눗셈: 대부분의 룰에서 소수점은 버린다.
                    _ => a.checked_div_euclid(b),
                }
                .ok_or_else(|| OVERFLOW.into())
            }
            Expr::Check(l, c, r) => {
                self.detail.push('(');
                let (v, o) = self.check(l, *c, r)?;
                self.detail.push(')');
                Ok(match o { Outcome::Check(ok) => ok as i64, _ => v })
            }
        }
    }

    /// 덧셈·뺄셈이 곱셈이나 뺄셈의 피연산자일 때 풀이에도 괄호를 남긴다.
    fn side(&mut self, e: &Expr, tight: bool) -> Result<i64, String> {
        let paren = tight && matches!(e, Expr::Bin('+' | '-', ..));
        if paren { self.detail.push('('); }
        let v = self.eval(e)?;
        if paren { self.detail.push(')'); }
        Ok(v)
    }

    fn check(&mut self, l: &Expr, c: Cmp, r: &Expr) -> Result<(i64, Outcome), String> {
        if let Expr::Dice(d) = l {
            let kept = self.dice(d)?;
            let _ = write!(self.detail, " {} ", c.sym());
            let target = self.eval(r)?;
            let n = kept.iter().filter(|v| c.test(**v, target)).count() as i64;
            return Ok((n, Outcome::Successes));
        }
        let v = self.eval(l)?;
        let _ = write!(self.detail, " {} ", c.sym());
        let target = self.eval(r)?;
        Ok((v, Outcome::Check(c.test(v, target))))
    }

    /// 굴려서 남긴 눈만 돌려준다.
    fn dice(&mut self, d: &Dice) -> Result<Vec<i64>, String> {
        let mut rolls: Vec<(i64, bool)> = Vec::new();
        for _ in 0..d.count {
            loop {
                self.left = self.left.checked_sub(1)
                    .ok_or_else(|| format!("한 번에 굴릴 수 있는 주사위는 {MAX_DICE}개까지입니다"))?;
                let v = self.rng.gen_range(1..=d.sides);
                let boom = d.explode && v == d.sides;
                rolls.push((v as i64, boom));
                if !boom { break; }
            }
        }
        let mut order: Vec<usize> = (0..rolls.len()).collect();
        let n = match d.keep {
            Some(Keep::High(n)) => { order.sort_by_key(|&i| std::cmp::Reverse(rolls[i].0)); n as usize }
            Some(Keep::Low(n)) => { order.sort_by_key(|&i| rolls[i].0); n as usize }
            None => rolls.len(),
        };
        let mut keep = vec![false; rolls.len()];
        order.iter().take(n).for_each(|&i| keep[i] = true);

        self.dice.extend(rolls.iter().zip(&keep).map(|(r, k)| Die { sides: d.sides, value: r.0 as u32, kept: *k }));

        self.detail.push('[');
        for (i, (v, boom)) in rolls.iter().enumerate() {
            if i > 0 { self.detail.push_str(", "); }
            let bang = if *boom { "!" } else { "" };
            let _ = if keep[i] { write!(self.detail, "{v}{bang}") } else { write!(self.detail, "~{v}{bang}~") };
        }
        self.detail.push(']');
        Ok(rolls.iter().zip(&keep).filter(|(_, k)| **k).map(|(r, _)| r.0).collect())
    }
}

fn parse(src: &str) -> Result<Expr, String> {
    if src.len() > MAX_LEN {
        return Err("주사위 식이 너무 깁니다".into());
    }
    let s: Vec<char> = src.chars().filter(|c| !c.is_whitespace()).map(|c| c.to_ascii_lowercase()).collect();
    // 공백을 지우면 "1d6 2"가 1d62로 붙으므로 숫자 사이의 공백은 막는다.
    let words: Vec<&str> = src.split_whitespace().collect();
    if words.windows(2).any(|w| w[0].ends_with(|c: char| c.is_ascii_digit()) && w[1].starts_with(|c: char| c.is_ascii_digit())) {
        return Err("숫자 사이에 +, - 같은 기호가 필요합니다".into());
    }
    if s.is_empty() {
        return Err("굴릴 식을 입력하세요. 예: 2d6+3".into());
    }
    let mut p = Parser { s, i: 0, depth: 0 };
    let e = p.check()?;
    match p.peek() {
        None => Ok(e),
        Some(c) => Err(format!("'{c}'을(를) 이해할 수 없습니다")),
    }
}

struct Parser { s: Vec<char>, i: usize, depth: u32 }

impl Parser {
    fn peek(&self) -> Option<char> { self.s.get(self.i).copied() }

    fn eat(&mut self, t: &str) -> bool {
        let n = t.chars().count();
        let hit = self.s[self.i..].iter().copied().take(n).eq(t.chars());
        if hit { self.i += n; }
        hit
    }

    fn check(&mut self) -> Result<Expr, String> {
        let l = self.sum()?;
        let ops = [(">=", Cmp::Ge), ("<=", Cmp::Le), (">", Cmp::Gt), ("<", Cmp::Lt), ("=", Cmp::Eq)];
        for (t, c) in ops {
            if self.eat(t) {
                return Ok(Expr::Check(Box::new(l), c, Box::new(self.sum()?)));
            }
        }
        Ok(l)
    }

    fn sum(&mut self) -> Result<Expr, String> {
        let mut l = self.product()?;
        while let Some(c @ ('+' | '-')) = self.peek() {
            self.i += 1;
            l = Expr::Bin(c, Box::new(l), Box::new(self.product()?));
        }
        Ok(l)
    }

    fn product(&mut self) -> Result<Expr, String> {
        let mut l = self.unary()?;
        while let Some(c @ ('*' | '/')) = self.peek() {
            self.i += 1;
            l = Expr::Bin(c, Box::new(l), Box::new(self.unary()?));
        }
        Ok(l)
    }

    fn unary(&mut self) -> Result<Expr, String> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err("식이 너무 깊게 중첩되었습니다".into());
        }
        let r = self.unary_inner();
        self.depth -= 1;
        r
    }

    fn unary_inner(&mut self) -> Result<Expr, String> {
        if self.eat("-") {
            return Ok(Expr::Neg(Box::new(self.unary()?)));
        }
        if self.eat("(") {
            let e = self.check()?;
            return if self.eat(")") { Ok(e) } else { Err("닫는 괄호가 없습니다".into()) };
        }
        let n = self.number()?;
        if self.eat("d") {
            return self.dice(n.unwrap_or(1));
        }
        match (n, self.peek()) {
            (Some(n), _) => Ok(Expr::Num(n as i64)),
            (None, Some(c)) => Err(format!("'{c}'을(를) 이해할 수 없습니다")),
            (None, None) => Err("식이 중간에 끝났습니다".into()),
        }
    }

    fn dice(&mut self, count: u32) -> Result<Expr, String> {
        let sides = if self.eat("%") { 100 } else { self.number()?.ok_or("d 뒤에 면 수를 적어 주세요. 예: d20")? };
        if count == 0 || count > MAX_DICE {
            return Err(format!("주사위 개수는 1~{MAX_DICE}개여야 합니다"));
        }
        if sides == 0 || sides > MAX_SIDES {
            return Err(format!("주사위 면 수는 1~{MAX_SIDES}이어야 합니다"));
        }
        let explode = self.eat("!");
        if explode && sides == 1 {
            return Err("1면체는 폭발시킬 수 없습니다".into());
        }
        let mut keep = None;
        for (t, high, drop) in [("kh", true, false), ("kl", false, false), ("dh", false, true), ("dl", true, true)] {
            if self.eat(t) {
                let n = self.number()?.unwrap_or(1);
                if n > count || (!drop && n == 0) {
                    return Err(format!("{t} 뒤의 수는 굴린 개수({count}개) 안이어야 합니다"));
                }
                // 폭발로 늘어난 눈은 남길 개수에 넣을 기준이 룰마다 달라 버리기와 함께 쓰지 못하게 한다.
                if drop && explode {
                    return Err("폭발(!)은 dh/dl과 함께 쓸 수 없습니다. kh/kl을 쓰세요".into());
                }
                let n = if drop { count - n } else { n };
                keep = Some(if high { Keep::High(n) } else { Keep::Low(n) });
                break;
            }
        }
        Ok(Expr::Dice(Dice { count, sides, explode, keep }))
    }

    fn number(&mut self) -> Result<Option<u32>, String> {
        let start = self.i;
        while self.peek().is_some_and(|c| c.is_ascii_digit()) { self.i += 1; }
        if start == self.i { return Ok(None); }
        self.s[start..self.i].iter().collect::<String>().parse().map(Some).map_err(|_| "숫자가 너무 큽니다".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::{rngs::StdRng, SeedableRng};

    fn r(s: &str, seed: u64) -> Roll { roll(s, &mut StdRng::seed_from_u64(seed)).unwrap_or_else(|e| panic!("{s}: {e}")) }
    fn err(s: &str) -> String { roll(s, &mut StdRng::seed_from_u64(1)).expect_err(s) }
    /// 풀이의 대괄호 안에서 (남긴 눈, 버린 눈)을 읽는다.
    fn faces(d: &str) -> (Vec<i64>, Vec<i64>) {
        let body = &d[d.find('[').unwrap() + 1..d.find(']').unwrap()];
        let num = |s: &str| s.trim_matches(|c| c == '~' || c == '!').parse().unwrap();
        let (dropped, kept): (Vec<&str>, Vec<&str>) = body.split(", ").partition(|s| s.starts_with('~'));
        (kept.into_iter().map(num).collect(), dropped.into_iter().map(num).collect())
    }

    #[test]
    fn arithmetic() {
        for (s, v) in [("1+2*3", 7), ("(1+2)*3", 9), ("7/2", 3), ("-3+10", 7), ("10-2-3", 5), ("10-(2-3)", 11), ("2 * -3", -6)] {
            assert_eq!(r(s, 0).total, v, "{s}");
        }
        assert_eq!(r("10-(2-3)", 0).detail, "10 - (2 - 3)");
    }

    #[test]
    fn sum_matches_faces() {
        for seed in 0..200 {
            let x = r("2d6+3", seed);
            let (k, d) = faces(&x.detail);
            assert!(k.len() == 2 && d.is_empty() && k.iter().all(|v| (1..=6).contains(v)));
            assert_eq!(x.total, k.iter().sum::<i64>() + 3);
        }
    }

    #[test]
    fn keep_and_drop() {
        for seed in 0..200 {
            let x = r("2d20kh1", seed);
            let (k, d) = faces(&x.detail);
            assert!(k.len() == 1 && d.len() == 1 && k[0] >= d[0] && x.total == k[0]);
            let x = r("2d20kl", seed);
            let (k, d) = faces(&x.detail);
            assert!(k[0] <= d[0]);
            // 4d6에서 최저 1개 버리기 = 최고 3개 남기기
            assert_eq!(r("4d6dl1", seed), Roll { expr: "4d6dl1".into(), ..r("4d6kh3", seed) });
            let x = r("4d6dh1", seed);
            let (k, d) = faces(&x.detail);
            assert!(k.len() == 3 && k.iter().all(|v| *v <= d[0]));
        }
    }

    #[test]
    fn explode_adds_one_per_max() {
        let mut seen = false;
        for seed in 0..300 {
            let x = r("3d4!", seed);
            let (k, _) = faces(&x.detail);
            assert_eq!(k.len(), 3 + k.iter().filter(|v| **v == 4).count());
            assert_eq!(x.detail.matches('!').count(), k.iter().filter(|v| **v == 4).count());
            seen |= k.len() > 3;
        }
        assert!(seen);
    }

    #[test]
    fn successes_and_checks() {
        for seed in 0..200 {
            let x = r("5d10>=8", seed);
            let (k, _) = faces(&x.detail);
            assert_eq!((x.total, x.outcome), (k.iter().filter(|v| **v >= 8).count() as i64, Outcome::Successes));
            let x = r("1d20+5>=15", seed);
            assert_eq!(x.outcome, Outcome::Check(x.total >= 15));
            let x = r("(5d10>=8)+2", seed);
            let (k, _) = faces(&x.detail);
            assert_eq!(x.total, k.iter().filter(|v| **v >= 8).count() as i64 + 2);
        }
    }

    #[test]
    fn covers_all_faces() {
        let mut hit = [0u32; 20];
        let mut rng = StdRng::seed_from_u64(7);
        for _ in 0..20_000 { hit[roll("d20", &mut rng).unwrap().total as usize - 1] += 1; }
        assert!(hit.iter().all(|n| (800..1200).contains(n)), "{hit:?}");
    }

    #[test]
    fn rejects_bad_input() {
        for s in ["", "2d", "d0", "0d6", "1001d6", "2d6+", "(1+2", "1/0", "abc", "2d20kh3", "1d1!", "99999999999", "1d6 2", "600d6+600d6", "2d6)", "+", "한글", "3d6!dl1"] {
            err(s);
        }
        err(&"(".repeat(150));
        err(&"-".repeat(150));
        err("1d1000000*1000000000*1000000000*1000000000");
    }

    #[test]
    fn coc_grades_and_bonus_dice() {
        let g = Grade::of;
        assert_eq!([g(1, 0), g(13, 65), g(14, 65), g(32, 65), g(33, 65), g(65, 65), g(66, 65), g(99, 65), g(100, 65)],
            [Grade::Critical, Grade::Extreme, Grade::Hard, Grade::Hard, Grade::Regular, Grade::Regular, Grade::Fail, Grade::Fail, Grade::Fumble]);
        assert_eq!([g(95, 49), g(96, 49), g(96, 50), g(100, 120)], [Grade::Fail, Grade::Fumble, Grade::Fail, Grade::Fumble]);
        let mut rng = rand::rngs::StdRng::seed_from_u64(3);
        let mut sum = [0i64; 3];
        for _ in 0..4000 {
            for (i, e) in ["CC(-1) <= 40+20", "cc<=60", "cc(2)<=60"].iter().enumerate() {
                let r = roll(e, &mut rng).unwrap();
                assert!((1..=100).contains(&r.total) && r.dice.len() == [2, 1, 3][i]);
                let kept: Vec<_> = r.dice.iter().filter(|d| d.kept).collect();
                assert_eq!((kept.len(), kept[0].value as i64), (1, r.total));
                let v = r.dice.iter().map(|d| d.value as i64);
                assert_eq!(r.total, if i == 0 { v.max() } else { v.min() }.unwrap());
                assert_eq!(r.outcome, Outcome::Level(Grade::of(r.total, 60)));
                sum[i] += r.total;
            }
        }
        // 평균: 페널티 약 67, 보통 50.5, 보너스 2개 약 25~26
        let avg = sum.map(|s| s as f64 / 4000.0);
        assert!((avg[0] - 67.0).abs() < 2.0 && (avg[1] - 50.5).abs() < 2.0 && (avg[2] - 26.0).abs() < 2.0, "{avg:?}");
        for bad in ["cc", "cc<=", "cc(x)<=5", "cc(9)<=5", "cc<=1d6"] { assert!(roll(bad, &mut rng).is_err(), "{bad}"); }
        assert_eq!((highest("1d6").unwrap(), highest("2d10+1").unwrap(), highest("0").unwrap(), highest("4d6kh3").unwrap()), (6, 21, 0, 18));
    }
}
