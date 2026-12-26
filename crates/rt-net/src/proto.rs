//! 호스트와 클라이언트가 주고받는 메시지.
use rt_core::{campaign::*, dice::Roll, draw::Drawing, prop::*, room::*, sheet::{Sheet, Value}, table::*, tracker::Tracker};
use crate::wire::Outdated;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// 메시지 모양이 바뀌면 올린다. 다른 버전끼리는 접속을 거절한다.
pub const VERSION: u32 = 5;
/// 들어올 때 받는 표. 연결이 끊긴 뒤 같은 사람임을 보인다.
pub type Ticket = [u8; 32];
pub const DEFAULT_PORT: u16 = 7777;
pub const MAX_ASSET: usize = 64 * 1024 * 1024;
/// 플레이어가 올릴 수 있는 파일 크기.
pub const MAX_PLAYER_ASSET: usize = 20 * 1024 * 1024;
/// 맵 이미지 한 변의 최대 픽셀.
pub const MAX_IMAGE_SIDE: u32 = 20_000;
pub const MAX_CHAT: usize = 2000;
pub const MAX_NAME: usize = 24;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum ClientMsg {
    Hello { version: u32, name: String, password: [u8; 32], gm: Option<[u8; 32]>, /** 끊겼다가 돌아온 사람이면 앞서 받은 표 */ ticket: Option<Ticket> },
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
    /// 상태 바의 값만 바꾼다. 시트에 연결된 바는 시트를 바꾼다.
    SetBar { token: TokenId, bar: u8, now: i64, max: Option<i64> },
    /// 이 토큰을 연결된 시트의 기본 토큰으로 삼는다.
    KeepToken(TokenId),
    /// 파티를 통째로 정한다.
    Party(Vec<TokenId>),
    /// 파티의 토큰들을 이 자리 둘레에 모은다.
    PlaceParty(Pt),
    RemoveToken(TokenId),
    /// 맵 설정과 분위기를 통째로 바꾼다.
    Setup(Box<Setup>),
    PutWall(ItemId, Wall),
    RemoveWall(ItemId),
    PutLight(ItemId, Light),
    RemoveLight(ItemId),
    /// `id`가 0이면 새 그림. 플레이어의 그림은 늘 토큰 레이어에 놓인다.
    Draw(ItemId, Drawing),
    /// 지우개로 문지른 자리. 고른 레이어의 그림만 지운다.
    Rub { layer: Layer, path: Vec<Pt>, radius: f32, strength: f32 },
    Erase(ItemId),
    /// 레이어의 그림을 모두 지운다 (GM만).
    EraseAll(Layer),
    /// `focus`이면 모두의 화면이 이 자리로 옮겨 간다 (GM만).
    MapPing { pos: Pt, focus: bool },
    // 물건
    /// 덱의 카드와 이미 있는 물건의 자리는 바꾸지 않는다.
    PutProp(Prop),
    MoveProp { id: ItemId, pos: Pt, done: bool },
    ActProp(ItemId, PropAct),
    RemoveProp(ItemId),
    /// 모두의 화면에 잠깐 크게 띄운다.
    CutIn(AssetHash),
    // 페이지
    /// 만든 GM만 새 페이지로 옮겨 간다.
    AddPage(Box<Scene>),
    CopyPage(ItemId),
    RenamePage(ItemId, String),
    RemovePage(ItemId),
    /// 나만 이 페이지를 본다.
    LookPage(ItemId),
    /// 모두 이 페이지로 모은다.
    AllPage(ItemId),
    /// 한 사람만 보낸다. `None`이면 다시 모두와 같은 페이지를 본다.
    SendPage(String, Option<ItemId>),
    // 라이브러리
    /// `id`가 0이면 새로 등록한다. 올린 사람과 GM만 고치고 지운다.
    PutPicture(Picture),
    RemovePicture(ItemId),
    // 룸
    SetRoom(Box<RoomSettings>),
    Kick(String),
    PutVar(RoomVar),
    SetVar(ItemId, VarValue),
    RemoveVar(ItemId),
    SetExt(String, ExtState),
    /// 잃어버린 에셋을 다른 파일로 바꾼다.
    ReplaceAsset { old: AssetHash, new: AssetHash },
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
    /// 이름, 음량, 반복을 바꾼다.
    SetTrack(Track),
    Sound(AssetHash, SoundCmd),
    // 스크립트와 저장
    PutScript(Script),
    RemoveScript(String),
    Snapshot(String),
    Restore(i64),
    Undo,
    Redo,
}

/// 세션 메뉴의 룸 설정. 비밀번호와 인원은 이 방을 여는 동안만 쓰인다.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RoomSettings { pub name: String, pub max_players: usize, /** `None`이면 그대로 둔다 */ pub password: Option<String>, pub rules: Rules }

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum SoundCmd { Play, Stop, Pause, Resume, /** 이 자리(초)로 옮긴다 */ Seek(f32) }

/// 지금 나는 소리. 음악은 하나, 효과음은 여럿일 수 있다. `at`은 이 메시지를 보낸 순간의 재생 위치(초).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Playing { pub asset: AssetHash, pub name: String, pub effect: bool, pub secs: f32, pub at: f32, pub paused: bool, pub repeat: bool, pub volume: f32 }

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SnapshotInfo { pub id: i64, /** 유닉스 시각(초) */ pub time: i64, pub label: String }

/// 접속할 때와 롤백할 때 받는 전체 상태. 받는 사람이 볼 수 있는 것만 들어 있다.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct View {
    pub page: ItemId,
    pub scene: Scene,
    pub props: Vec<Prop>,
    pub sheets: Vec<Sheet>,
    pub tracker: Tracker,
    pub handouts: Vec<Handout>,
    pub playing: Vec<Playing>,
    pub log: Vec<ChatEntry>,
    pub vars: Vec<RoomVar>,
    pub gm: Option<GmView>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Page { pub id: ItemId, pub name: String, pub image: Option<AssetHash> }

/// 빛과 날씨.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Env { pub fog: bool, pub daylight: bool, pub weather: Weather }

impl Env {
    pub fn of(s: &Scene) -> Env { Env { fog: s.fog, daylight: s.daylight, weather: s.weather } }
    pub fn apply(self, s: &mut Scene) { (s.fog, s.daylight, s.weather) = (self.fog, self.daylight, self.weather) }
}

/// GM에게만 보내는 부분.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct GmView {
    pub pages: Vec<Page>,
    pub active: ItemId,
    /// 사람마다 보고 있는 페이지. 지금 없는 플레이어도 들어 있다.
    pub places: BTreeMap<String, ItemId>,
    pub tracks: Vec<Track>,
    pub scripts: Vec<Script>,
    /// 지금 없는 사람까지 포함한 플레이어 이름.
    pub roster: Vec<String>,
    pub snapshots: Vec<SnapshotInfo>,
    pub party: Vec<TokenId>,
    pub exts: BTreeMap<String, ExtState>,
    /// 시트마다 저장해 둔 기본 토큰.
    pub defaults: BTreeMap<ItemId, Token>,
    pub max_players: usize,
    pub locked: bool,
    /// 원본을 찾을 수 없는 에셋과 쓰이는 곳.
    pub missing: Vec<(AssetHash, String)>,
    /// 자동 저장이 실패했으면 그 까닭.
    pub unsaved: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum ServerMsg {
    Challenge { version: u32, nonce: [u8; 32] },
    Reject(String),
    Welcome { you: PlayerId, room: String, players: Vec<Player>, view: Box<View>, ticket: Ticket },
    Players(Vec<Player>),
    Chat(ChatEntry),
    /// 요청한 사람에게만 보이는 안내.
    Notice(String),
    TokenMoved { id: TokenId, pos: Pt },
    TokenSet(Token),
    TokenRemoved(TokenId),
    Setup(Box<Setup>),
    Wall(ItemId, Option<Wall>),
    Light(ItemId, Option<Light>),
    Drawing(ItemId, Option<Drawing>),
    Prop(ItemId, Option<Prop>),
    CutIn(AssetHash),
    MapPing { by: String, pos: Pt, focus: bool },
    Room { name: String, rules: Rules },
    Vars(Vec<RoomVar>),
    /// 이 사람이 볼 수 있는 공용 에셋 전부.
    Library(Vec<Picture>),
    Picture(ItemId, Option<Picture>),
    /// 다른 페이지로 옮겨 갔다.
    Page { id: ItemId, scene: Box<Scene>, props: Vec<Prop> },
    View(Box<View>),
    Gm(GmView),
    Sheet(Sheet),
    SheetRemoved(ItemId),
    Tracker(Tracker),
    /// `popup`이면 화면에 바로 띄운다.
    Handout { handout: Handout, popup: bool },
    HandoutRemoved(ItemId),
    Sound(Vec<Playing>),
    /// 되돌리고 다시 할 수 있는 일들. 마지막이 바로 다음 차례다.
    History { undo: Vec<String>, redo: Vec<String> },
    /// 곧 쓸 소리를 미리 받아 두게 한다.
    Preload(Vec<AssetHash>),
}

impl Outdated for ClientMsg {}
impl Outdated for ServerMsg {
    /// 밀린 이동은 마지막 자리만 보내면 된다.
    fn replaces(&self) -> Option<u32> { if let ServerMsg::TokenMoved { id, .. } = self { Some(*id) } else { None } }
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
