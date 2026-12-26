//! 파일과 에셋. 읽기, 압축, 디코딩, 디스크 캐시는 모두 별도 스레드에서 해서 화면을 멈추지 않는다.
use eframe::egui::{self, *};
use image::{imageops::FilterType, DynamicImage, ImageReader};
use rt_core::{prop::Shelf, table::{AssetHash, Scene, TokenId}, vtt};
use rt_net::proto::{MAX_ASSET, MAX_IMAGE_SIDE};
use std::{collections::HashMap, io::Cursor, path::{Path, PathBuf}, sync::{mpsc, Arc}};

const TOKEN_SIDE: u32 = 512;
const CACHE_LIMIT: u64 = 2 << 30;
const IMAGES: [&str; 6] = ["png", "jpg", "jpeg", "webp", "bmp", "gif"];
const AUDIO: [&str; 5] = ["mp3", "ogg", "wav", "flac", "m4a"];
const BOTH: [&str; 11] = ["png", "jpg", "jpeg", "webp", "bmp", "gif", "mp3", "ogg", "wav", "flac", "m4a"];
const VTT: [&str; 3] = ["dd2vtt", "uvtt", "df2vtt"];

pub enum Img {
    /// 받는 중이거나 디코딩 중. 값은 전송 진행률.
    Loading(f32),
    Ready(TextureHandle),
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Purpose {
    Map,
    /// 라이브러리에 올린다. 여러 장을 한 번에 고를 수 있다.
    Library(Shelf),
    NewToken([f32; 2]),
    TokenImage(TokenId),
    Handout,
    Audio { effect: Option<bool> },
    Vtt,
    Sheet,
    Script,
    /// 잃어버린 에셋 대신 쓸 파일.
    Repair(AssetHash),
}

#[derive(Clone, Copy, PartialEq)]
pub enum Kind { Image, Audio, Vtt, Sheet, Other }

pub fn kind(p: &Path) -> Kind {
    let e = p.extension().unwrap_or_default().to_string_lossy().to_lowercase();
    let has = |l: &[&str]| l.contains(&e.as_str());
    if has(&IMAGES) { Kind::Image } else if has(&AUDIO) { Kind::Audio } else if has(&VTT) { Kind::Vtt } else if e == "json" { Kind::Sheet } else { Kind::Other }
}

/// 고른 파일을 읽은 결과.
pub struct Picked { pub purpose: Purpose, pub name: String, pub data: Data }
pub enum Data {
    Image { bytes: Arc<Vec<u8>>, size: [u32; 2] },
    Audio { bytes: Arc<Vec<u8>>, secs: f32 },
    Vtt { bytes: Arc<Vec<u8>>, size: [u32; 2], scene: Box<Scene> },
    Text(String),
}

enum Done {
    Texture(AssetHash, Result<ColorImage, String>),
    Thumb(AssetHash, Option<ColorImage>),
    Wave(AssetHash, Vec<f32>),
    /// 캐시를 찾아본 결과. 없으면 호스트에 요청해야 한다.
    Cached(AssetHash, Option<Vec<u8>>),
    Picked(Result<(Picked, Option<(AssetHash, ColorImage)>), String>),
    Note(String),
}

pub enum Out { Picked(Picked), Error(String), Request(AssetHash), Bytes(AssetHash, Vec<u8>) }

pub struct Assets {
    pub images: HashMap<AssetHash, Img>,
    /// 라이브러리에서 보는 작은 그림.
    pub thumbs: HashMap<AssetHash, Img>,
    /// 음원의 파형. 구하는 중이면 비어 있다.
    pub waves: HashMap<AssetHash, Vec<f32>>,
    /// 읽고 있는 파일 수.
    pub busy: usize,
    cache: Option<PathBuf>,
    tx: mpsc::Sender<Done>,
    rx: mpsc::Receiver<Done>,
}

impl Default for Assets {
    fn default() -> Self {
        let (tx, rx) = mpsc::channel();
        let cache = cache_dir();
        if let Some(c) = cache.clone() { std::thread::spawn(move || prune(&c)); }
        Assets { images: HashMap::new(), thumbs: HashMap::new(), waves: HashMap::new(), busy: 0, cache, tx, rx }
    }
}

impl Assets {
    pub fn progress(&mut self, h: AssetHash, p: f32) {
        if let Some(Img::Loading(v)) = self.images.get_mut(&h) { *v = p; }
    }

    fn spawn(&self, ctx: &egui::Context, f: impl FnOnce() -> Done + Send + 'static) {
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        std::thread::spawn(move || { let _ = tx.send(f()); ctx.request_repaint(); });
    }

    /// 디스크 캐시에서 찾고, 없으면 [`Out::Request`]를 낸다.
    pub fn want(&self, ctx: &egui::Context, h: AssetHash) {
        let path = self.cache.as_ref().map(|c| c.join(hex(&h)));
        self.spawn(ctx, move || Done::Cached(h, path.and_then(|p| std::fs::read(p).ok()).filter(|b| rt_net::hash_asset(b) == h)));
    }

    /// 네트워크로 받은 에셋을 다음에 다시 쓰도록 남긴다.
    pub fn keep(&self, h: AssetHash, bytes: &[u8]) {
        let Some(dir) = self.cache.clone() else { return };
        let bytes = bytes.to_vec();
        std::thread::spawn(move || {
            // 쓰다 만 파일이 남지 않도록 다른 이름으로 쓴 뒤 바꾼다.
            let tmp = dir.join(format!("{}.{}.tmp", hex(&h), std::process::id()));
            if std::fs::create_dir_all(&dir).is_ok() && std::fs::write(&tmp, bytes).is_ok() { let _ = std::fs::rename(&tmp, dir.join(hex(&h))); }
        });
    }

    pub fn decode(&self, ctx: &egui::Context, h: AssetHash, bytes: Vec<u8>) {
        let side = max_side(ctx);
        self.spawn(ctx, move || Done::Texture(h, decode(&bytes).map(|i| to_color(i, side))));
    }

    /// 보이는 것만 불러오므로 자료가 많아도 메모리를 적게 쓴다.
    pub fn thumb(&mut self, ctx: &egui::Context, h: AssetHash) -> &Img {
        if !self.thumbs.contains_key(&h) { self.thumbs.insert(h, Img::Loading(0.0)); self.want(ctx, h); }
        &self.thumbs[&h]
    }
    pub fn decode_thumb(&self, ctx: &egui::Context, h: AssetHash, bytes: Vec<u8>) {
        self.spawn(ctx, move || Done::Thumb(h, decode(&bytes).ok().map(small)));
    }
    pub fn wave(&mut self, ctx: &egui::Context, h: AssetHash, bytes: Option<Arc<Vec<u8>>>) -> &[f32] {
        if let (Some(b), false) = (bytes, self.waves.contains_key(&h)) {
            self.waves.insert(h, vec![]);
            self.spawn(ctx, move || Done::Wave(h, crate::sound::peaks(b, 240)));
        }
        self.waves.get(&h).map_or(&[], |v| v)
    }

    pub fn pick(&mut self, ctx: &egui::Context, purpose: Purpose) {
        let (title, ext): (&str, &[&str]) = match purpose {
            Purpose::Map => ("맵 이미지 고르기", &IMAGES),
            Purpose::Audio { .. } => ("음원 고르기", &AUDIO),
            Purpose::Library(s) if s.audio() => ("음원 고르기", &AUDIO),
            Purpose::Repair(_) => ("빠진 자료 대신 쓸 파일 고르기", &BOTH),
            Purpose::Vtt => ("Universal VTT 맵 고르기", &VTT),
            Purpose::Sheet => ("캐릭터 JSON 고르기", &["json"]),
            Purpose::Script => ("Lua 스크립트 고르기", &["lua"]),
            _ => ("이미지 고르기", &IMAGES),
        };
        let dialog = rfd::FileDialog::new().set_title(title).add_filter("파일", ext);
        let side = max_side(ctx);
        // macOS의 파일 창은 메인 스레드에서만 열 수 있다.
        #[cfg(target_os = "macos")]
        let picked = dialog.pick_files();
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            #[cfg(not(target_os = "macos"))]
            let picked = dialog.pick_files();
            for p in picked.unwrap_or_default() {
                let _ = tx.send(Done::Picked(read(p, purpose, side)));
                ctx.request_repaint();
                // 여러 개를 받는 것은 소리와 라이브러리뿐이다.
                if !matches!(purpose, Purpose::Audio { .. } | Purpose::Library(_)) { break; }
            }
        });
    }

    pub fn load(&mut self, ctx: &egui::Context, path: PathBuf, purpose: Purpose) {
        self.busy += 1;
        let side = max_side(ctx);
        self.spawn(ctx, move || Done::Picked(read(path, purpose, side)));
    }

    pub fn export(&self, ctx: &egui::Context, name: &str, ext: &'static str, text: String) {
        let dialog = rfd::FileDialog::new().set_file_name(format!("{}.{ext}", file_name(name))).add_filter(ext, &[ext]);
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        #[cfg(target_os = "macos")]
        let path = dialog.save_file();
        std::thread::spawn(move || {
            #[cfg(not(target_os = "macos"))]
            let path = dialog.save_file();
            if let Some(p) = path {
                let _ = tx.send(Done::Note(match std::fs::write(&p, text) { Ok(()) => format!("저장했습니다: {}", p.display()), Err(e) => format!("저장하지 못했습니다: {e}") }));
                ctx.request_repaint();
            }
        });
    }

    /// 끝난 작업을 거둔다. 이 PC에서 고른 파일은 호출자가 호스트에 올린다.
    pub fn poll(&mut self, ctx: &egui::Context) -> Vec<Out> {
        let mut out = vec![];
        while let Ok(d) = self.rx.try_recv() {
            match d {
                Done::Texture(h, Ok(img)) => self.insert(ctx, h, img),
                Done::Texture(h, Err(_)) => { self.images.insert(h, Img::Failed); }
                Done::Thumb(h, i) => {
                    let i = i.map_or(Img::Failed, |i| Img::Ready(ctx.load_texture("thumb", i, TextureOptions::LINEAR)));
                    self.thumbs.insert(h, i);
                }
                Done::Wave(h, v) => { self.waves.insert(h, v); }
                Done::Cached(h, Some(b)) => out.push(Out::Bytes(h, b)),
                Done::Cached(h, None) => out.push(Out::Request(h)),
                Done::Note(s) => out.push(Out::Error(s)),
                Done::Picked(r) => {
                    self.busy = self.busy.saturating_sub(1);
                    match r {
                        Ok((p, img)) => {
                            match img {
                                // 라이브러리에 올린 그림은 아직 판에 쓰지 않으므로 작은 것만 남긴다.
                                Some((h, i)) if matches!(p.purpose, Purpose::Library(_)) => { let t = ctx.load_texture("thumb", i, TextureOptions::LINEAR); self.thumbs.insert(h, Img::Ready(t)); }
                                Some((h, i)) => self.insert(ctx, h, i),
                                None => {}
                            } out.push(Out::Picked(p)); }
                        Err(e) => out.push(Out::Error(e)),
                    }
                }
            }
        }
        out
    }

    fn insert(&mut self, ctx: &egui::Context, h: AssetHash, img: ColorImage) {
        // 축소해서 볼 때 자글거리지 않도록 밉맵을 쓴다.
        let opt = TextureOptions::LINEAR.with_mipmap_mode(Some(TextureFilter::Linear));
        self.images.insert(h, Img::Ready(ctx.load_texture("asset", img, opt)));
    }
}

/// 자동 검증은 사용자의 캐시를 쓰지 않는다.
fn cache_dir() -> Option<PathBuf> {
    #[cfg(feature = "harness")]
    return std::env::var_os("RUSTTABLE_CACHE").map(PathBuf::from);
    #[cfg(not(feature = "harness"))]
    dirs::cache_dir().map(|d| d.join("RustTable").join("assets"))
}

fn hex(h: &AssetHash) -> String { blake3::Hash::from(*h).to_hex().to_string() }

/// 파일 이름에 쓸 수 없는 문자를 뺀다.
pub fn file_name(s: &str) -> String {
    let n: String = s.chars().map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { '_' } else { c }).collect();
    let n = n.trim().trim_end_matches('.').to_string();
    if n.is_empty() { "이름 없음".into() } else { n }
}

/// 캐시가 한도를 넘으면 오래된 것부터 지운다.
fn prune(dir: &Path) {
    let Ok(list) = std::fs::read_dir(dir) else { return };
    let mut files: Vec<_> = list.flatten().filter_map(|f| { let m = f.metadata().ok()?; Some((m.modified().ok()?, m.len(), f.path())) }).collect();
    files.sort_by(|a, b| b.0.cmp(&a.0));
    let mut sum = 0;
    for (_, len, p) in files {
        sum += len;
        if sum > CACHE_LIMIT { let _ = std::fs::remove_file(p); }
    }
}

fn max_side(ctx: &egui::Context) -> u32 { ctx.input(|i| i.max_texture_side) as u32 }

fn decode(bytes: &[u8]) -> Result<DynamicImage, String> {
    let mut r = ImageReader::new(Cursor::new(bytes)).with_guessed_format().map_err(|e| e.to_string())?;
    // 작은 파일이 거대한 이미지로 풀려 메모리를 다 쓰는 일을 막는다.
    let mut lim = image::Limits::default();
    lim.max_image_width = Some(MAX_IMAGE_SIDE);
    lim.max_image_height = Some(MAX_IMAGE_SIDE);
    lim.max_alloc = Some(1 << 30);
    r.limits(lim);
    r.decode().map_err(|e| match e {
        image::ImageError::Limits(_) => format!("이미지가 너무 큽니다 (한 변 {MAX_IMAGE_SIDE}픽셀까지)"),
        _ => "이미지로 읽을 수 없는 파일입니다".into(),
    })
}

const THUMB: u32 = 200;
fn small(img: DynamicImage) -> ColorImage { to_color(if img.width().max(img.height()) > THUMB { img.thumbnail(THUMB, THUMB) } else { img }, THUMB) }

fn to_color(img: DynamicImage, side: u32) -> ColorImage {
    let img = if img.width() > side || img.height() > side { img.resize(side, side, FilterType::Triangle) } else { img };
    let img = img.into_rgba8();
    ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], &img)
}

/// WebP로 바꿔서 더 작아질 때만 바꾼다.
fn compress(bytes: Vec<u8>, img: &DynamicImage) -> Vec<u8> {
    // WebP 한 변의 한계는 16383픽셀이다.
    if bytes.len() < 300_000 || img.width() > 16_383 || img.height() > 16_383 { return bytes; }
    let rgba = img.to_rgba8();
    match webp::Encoder::from_rgba(&rgba, img.width(), img.height()).encode_simple(false, 85.0) {
        Ok(w) if w.len() < bytes.len() => w.to_vec(),
        _ => bytes,
    }
}

type Read = (Picked, Option<(AssetHash, ColorImage)>);

fn read(path: PathBuf, purpose: Purpose, side: u32) -> Result<Read, String> {
    let name = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let fail = |e: String| format!("{name}: {e}");
    // vtt 파일은 이미지를 글자로 담아 원본보다 크다.
    let cap = if purpose == Purpose::Vtt { MAX_ASSET * 3 } else { MAX_ASSET };
    let len = std::fs::metadata(&path).map_err(|_| fail("파일을 열 수 없습니다".into()))?.len();
    if len > cap as u64 { return Err(fail(format!("파일이 너무 큽니다 ({}MB까지)", cap >> 20))); }
    let bytes = std::fs::read(&path).map_err(|_| fail("파일을 열 수 없습니다".into()))?;
    let text = |b: Vec<u8>| String::from_utf8(b).map_err(|_| fail("UTF-8 글자 파일이 아닙니다".into()));
    let mut shown = None;
    let mut image = |bytes: Vec<u8>, token: bool| -> Result<(Arc<Vec<u8>>, [u32; 2]), String> {
        let mut img = decode(&bytes).map_err(fail)?;
        let size = [img.width(), img.height()];
        let mut bytes = bytes;
        // 토큰은 작게 보이므로 줄여서 보낸다.
        if token && size.iter().any(|s| *s > TOKEN_SIDE) {
            img = img.resize(TOKEN_SIDE, TOKEN_SIDE, FilterType::Lanczos3);
            let mut out = Cursor::new(vec![]);
            img.write_to(&mut out, image::ImageFormat::Png).map_err(|e| fail(e.to_string()))?;
            bytes = out.into_inner();
        }
        let bytes = compress(bytes, &img);
        if bytes.len() > MAX_ASSET { return Err(fail("압축해도 이미지가 너무 큽니다".into())); }
        shown = Some((rt_net::hash_asset(&bytes), if matches!(purpose, Purpose::Library(_)) { small(img) } else { to_color(img, side) }));
        Ok((Arc::new(bytes), size))
    };
    let data = match purpose {
        Purpose::Library(s) if s.audio() => { let bytes = Arc::new(bytes); let secs = crate::sound::duration(bytes.clone()).map_err(fail)?; Data::Audio { bytes, secs } }
        Purpose::Repair(_) if kind(&path) == Kind::Audio => { let bytes = Arc::new(bytes); let secs = crate::sound::duration(bytes.clone()).map_err(fail)?; Data::Audio { bytes, secs } }
        Purpose::Repair(_) => { let (bytes, size) = image(bytes, false)?; Data::Image { bytes, size } }
        // 캐릭터는 토큰으로 쓰므로 줄여서 올린다.
        Purpose::Library(s) => { let (bytes, size) = image(bytes, s == Shelf::Character)?; Data::Image { bytes, size } }
        Purpose::Map | Purpose::Handout => { let (bytes, size) = image(bytes, false)?; Data::Image { bytes, size } }
        Purpose::NewToken(_) | Purpose::TokenImage(_) => { let (bytes, size) = image(bytes, true)?; Data::Image { bytes, size } }
        Purpose::Vtt => {
            let (img, scene) = vtt::parse(&text(bytes)?).map_err(fail)?;
            let (bytes, size) = image(img, false)?;
            Data::Vtt { bytes, size, scene: Box::new(scene) }
        }
        Purpose::Audio { .. } => { let bytes = Arc::new(bytes); let secs = crate::sound::duration(bytes.clone()).map_err(fail)?; Data::Audio { bytes, secs } }
        Purpose::Sheet | Purpose::Script => Data::Text(text(bytes)?),
    };
    Ok((Picked { purpose, name, data }, shown))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn images_shrink_compress_and_report_errors() {
        let dir = std::env::temp_dir().join(format!("rusttable-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("큰 그림.png");
        // 잡음이 있는 그림은 PNG가 커서 WebP로 바뀐다.
        image::RgbImage::from_fn(1500, 750, |x, y| { let n = (x.wrapping_mul(7919) ^ y.wrapping_mul(104729)) % 23; image::Rgb([100 + n as u8, (x / 8) as u8, (y / 4) as u8]) }).save(&p).unwrap();
        let png = std::fs::metadata(&p).unwrap().len() as usize;
        let img = |p: &Path, purpose, side| { let (d, s) = read(p.into(), purpose, side).unwrap(); let Data::Image { bytes, size } = d.data else { panic!() }; (d.name, bytes, size, s.unwrap()) };
        let (name, bytes, _, (h, c)) = img(&p, Purpose::NewToken([0.0; 2]), 8192);
        assert_eq!((name.as_str(), c.size, h), ("큰 그림", [512, 256], rt_net::hash_asset(&bytes)));
        let (_, bytes, size, (_, c)) = img(&p, Purpose::Map, 1000);
        // 화면용은 GPU 한계에 맞춰 줄여도 맵 좌표는 원본 그대로다.
        assert_eq!((size, c.size), ([1500, 750], [1000, 500]));
        assert!(bytes.len() < png / 2 && &bytes[8..12] == b"WEBP");
        assert_eq!(decode(&bytes).unwrap().width(), 1500);
        std::fs::write(&p, b"not an image").unwrap();
        assert!(read(p, Purpose::Map, 1000).err().unwrap().contains("읽을 수 없는"));
        std::fs::remove_dir_all(dir).unwrap();
        assert_eq!(file_name(" a/b:c. "), "a_b_c");
    }
}
