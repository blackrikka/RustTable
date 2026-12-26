//! 에셋을 한꺼번에 얼마나 보내 둘지 정한다.
use std::{collections::VecDeque, time::{Duration, Instant}};

/// 조각 하나의 크기. 느린 회선에서는 한 조각만으로도 오래 걸리므로 작게 자른다.
const CHUNK: usize = 16 * 1024;
const LEAST: usize = 2 * 1024;
/// 이만큼 더 늦어지는 것까지는 괜찮다고 본다.
const TARGET: f64 = 0.04;
const MAX: f64 = 8.0 * 1024.0 * 1024.0;
/// 이만큼마다 잠깐 줄을 비우고 회선의 본래 왕복을 다시 잰다.
const SPAN: Duration = Duration::from_secs(10);
/// 한 번 판단하는 데 쓰는 가장 짧은 시간. 무선이 잠깐 멈칫하는 것보다 길어야 한다.
const ROUND: f64 = 0.15;

/// 확인이 돌아오는 시간이 늘면 어딘가에 줄이 생긴 것이므로 보내는 양을 줄이고, 그대로면 늘린다.
/// 잠깐 흔들린 것에 움츠러들지 않도록 한 차례 동안 가장 빨랐던 왕복만 보고 판단한다.
pub struct Pacer {
    window: f64,
    /// 보내고 아직 확인받지 못한 바이트.
    pub out: usize,
    /// 이번 차례에 가장 많았던 `out`.
    most: usize,
    flying: VecDeque<(Instant, usize)>,
    /// 줄이 없을 때의 왕복.
    base: f64,
    since: Instant,
    /// 본래 왕복을 다시 재는 중이면 그 뒤에 되돌릴 창.
    probe: Option<f64>,
    /// 이번 차례의 시작과 가장 짧은 왕복.
    round: (Instant, f64),
    /// 처음 줄이 생길 때까지는 빠르게 늘린다.
    fast: bool,
    free: bool,
}

impl Pacer {
    /// 같은 PC 안의 연결이라 조절하지 않는다.
    pub fn open(now: Instant) -> Pacer { Pacer { window: MAX, free: true, ..Pacer::new(now) } }
    pub fn new(now: Instant) -> Pacer {
        Pacer { window: 4.0 * LEAST as f64, out: 0, most: 0, flying: VecDeque::new(), base: f64::MAX, since: now, probe: None, round: (now, f64::MAX), fast: true, free: false }
    }
    pub fn chunk(&self) -> usize { (self.window as usize / 4).clamp(LEAST, CHUNK) }
    pub fn ready(&self, n: usize) -> bool { self.out == 0 || (self.out + n) as f64 <= self.window }
    pub fn sent(&mut self, n: usize, now: Instant) {
        self.out += n;
        self.most = self.most.max(self.out);
        self.flying.push_back((now, n));
    }
    pub fn acked(&mut self, mut bytes: usize, now: Instant) {
        while bytes > 0 {
            let Some((at, left)) = self.flying.front_mut() else { return };
            let n = bytes.min(*left);
            (bytes, *left, self.out) = (bytes - n, *left - n, self.out - n);
            if *left > 0 { return; }
            // 이번 차례가 시작되기 전에 보낸 것은 앞서 줄인 효과를 보여 주지 못한다.
            let (sent, took) = (*at, now.saturating_duration_since(*at).as_secs_f64());
            self.flying.pop_front();
            if sent >= self.round.0 { self.round.1 = self.round.1.min(took); }
        }
        let took = self.round.1;
        if !self.free && took < f64::MAX && now.saturating_duration_since(self.round.0).as_secs_f64() >= took.max(ROUND) { self.judge(took, now); }
    }
    fn judge(&mut self, took: f64, now: Instant) {
        if let Some(w) = self.probe.take() {
            // 회선이 바뀌었으면 처음처럼 빠르게 맞춰 간다.
            self.fast |= took > self.base * 1.5 || took * 1.5 < self.base;
            (self.base, self.since, self.window) = (took, now, w);
            (self.round, self.most) = ((now, f64::MAX), self.out);
            return;
        }
        self.base = self.base.min(took);
        let base = self.base;
        let late = (took - base) / TARGET;
        // 보낸 양 ÷ 걸린 시간이 회선 속도이므로, 줄이 조금만 남을 만큼으로 줄인다.
        if late > 1.0 { self.window *= ((base + TARGET * 0.5) / took).max(0.3); }
        // 다 쓰지 않았으면 더 보내도 되는지 알 수 없다.
        else if self.most as f64 >= self.window * 0.6 {
            // 줄 하나 늘리는 데 드는 양은 먼 회선일수록 창의 작은 부분이다. 그만큼만 움직여야 출렁이지 않는다.
            if self.fast && late < 0.4 { self.window *= 1.6; } else { self.window += (LEAST as f64 + self.window * TARGET / took * 0.3) * (1.0 - late * 1.3); }
        }
        self.fast &= late < 0.4;
        self.window = self.window.clamp(LEAST as f64, MAX);
        if now.saturating_duration_since(self.since) > SPAN {
            self.probe = Some(self.window);
            self.window = (self.window * base / took * 0.5).max(LEAST as f64);
        }
        (self.round, self.most) = ((now, f64::MAX), self.out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 초당 `rate` 바이트, 왕복 `rtt`인 회선에서 `secs`초 동안 보내 본다. `shake`이면 이따금 0.09초씩 멈칫하고, 오가는 것이 15ms 단위로 뭉친다.
    /// (회선을 쓴 비율, 뒤쪽 절반에서 가장 길었던 줄)
    fn run(p: &mut Pacer, start: Instant, rate: f64, rtt: f64, secs: f64, shake: bool) -> (f64, f64) {
        let (mut t, mut free, mut sent, mut worst, mut stall) = (0.0f64, 0.0f64, 0.0, 0.0f64, 0.4f64);
        let mut acks: VecDeque<(f64, usize)> = VecDeque::new();
        let at = |t: f64| start + Duration::from_secs_f64(t);
        while t < secs {
            while acks.front().is_some_and(|a| a.0 <= t) { let n = acks.pop_front().unwrap().1; p.acked(n, at(t)); }
            loop {
                let n = p.chunk();
                if !p.ready(n) { break }
                p.sent(n, at(t));
                free = free.max(t) + n as f64 / rate;
                let mut back = free + rtt;
                if shake { let q = |t: f64| (t / 0.0156).ceil() * 0.0156; back = q(q(free + rtt / 2.0) + rtt / 2.0); while back > stall + 0.09 { stall += 0.37; } if back > stall { back = stall + 0.09; } }
                acks.push_back((back.max(acks.back().map_or(0.0, |a| a.0)), n));
                sent += n as f64;
            }
            if t > secs / 2.0 { worst = worst.max(free - t); }
            t = acks.front().map_or(t, |a| a.0).max(t + 1e-4);
        }
        let left = p.out;
        p.acked(left, at(secs + 1.0));
        let used = sent / rate / secs;
        println!("{rate} {rtt} {shake}: 줄 {worst:.3}초, {:.0}%", used * 100.0);
        (used, worst)
    }

    #[test]
    fn fills_the_link_without_queueing() {
        for (rate, rtt) in [(1.25e5, 0.05), (1.25e6, 0.02), (1.25e6, 0.2), (1.25e7, 0.03), (1.0e8, 0.001)] {
            let (used, worst) = run(&mut Pacer::new(Instant::now()), Instant::now(), rate, rtt, 30.0, false);
            assert!(worst < 0.17 && used > 0.75);
        }
    }

    #[test]
    fn keeps_going_on_a_shaky_link() {
        for (rate, rtt) in [(1.25e5, 0.05), (1.25e6, 0.03), (6e6, 0.05), (1.25e7, 0.02)] {
            let (used, worst) = run(&mut Pacer::new(Instant::now()), Instant::now(), rate, rtt, 30.0, true);
            assert!(worst < 0.17 && used > 0.75);
        }
    }

    #[test]
    fn adapts_when_the_link_changes() {
        let now = Instant::now();
        let mut p = Pacer::new(now);
        run(&mut p, now, 1.25e7, 0.03, 10.0, false);
        let (used, worst) = run(&mut p, now + Duration::from_secs(20), 5e5, 0.15, 40.0, false);
        assert!(worst < 0.17 && used > 0.75);
        let (used, _) = run(&mut p, now + Duration::from_secs(70), 1.25e7, 0.03, 20.0, false);
        assert!(used > 0.6);
    }
}
