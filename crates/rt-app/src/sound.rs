//! 소리. 창이 최소화돼도 끊기지 않도록 전용 스레드가 재생과 페이드를 맡는다.
use rodio::{Decoder, DeviceSinkBuilder, MixerDeviceSink, Player, Source};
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

pub enum Cmd {
    /// `started`는 곡의 0초에 해당하는 시각.
    Music { hash: AssetHash, bytes: Bytes, started: Instant },
    /// 멈춘 채로 둔다.
    Pause,
    Stop,
    Effect(Bytes),
    Volume { music: f32, effect: f32 },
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

/// 재생 중인 곡과 페이드 상태.
struct Voice { player: Player, level: f32, target: f32 }

fn run(rx: mpsc::Receiver<Cmd>) {
    const STEP: Duration = Duration::from_millis(30);
    const FADE: f32 = 1.2;
    let mut out: Option<MixerDeviceSink> = None;
    let mut now: Option<(AssetHash, Voice)> = None;
    let mut fading: Vec<Voice> = vec![];
    let (mut music, mut effect) = (0.6, 0.8);
    loop {
        let cmd = match rx.recv_timeout(if now.is_some() || !fading.is_empty() { STEP } else { Duration::from_secs(3600) }) {
            Ok(c) => Some(c),
            Err(mpsc::RecvTimeoutError::Timeout) => None,
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
        };
        // 소리 장치가 없는 PC에서도 나머지 기능은 그대로 쓸 수 있어야 한다.
        if matches!(cmd, Some(Cmd::Music { .. } | Cmd::Effect(_))) && out.is_none() {
            out = DeviceSinkBuilder::open_default_sink().ok();
            if let Some(o) = &mut out { o.log_on_drop(false); }
        }
        let retire = |v: Option<(AssetHash, Voice)>, f: &mut Vec<Voice>| if let Some((_, mut v)) = v { v.target = 0.0; f.push(v); };
        match (cmd, &out) {
            (Some(Cmd::Music { hash, bytes, started }), Some(o)) => {
                let at = started.elapsed();
                if let Some((h, v)) = &mut now {
                    if *h == hash && !v.player.empty() {
                        // 이미 거의 같은 곳을 틀고 있으면 건드리지 않는다.
                        if v.player.get_pos().abs_diff(at) > Duration::from_millis(400) { let _ = v.player.try_seek(at); }
                        v.player.play();
                        v.target = 1.0;
                        continue;
                    }
                }
                retire(now.take(), &mut fading);
                if let Ok(d) = decoder(bytes) {
                    let player = Player::connect_new(o.mixer());
                    player.set_volume(0.0);
                    player.append(d);
                    if at > Duration::from_millis(200) { let _ = player.try_seek(at); }
                    now = Some((hash, Voice { player, level: 0.0, target: 1.0 }));
                }
            }
            (Some(Cmd::Effect(b)), Some(o)) => if let Ok(d) = decoder(b) {
                let p = Player::connect_new(o.mixer());
                p.set_volume(effect);
                p.append(d);
                p.detach();
            },
            (Some(Cmd::Pause), _) => if let Some((_, v)) = &mut now { v.target = 0.0; },
            (Some(Cmd::Stop), _) => retire(now.take(), &mut fading),
            (Some(Cmd::Volume { music: m, effect: e }), _) => (music, effect) = (m, e),
            _ => {}
        }
        let step = STEP.as_secs_f32() / FADE;
        for v in now.iter_mut().map(|(_, v)| v).chain(&mut fading) {
            v.level += (v.target - v.level).clamp(-step, step);
            v.player.set_volume(v.level * v.level * music);
            if v.level <= 0.0 && v.target == 0.0 { v.player.pause(); }
        }
        fading.retain(|v| v.level > 0.0 && !v.player.empty());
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
    }
}
