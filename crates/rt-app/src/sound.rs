//! 소리. 창이 최소화돼도 끊기지 않도록 전용 스레드가 재생과 페이드를 맡는다.
use rodio::{buffer::SamplesBuffer, Decoder, DeviceSinkBuilder, MixerDeviceSink, Player, Source};
use rt_core::table::AssetHash;
use std::{io::Cursor, sync::{mpsc, Arc}, time::{Duration, Instant}};

type Bytes = Arc<Vec<u8>>;

struct Shared(Bytes);
impl AsRef<[u8]> for Shared { fn as_ref(&self) -> &[u8] { &self.0 } }

fn decoder(b: Bytes) -> Result<Decoder<Cursor<Shared>>, String> {
    let len = b.len() as u64;
    Decoder::builder().with_data(Cursor::new(Shared(b))).with_byte_len(len).with_seekable(true).build().map_err(|_| "소리로 읽을 수 없는 파일입니다".to_string())
}

pub fn duration(b: Bytes) -> Result<f32, String> {
    let d = decoder(b)?;
    let secs = match d.total_duration() {
        Some(t) => t.as_secs_f32(),
        // 길이가 적혀 있지 않은 파일은 끝까지 읽어 센다.
        None => { let per_sec = d.sample_rate().get() as f32 * d.channels().get() as f32; d.count() as f32 / per_sec }
    };
    if secs > 0.0 { Ok(secs) } else { Err("소리가 들어 있지 않은 파일입니다".into()) }
}

/// 소리 전체를 `n`칸으로 나눠 칸마다 가장 큰 진폭을 구한다. 가장 큰 칸이 1이 된다.
pub fn peaks(b: Bytes, n: usize) -> Vec<f32> {
    let Ok(d) = decoder(b) else { return vec![] };
    let (mut parts, mut top, mut k) = (vec![], 0f32, 0);
    for s in d {
        top = top.max(s.abs());
        k += 1;
        if k == 512 { parts.push(top); (top, k) = (0.0, 0); }
    }
    if k > 0 { parts.push(top); }
    if parts.is_empty() { return vec![]; }
    let bin = |i: usize| { let a = i * parts.len() / n; let b = ((i + 1) * parts.len() / n).max(a + 1).min(parts.len()); parts[a..b].iter().cloned().fold(0.0, f32::max) };
    let v: Vec<f32> = (0..n).map(bin).collect();
    let max = v.iter().cloned().fold(0.001, f32::max);
    v.into_iter().map(|x| x / max).collect()
}

/// 지금 나야 하는 소리 하나. 멈춰 있지 않으면 `since`부터 `at`에서 흘러간다.
#[derive(Clone)]
pub struct Play { pub hash: AssetHash, pub bytes: Bytes, pub at: f32, pub since: Instant, pub secs: f32, pub paused: bool, pub effect: bool, pub repeat: bool, pub volume: f32 }

impl Play {
    fn pos(&self) -> Duration {
        let t = if self.paused { self.at } else { self.at + self.since.elapsed().as_secs_f32() };
        Duration::from_secs_f32(if self.repeat && self.secs > 0.0 { t % self.secs } else { t }.max(0.0))
    }
    /// 반복하는 소리는 끝과 처음이 이어져 있다.
    fn away(&self, p: Duration) -> Duration {
        let d = self.pos().abs_diff(p);
        if self.repeat { d.min(Duration::from_secs_f32(self.secs.max(0.0)).abs_diff(d)) } else { d }
    }
}

pub enum Cmd {
    /// 나야 하는 소리를 모두 적는다. 빠진 것은 멎는다.
    Sync(Vec<Play>),
    Volume { music: f32, effect: f32, dice: f32 },
    /// 주사위 소리. 앞의 것은 언제나 멎는다.
    Dice(Option<Arc<Vec<f32>>>),
}

pub struct Sound { tx: mpsc::Sender<Cmd> }

impl Default for Sound {
    fn default() -> Self {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || run(rx));
        Sound { tx }
    }
}

impl Sound { pub fn send(&self, c: Cmd) { let _ = self.tx.send(c); } }

/// 재생 중인 소리와 페이드 상태.
struct Voice { play: Play, player: Player, level: f32, target: f32, gone: bool }

fn start(o: &MixerDeviceSink, p: &Play, at: Duration) -> Option<Player> {
    let d = decoder(p.bytes.clone()).ok()?;
    let player = Player::connect_new(o.mixer());
    player.set_volume(0.0);
    player.append(d);
    if at > Duration::from_millis(200) { let _ = player.try_seek(at); }
    Some(player)
}

fn run(rx: mpsc::Receiver<Cmd>) {
    const STEP: Duration = Duration::from_millis(30);
    let mut out: Option<MixerDeviceSink> = None;
    let mut voices: Vec<Voice> = vec![];
    let mut dice: Option<Player> = None;
    let (mut music, mut effect, mut rattle) = (0.6, 0.8, 0.7);
    // 소리 장치가 없는 PC에서도 나머지 기능은 그대로 쓸 수 있어야 한다.
    let open = |out: &mut Option<MixerDeviceSink>| if out.is_none() {
        *out = DeviceSinkBuilder::open_default_sink().ok();
        if let Some(o) = out { o.log_on_drop(false); }
    };
    loop {
        let cmd = match rx.recv_timeout(if voices.is_empty() { Duration::from_secs(3600) } else { STEP }) {
            Ok(c) => Some(c),
            Err(mpsc::RecvTimeoutError::Timeout) => None,
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
        };
        match cmd {
            Some(Cmd::Volume { music: m, effect: e, dice: d }) => { (music, effect, rattle) = (m, e, d); if let Some(p) = &dice { p.set_volume(d * d); } }
            Some(Cmd::Dice(s)) => {
                if let Some(p) = dice.take() { p.stop(); }
                let Some(s) = s.filter(|_| rattle > 0.0) else { continue };
                open(&mut out);
                let Some(o) = &out else { continue };
                let p = Player::connect_new(o.mixer());
                p.set_volume(rattle * rattle);
                p.append(SamplesBuffer::new(std::num::NonZero::new(1).unwrap(), std::num::NonZero::new(crate::dice3d::RATE).unwrap(), s.to_vec()));
                dice = Some(p);
            }
            Some(Cmd::Sync(list)) => {
                if !list.is_empty() { open(&mut out); }
                for v in &mut voices { if !list.iter().any(|p| p.hash == v.play.hash) { (v.gone, v.target) = (true, 0.0); } }
                let Some(o) = &out else { continue };
                for p in list {
                    let target = if p.paused { 0.0 } else { 1.0 };
                    if let Some(v) = voices.iter_mut().find(|v| !v.gone && v.play.hash == p.hash) {
                        if v.player.empty() {
                            if let Some(n) = start(o, &p, p.pos()) { v.player = n; }
                        } else if p.away(v.player.get_pos()) > Duration::from_millis(400) { let _ = v.player.try_seek(p.pos()); }
                        if !p.paused { v.player.play(); }
                        (v.target, v.play) = (target, p);
                    } else if let Some(player) = start(o, &p, p.pos()) {
                        // 짧은 효과음의 첫소리가 잘리지 않게 한다.
                        if p.paused { player.pause(); }
                        voices.push(Voice { level: if p.effect { target } else { 0.0 }, target, player, play: p, gone: false });
                    }
                }
            }
            None => {}
        }
        for v in &mut voices {
            let step = STEP.as_secs_f32() / if v.play.effect { 0.09 } else { 1.2 };
            v.level += (v.target - v.level).clamp(-step, step);
            v.player.set_volume(v.level * v.level * v.play.volume * v.play.volume * if v.play.effect { effect } else { music });
            if v.level <= 0.0 && v.target == 0.0 { v.player.pause(); }
            // 반복하는 소리는 끝나는 대로 다시 건다.
            if v.player.empty() && v.play.repeat && !v.play.paused && !v.gone { if let Some(p) = out.as_ref().and_then(|o| start(o, &v.play, Duration::ZERO)) { v.player = p; } }
        }
        voices.retain(|v| !v.gone || (v.level > 0.0 && !v.player.empty()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 0.5초짜리 16비트 모노 WAV.
    fn wav() -> Vec<u8> {
        let (rate, n) = (8000u32, 4000u32);
        let mut b = b"RIFF".to_vec();
        b.extend((36 + n * 2).to_le_bytes());
        b.extend(b"WAVEfmt ");
        b.extend(16u32.to_le_bytes());
        for v in [1u16, 1] { b.extend(v.to_le_bytes()); }
        b.extend(rate.to_le_bytes());
        b.extend((rate * 2).to_le_bytes());
        for v in [2u16, 16] { b.extend(v.to_le_bytes()); }
        b.extend(b"data");
        b.extend((n * 2).to_le_bytes());
        for i in 0..n { b.extend((((i as f32 * 0.3).sin() * 9000.0) as i16).to_le_bytes()); }
        b
    }

    #[test]
    fn reads_length_and_seeks() {
        let b = Arc::new(wav());
        assert!((duration(b.clone()).unwrap() - 0.5).abs() < 0.01);
        let mut d = decoder(b).unwrap();
        d.try_seek(Duration::from_millis(250)).unwrap();
        let rest = d.count();
        assert!((1900..=2100).contains(&rest), "{rest}");
        assert!(duration(Arc::new(b"nope".to_vec())).is_err());
        let p = peaks(Arc::new(wav()), 40);
        assert!(p.len() == 40 && p.iter().all(|v| (0.5..=1.0).contains(v)));
        assert!(peaks(Arc::new(b"nope".to_vec()), 40).is_empty());
    }

    #[test]
    fn looping_position_wraps() {
        let p = Play { hash: [0; 32], bytes: Arc::new(vec![]), at: 9.9, since: Instant::now() - Duration::from_secs(1), secs: 10.0, paused: false, effect: false, repeat: true, volume: 1.0 };
        assert!((0.85..1.1).contains(&p.pos().as_secs_f32()));
        assert!(Play { since: Instant::now(), ..p.clone() }.away(Duration::from_millis(50)) < Duration::from_millis(400));
        assert!((9.85..10.0).contains(&Play { paused: true, repeat: false, ..p }.pos().as_secs_f32()));
    }
}
