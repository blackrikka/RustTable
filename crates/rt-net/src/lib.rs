//! 호스트 서버와 클라이언트. 화면 코드는 [`client::Client`]와 [`server::Host`]만 쓴다.
pub mod client;
mod disk;
pub mod ext;
pub mod library;
mod pacer;
pub mod proto;
pub mod server;
mod script;
pub mod store;
pub mod update;
mod wire;

/// 비밀번호 원문을 보내지 않기 위한 응답값. 접속마다 다른 `nonce`를 섞어 재사용을 막는다.
fn proof(secret: &str, nonce: &[u8; 32]) -> [u8; 32] {
    let key = blake3::derive_key("RustTable 2026 session secret v1", secret.as_bytes());
    *blake3::keyed_hash(&key, nonce).as_bytes()
}

pub fn hash_asset(bytes: &[u8]) -> rt_core::table::AssetHash {
    *blake3::hash(bytes).as_bytes()
}
