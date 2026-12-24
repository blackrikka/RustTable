//! 전투 순서와 상태 이상.
use crate::table::TokenId;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Condition { pub name: String, /** 남은 턴. 없으면 직접 지울 때까지 */ pub turns: Option<u32> }

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub name: String,
    pub init: i32,
    pub token: Option<TokenId>,
    /// 플레이어에게 보이지 않는 참가자.
    pub hidden: bool,
    pub conditions: Vec<Condition>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Tracker {
    pub entries: Vec<Entry>,
    /// 0이면 아직 전투가 시작되지 않았다.
    pub round: u32,
    pub turn: usize,
}

impl Tracker {
    /// 높은 순서로 정렬한다. 진행 중이면 지금 차례인 참가자를 유지한다.
    pub fn sort(&mut self) {
        let cur = self.turn;
        let mut v: Vec<_> = self.entries.drain(..).enumerate().collect();
        v.sort_by_key(|(_, e)| std::cmp::Reverse(e.init));
        self.turn = v.iter().position(|(i, _)| *i == cur).unwrap_or(0);
        self.entries = v.into_iter().map(|(_, e)| e).collect();
    }

    /// 다음 차례로 넘긴다. 상태 이상은 걸린 사람의 차례가 끝날 때 1턴씩 줄어든다.
    pub fn next(&mut self) {
        if self.entries.is_empty() { return; }
        if self.round == 0 {
            self.sort();
            (self.round, self.turn) = (1, 0);
            return;
        }
        if let Some(e) = self.entries.get_mut(self.turn) {
            e.conditions.retain_mut(|c| match &mut c.turns {
                Some(t) => { *t = t.saturating_sub(1); *t > 0 }
                None => true,
            });
        }
        self.turn += 1;
        if self.turn >= self.entries.len() { self.turn = 0; self.round += 1; }
    }

    pub fn remove(&mut self, i: usize) {
        if i >= self.entries.len() { return; }
        self.entries.remove(i);
        if i < self.turn || self.turn >= self.entries.len() { self.turn = self.turn.saturating_sub(1); }
        if self.entries.is_empty() { *self = Tracker::default(); }
    }

    pub fn current(&self) -> Option<&Entry> { if self.round > 0 { self.entries.get(self.turn) } else { None } }

    /// 숨긴 참가자를 뺀 목록. 숨긴 참가자의 차례에는 아무도 가리키지 않는다.
    pub fn public(&self) -> Tracker {
        let turn = if self.current().is_some_and(|e| e.hidden) { usize::MAX } else { self.entries.iter().take(self.turn).filter(|e| !e.hidden).count() };
        Tracker { entries: self.entries.iter().filter(|e| !e.hidden).cloned().collect(), round: self.round, turn }
    }

    pub fn valid(&self) -> bool {
        self.entries.len() <= 200 && self.entries.iter().all(|e| e.name.chars().count() <= 40 && e.conditions.len() <= 20 && e.conditions.iter().all(|c| c.name.chars().count() <= 20))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn t(v: &[(&str, i32, bool)]) -> Tracker {
        Tracker { entries: v.iter().map(|(n, i, h)| Entry { name: n.to_string(), init: *i, token: None, hidden: *h, conditions: vec![] }).collect(), ..Default::default() }
    }

    #[test]
    fn rounds_and_conditions() {
        let mut t = t(&[("a", 5, false), ("b", 15, true), ("c", 10, false)]);
        t.next();
        assert_eq!((t.round, t.current().unwrap().name.as_str()), (1, "b"));
        assert!(t.public().current().is_none());
        t.entries[0].conditions = vec![Condition { name: "중독".into(), turns: Some(2) }, Condition { name: "기절".into(), turns: None }];
        t.next();
        assert_eq!(t.public().current().unwrap().name, "c");
        assert_eq!(t.entries[0].conditions[0].turns, Some(1));
        t.next();
        t.next();
        assert_eq!((t.round, t.turn), (2, 0));
        t.next();
        assert_eq!(t.entries[0].conditions.len(), 1);
        // 중간에 더 빠른 참가자가 들어와도 지금 차례는 그대로다.
        t.entries.push(Entry { name: "d".into(), init: 99, token: None, hidden: false, conditions: vec![] });
        t.sort();
        assert_eq!(t.current().unwrap().name, "c");
        t.remove(0);
        assert_eq!(t.current().unwrap().name, "c");
    }
}
