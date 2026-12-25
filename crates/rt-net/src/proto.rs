//! 호스트와 클라이언트가 주고받는 메시지.
use rt_core::{campaign::*, dice::Roll, sheet::{Sheet, Value}, table::*, tracker::Tracker};
use serde::{Deserialize, Serialize};

/// 메시지 모양이 바뀌면 올린다. 다른 버전끼리는 접속을 거절한다.
pub const VERSION: u32 = 3;
pub const DEFAULT_PORT: u16 = 7777;
pub const MAX_ASSET: usize = 64 * 1024 * 1024;
/// 플레이어가 올릴 수 있는 이미지 크기. 토큰 그림에만 쓴다.
pub const MAX_PLAYER_ASSET: usize = 4 * 1024 * 1024;
/// 맵 이미지 한 변의 최대 픽셀.
pub const MAX_IMAGE_SIDE: u32 = 20_000;
pub const MAX_CHAT: usize = 2000;
pub const MAX_NAME: usize = 24;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum ClientMsg {
    Hello { version: u32, name: String, password: [u8; 32], gm: Option<[u8; 32]> },
    Heartbeat(u64),
    WantAsset(AssetHash),
    // 채팅
    Say(String),
    /// 이 시트의 캐릭터로 말하고 굴린다.
    SayAs(ItemId, String),
    RollAs { sheet: ItemId, label: String, expr: String, secret: bool },
    Roll { label: String, expr: String, secret: bool },
    Whisper { to: String, text: String },
    /// Lua 스크립트가 등록한 명령.
    Command { name: String, args: String },
    // 판
    MoveToken { id: TokenId, pos: Pt, done: bool },
    /// `id`가 0이면 새로 만든다. 새 항목의 번호는 호스트가 정한다.
    PutToken(Token),
    RemoveToken(TokenId),
    SetMap(Option<MapImage>),
    SetGrid(Grid),
    SetEnv(Env),
    PutWall(ItemId, Wall),
    RemoveWall(ItemId),
    PutLight(ItemId, Light),
    RemoveLight(ItemId),
    Draw { color: [u8; 3], shape: Shape },
    /// `None`이면 전부 지운다 (GM만).
    Erase(Option<ItemId>),
    MapPing(Pt),
    // 장면
    AddScene(Box<Scene>),
    ShowScene(ItemId),
    RenameScene(ItemId, String),
    RemoveScene(ItemId),
    // 시트와 전투
    PutSheet(Sheet),
    EditField { sheet: ItemId, section: u32, field: u32, value: Value },
    RemoveSheet(ItemId),
    /// CoC 이성 판정. 성공과 실패에 따라 잃는 양을 굴려 시트에 반영한다.
    Sanity { sheet: ItemId, bonus: i32, pass: String, fail: String, secret: bool },
    /// 표시해 둔 기능을 모두 성장 판정하고 표시를 지운다.
    Grow(ItemId),
    SetTracker(Tracker),
    // 핸드아웃과 소리
    PutHandout(Handout),
    RemoveHandout(ItemId),
    Note { handout: ItemId, text: String },
    AddTrack(Track),
    RemoveTrack(AssetHash),
    Music(MusicCmd),
    PlayEffect(AssetHash),
    // 스크립트와 저장
    PutScript(Script),
    RemoveScript(String),
    Snapshot(String),
    Restore(i64),
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum MusicCmd { Play(AssetHash), Pause, Resume, Stop, Next, RepeatOne(bool) }

/// 지금 흐르는 음악. `at`은 이 메시지를 보낸 순간의 재생 위치(초).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Playing { pub asset: AssetHash, pub at: f32, pub paused: bool, pub repeat_one: bool }

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Env { pub fog: bool, pub daylight: bool, pub weather: Weather }

impl Env {
    pub fn of(s: &Scene) -> Env { Env { fog: s.fog, daylight: s.daylight, weather: s.weather } }
    pub fn apply(self, s: &mut Scene) { (s.fog, s.daylight, s.weather) = (self.fog, self.daylight, self.weather) }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SnapshotInfo { pub id: i64, /** 유닉스 시각(초) */ pub time: i64, pub label: String }

/// 접속할 때와 롤백할 때 받는 전체 상태. 받는 사람이 볼 수 있는 것만 들어 있다.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct View {
    pub scene: Scene,
    pub sheets: Vec<Sheet>,
    pub tracker: Tracker,
    pub handouts: Vec<Handout>,
    pub playing: Option<Playing>,
    pub log: Vec<ChatEntry>,
    pub gm: Option<GmView>,
}

/// GM에게만 보내는 부분.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct GmView {
    pub scenes: Vec<(ItemId, String)>,
    pub active: ItemId,
    pub tracks: Vec<Track>,
    pub scripts: Vec<Script>,
    /// 지금 없는 사람까지 포함한 플레이어 이름.
    pub roster: Vec<String>,
    pub snapshots: Vec<SnapshotInfo>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum ServerMsg {
    Challenge { version: u32, nonce: [u8; 32] },
    Reject(String),
    Welcome { you: PlayerId, room: String, players: Vec<Player>, view: Box<View> },
    Heartbeat(u64),
    Players(Vec<Player>),
    Chat(ChatEntry),
    /// 요청한 사람에게만 보이는 안내.
    Notice(String),
    TokenMoved { id: TokenId, pos: Pt },
    TokenSet(Token),
    TokenRemoved(TokenId),
    Map(Option<MapImage>),
    Grid(Grid),
    Env(Env),
    Wall(ItemId, Option<Wall>),
    Light(ItemId, Option<Light>),
    Drawing(ItemId, Option<Drawing>),
    DrawingsCleared,
    MapPing { by: String, pos: Pt },
    Scene(Box<Scene>),
    View(Box<View>),
    Gm(GmView),
    Sheet(Sheet),
    SheetRemoved(ItemId),
    Tracker(Tracker),
    /// `popup`이면 화면에 바로 띄운다.
    Handout { handout: Handout, popup: bool },
    HandoutRemoved(ItemId),
    Music(Option<Playing>),
    Effect(AssetHash),
    /// 곧 쓸 소리를 미리 받아 두게 한다.
    Preload(Vec<AssetHash>),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ChatEntry {
    /// 보낸 참가자.
    pub from: String,
    /// 캐릭터로 말했으면 그 이름.
    #[serde(default)]
    pub speaker: String,
    pub gm: bool,
    pub body: ChatBody,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ChatBody {
    Say(String),
    Whisper { to: String, text: String },
    /// `seed`가 같으면 모든 화면에서 3D 주사위가 똑같이 구른다.
    Roll { label: String, roll: Roll, secret: bool, seed: u64 },
    /// 입장·퇴장 같은 알림.
    System(String),
}

/// 이름의 앞뒤 공백을 지우고 쓸 수 있는 이름인지 확인한다.
pub fn clean_name(s: &str) -> Result<String, String> {
    let s = s.trim();
    if s.is_empty() {
        Err("이름을 입력하세요".into())
    } else if s.chars().count() > MAX_NAME {
        Err(format!("이름은 {MAX_NAME}자까지 쓸 수 있습니다"))
    } else if s.chars().any(|c| c.is_control()) {
        Err("이름에 쓸 수 없는 문자가 있습니다".into())
    } else {
        Ok(s.to_string())
    }
}
