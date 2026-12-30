use std::process::Command;
use std::time::Duration;
use std::{fs, io};

use serde_json::Value;

mod install;
pub use install::{prepare, Prepared};

const API: &str = "https://api.github.com/repos/sypw233/repo-git-manager/releases/latest";
pub const RELEASES: &str = "https://github.com/sypw233/repo-git-manager/releases/latest";
const INTERVAL: Duration = Duration::from_secs(24 * 3600);

#[derive(Default)]
pub struct State {
    pub install: Install,
    pub checking: bool,
    pub manual: bool,
    pub next_check: Option<std::time::Instant>,
    pub latest: Option<Release>,
    pub error: Option<&'static str>,
}

#[derive(Default)]
pub enum Install {
    #[default]
    Idle,
    Confirm(String),
    Downloading(u8),
    Failed(&'static str),
    Installed(String),
}

impl State {
    pub fn can_check(&self) -> bool {
        !self.checking && matches!(self.install, Install::Idle | Install::Failed(_))
    }

    pub fn available(&self) -> Option<&str> {
        self.latest
            .as_ref()
            .filter(|r| r.newer)
            .map(|r| r.tag.as_str())
    }

    pub fn install_status(&self) -> String {
        match &self.install {
            Install::Downloading(0) => "正在获取发布文件…".into(),
            Install::Downloading(n) => format!("下载中 {n}%"),
            Install::Failed(reason) => format!("{reason} · 重试"),
            Install::Installed(tag) => format!("已安装 {tag} · 请重启"),
            _ if self.checking => "检查中…".into(),
            _ => self
                .available()
                .map_or_else(|| "检查最新版本".into(), |tag| format!("升级到 {tag}")),
        }
    }

    pub fn status(&self) -> String {
        if matches!(self.install, Install::Installed(_)) {
            return self.install_status();
        }
        if self.checking {
            return "检查中…".into();
        }
        if let Some(error) = self.error {
            return error.into();
        }
        match &self.latest {
            Some(release) if release.newer => format!("发现新版 {}", release.tag),
            Some(release) => format!("无需更新 · 远端 {}", release.tag),
            None => "尚未检查".into(),
        }
    }
}

#[derive(Debug, PartialEq)]
pub struct Release {
    pub tag: String,
    pub newer: bool,
}

fn version(s: &str) -> Option<[u64; 3]> {
    let mut parts = s.strip_prefix('v').unwrap_or(s).split('.');
    let mut numbers = [0; 3];
    for n in &mut numbers {
        let part = parts.next()?;
        if !part.bytes().all(|b| b.is_ascii_digit()) || (part.len() > 1 && part.starts_with('0')) {
            return None;
        }
        *n = part.parse().ok()?;
    }
    parts.next().is_none().then_some(numbers)
}

fn parse_release(data: &[u8]) -> Result<Release, &'static str> {
    let json: Value = serde_json::from_slice(data).map_err(|_| "GitHub 响应无效")?;
    if json["draft"] != false || json["prerelease"] != false {
        return Err("未找到正式版本");
    }
    from_tag(json["tag_name"].as_str().unwrap_or_default())
}

fn from_tag(tag: &str) -> Result<Release, &'static str> {
    let remote = version(tag).ok_or("无法识别发布标签")?;
    let local = version(crate::VERSION).ok_or("无法识别本地版本")?;
    Ok(Release {
        tag: tag.into(),
        newer: remote > local,
    })
}

fn fetch() -> Result<Vec<u8>, &'static str> {
    let output = Command::new("curl")
        .args([
            "-q",
            "--silent",
            "--max-time",
            "10",
            "--connect-timeout",
            "5",
            "--max-filesize",
            "1048576",
            "--user-agent",
            concat!("repo-git-manager/", env!("CARGO_PKG_VERSION")),
            "--write-out",
            "\n%{http_code}",
            API,
        ])
        .output()
        .map_err(|err| match err.kind() {
            io::ErrorKind::NotFound => "未找到 curl",
            _ => "无法运行 curl",
        })?;
    match output.status.code() {
        Some(0) => (),
        Some(28) => return Err("连接 GitHub 超时"),
        Some(60) => return Err("证书验证失败"),
        _ => return Err("无法连接 GitHub"),
    }
    let mut body = output.stdout;
    let split = body
        .iter()
        .rposition(|&b| b == b'\n')
        .ok_or("GitHub 响应无效")?;
    match &body[split + 1..] {
        b"200" => body.truncate(split),
        b"403" | b"429" => return Err("GitHub 访问受限，请稍后重试"),
        b"404" => return Err("未找到正式版本"),
        _ => return Err("GitHub 请求失败"),
    }
    Ok(body)
}

pub fn check(manual: bool) -> Result<(Release, Duration), &'static str> {
    let mut path = crate::config::config_path().into_os_string();
    path.push(".release-cache");
    let cache = std::path::PathBuf::from(path);
    let use_cache =
        cache.is_absolute() || std::env::var("RGM_CONFIG").is_ok_and(|p| !p.trim().is_empty());
    if !manual && use_cache {
        if let Some(hit) = cached(&cache) {
            return Ok(hit);
        }
    }
    let data = fetch()?;
    let release = parse_release(&data)?;
    if let Some(dir) = cache.parent().filter(|_| use_cache) {
        let _ = fs::create_dir_all(dir).and_then(|_| fs::write(&cache, &release.tag));
    }
    Ok((release, INTERVAL))
}

fn cached(path: &std::path::Path) -> Option<(Release, Duration)> {
    let meta = fs::metadata(path).ok()?;
    let age = meta.modified().ok()?.elapsed().ok()?;
    if age >= INTERVAL || !meta.is_file() || meta.len() > 64 {
        return None;
    }
    let release = from_tag(&fs::read_to_string(path).ok()?).ok()?;
    Some((release, INTERVAL - age))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_stable_numeric_versions_are_compared() {
        assert!(version("v0.10.0") > version("0.9.99"));
        assert_eq!(version("0.12.0"), version("v0.12.0"));
        for invalid in [
            "1.2",
            "v1.2.3-rc.1",
            "v2.0.3.4",
            "v01.2.3",
            "+1.2.3",
            "v0.0.x",
        ] {
            assert!(version(invalid).is_none());
        }
    }

    #[test]
    fn github_errors_drafts_and_prereleases_are_not_updates() {
        for body in [
            "not json",
            r#"{"message":"rate limit"}"#,
            r#"{"tag_name":"v99.0.0","draft":true,"prerelease":false}"#,
            r#"{"tag_name":"v99.0.0","draft":false,"prerelease":true}"#,
        ] {
            assert!(parse_release(body.as_bytes()).is_err());
        }
        for (tag, newer) in [
            (crate::VERSION, false),
            ("v0.0.0", false),
            ("v99.0.0", true),
        ] {
            let body = serde_json::json!({"tag_name": tag, "draft": false, "prerelease": false});
            assert_eq!(
                parse_release(body.to_string().as_bytes()).unwrap().newer,
                newer
            );
        }
    }
}
