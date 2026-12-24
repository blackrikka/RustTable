//! 새 버전이 나왔는지 확인만 한다. 파일을 내려받거나 바꾸지 않는다.
use std::time::Duration;

/// 배포 저장소(`주인/이름`). GitHub Actions에서 빌드하면 저절로 채워지고, 직접 빌드하면 비어 있어 확인하지 않는다.
pub const REPO: Option<&str> = option_env!("GITHUB_REPOSITORY");

/// `v1.2.3` 꼴만 읽는다. 시험판 같은 다른 꼴은 알리지 않는다.
fn parse(v: &str) -> Option<[u32; 3]> {
    let mut n = v.trim().trim_start_matches('v').split('.').map(|p| p.parse().ok());
    let out = [n.next()??, n.next()??, n.next()??];
    n.next().is_none().then_some(out)
}

/// 최신 릴리스가 `current`보다 새 버전이면 그 번호를 돌려준다. 끝날 때까지 기다리므로 별도 스레드에서 부른다.
pub fn check(api: &str, repo: &str, current: &str) -> Result<Option<String>, String> {
    // 공개된 버전 번호만 읽으므로 양자 내성 알고리즘은 필요 없다.
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| e.to_string())?;
    let body = rt.block_on(async {
        let c = reqwest::Client::builder().user_agent("RustTable").timeout(Duration::from_secs(10)).build()?;
        c.get(format!("{api}/repos/{repo}/releases/latest")).header("Accept", "application/vnd.github+json").send().await?.error_for_status()?.bytes().await
    }).map_err(|e| e.to_string())?;
    let v: serde_json::Value = serde_json::from_slice(&body).map_err(|e| e.to_string())?;
    let tag = v["tag_name"].as_str().ok_or("버전 정보가 없습니다")?;
    let new = parse(tag).filter(|n| Some(*n) > parse(current));
    Ok(new.map(|[a, b, c]| format!("{a}.{b}.{c}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::{Read, Write}, net::TcpListener};

    fn serve(status: &str, body: &str) -> String {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = format!("http://{}", l.local_addr().unwrap());
        let reply = format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let mut b = [0; 2048];
            let n = s.read(&mut b).unwrap();
            assert!(b[..n].starts_with(b"GET /repos/a/b/releases/latest "));
            s.write_all(reply.as_bytes()).unwrap();
        });
        addr
    }

    #[test]
    fn reports_only_newer_versions() {
        let ask = |tag: &str| check(&serve("200 OK", &format!(r#"{{"tag_name":"{tag}"}}"#)), "a/b", "0.9.2").unwrap();
        assert_eq!(ask("v0.10.0").as_deref(), Some("0.10.0"));
        for old in ["v0.9.2", "v0.9.1", "0.8.9", "v1.0.0-beta", "이상한 태그"] { assert_eq!(ask(old), None, "{old}"); }
        assert!(check(&serve("404 Not Found", "{}"), "a/b", "0.9.2").is_err());
        assert!(check(&serve("200 OK", "not json"), "a/b", "0.9.2").is_err());
    }

    /// 실제 GitHub의 응답과 TLS를 확인한다. 인터넷이 필요해 평소에는 돌리지 않는다.
    #[test]
    #[ignore]
    fn reads_a_real_github_release() {
        assert!(check("https://api.github.com", "BurntSushi/ripgrep", "0.0.1").unwrap().is_some());
    }
}
