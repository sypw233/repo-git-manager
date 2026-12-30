use super::{fetch, parse_release};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};

const LIMIT: usize = 10 * 1024 * 1024;
const NAME: &str = if cfg!(windows) {
    "repo-git-manager.exe"
} else {
    "repo-git-manager"
};

struct Asset {
    id: u64,
    size: usize,
    hash: String,
}

fn asset(data: &[u8], expected: &str) -> Result<Asset, &'static str> {
    let release = parse_release(data)?;
    if !release.newer || release.tag != expected {
        return Err("发布版本已变化，请重新检查");
    }
    let json: Value = serde_json::from_slice(data).map_err(|_| "发布信息无效")?;
    let entry = json["assets"]
        .as_array()
        .and_then(|items| {
            items
                .iter()
                .find(|a| a["name"] == NAME && a["state"] == "uploaded")
        })
        .ok_or("未找到当前平台的发布文件")?;
    let id = entry["id"]
        .as_u64()
        .filter(|id| *id > 0)
        .ok_or("附件编号无效")?;
    let size = entry["size"]
        .as_u64()
        .filter(|s| (1..=LIMIT as u64).contains(s))
        .ok_or("附件大小无效")? as usize;
    let hash = entry["digest"]
        .as_str()
        .and_then(|s| s.strip_prefix("sha256:"))
        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or("缺少有效的 SHA-256 校验值")?
        .to_ascii_lowercase();
    Ok(Asset { id, size, hash })
}

fn download(asset: &Asset, mut progress: impl FnMut(u8)) -> Result<Vec<u8>, &'static str> {
    let mut child = Command::new("curl")
        .args([
            "-q",
            "--fail",
            "--silent",
            "--location",
            "--proto",
            "=https",
            "--max-redirs",
            "5",
            "--max-time",
            "180",
            "--connect-timeout",
            "12",
            "--header",
            "Accept: application/octet-stream",
            "--user-agent",
            concat!("repo-git-manager/", env!("CARGO_PKG_VERSION")),
        ])
        .arg(format!(
            "https://api.github.com/repos/sypw233/repo-git-manager/releases/assets/{}",
            asset.id
        ))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|_| "无法启动 curl")?;
    let mut pipe = child.stdout.take().unwrap();
    let mut bytes = Vec::with_capacity(asset.size);
    let mut buf = [0; 32768];
    let mut last = 0;
    loop {
        match pipe.read(&mut buf) {
            Ok(0) => break,
            Ok(n) if bytes.len() + n <= asset.size => {
                bytes.extend_from_slice(&buf[..n]);
                let pct = (bytes.len() * 100 / asset.size) as u8;
                if pct > last {
                    progress(pct);
                    last = pct;
                }
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("发布文件读取异常");
            }
        }
    }
    if !child.wait().is_ok_and(|s| s.success()) {
        return Err("下载失败，请检查网络");
    }
    verify(asset, &bytes)?;
    Ok(bytes)
}

fn verify(asset: &Asset, data: &[u8]) -> Result<(), &'static str> {
    if data.len() != asset.size {
        return Err("下载文件不完整");
    }
    if format!("{:x}", Sha256::digest(data)) != asset.hash {
        return Err("SHA-256 校验失败");
    }
    Ok(())
}

#[derive(Debug)]
pub struct Prepared {
    tag: String,
    target: PathBuf,
    stage: tempfile::TempDir,
}

pub fn prepare(tag: String, progress: impl FnMut(u8)) -> Result<Prepared, &'static str> {
    if !cfg!(all(
        target_arch = "x86_64",
        any(target_os = "linux", target_os = "windows")
    )) {
        return Err("当前平台暂无发布文件");
    }
    let target = executable()?;
    let asset = asset(&fetch()?, &tag)?;
    let bytes = download(&asset, progress)?;
    let stage = tempfile::Builder::new()
        .prefix(".rgm-update-")
        .tempdir_in(target.parent().ok_or("找不到安装目录")?)
        .map_err(|_| "安装目录不可写")?;
    let file = stage.path().join(NAME);
    {
        let mut out = fs::File::create_new(&file).map_err(|_| "无法创建临时文件")?;
        out.write_all(&bytes)
            .and_then(|_| out.sync_all())
            .map_err(|_| "写入发布文件失败")?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&target)
            .map_err(|_| "无法读取原程序权限")?
            .permissions()
            .mode();
        fs::set_permissions(&file, fs::Permissions::from_mode(mode & 0o777))
            .map_err(|_| "无法设置可执行权限")?;
    }
    let mut cmd = Command::new(&file);
    cmd.arg("--version")
        .current_dir(stage.path())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let (ok, version, _) = crate::git::run_piped(&mut cmd, std::time::Duration::from_secs(10), 128)
        .map_err(|_| "新程序启动失败")?;
    if !ok || String::from_utf8_lossy(&version).trim() != tag.trim_start_matches('v') {
        return Err("新程序版本验证失败");
    }
    Ok(Prepared { tag, target, stage })
}

fn executable() -> Result<PathBuf, &'static str> {
    std::env::current_exe()
        .and_then(fs::canonicalize)
        .map_err(|_| "程序文件已变化，请重启")
}

impl Prepared {
    pub fn install(self) -> Result<String, &'static str> {
        if executable()? != self.target {
            return Err("程序路径已变化，请重启");
        }
        let new = self.stage.path().join(NAME);
        #[cfg(windows)]
        {
            // Windows 不能直接覆盖运行中的 exe，保留旧文件供回退。
            let backup = self.stage.path().join("previous.exe");
            fs::rename(&self.target, &backup).map_err(|_| "无法移动旧程序，请检查权限")?;
            if fs::rename(&new, &self.target).is_err() {
                if fs::rename(&backup, &self.target).is_err() {
                    let _ = self.stage.keep();
                    return Err("请从 .rgm-update-* 目录恢复 previous.exe");
                }
                return Err("替换失败，已恢复旧程序");
            }
            let _ = self.stage.keep();
        }
        #[cfg(not(windows))]
        fs::rename(new, &self.target).map_err(|_| "替换失败，请检查安装目录权限")?;
        Ok(self.tag)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn require_confirmed_newer_release_and_platform_asset() {
        let tag = "v99.0.0";
        let mut release = serde_json::json!({"tag_name":tag,"draft":false,"prerelease":false,
            "assets":[{"name": NAME,"id":7,"state":"uploaded","size":3,"digest":format!("sha256:{:x}",Sha256::digest(b"abc"))}]});
        let parse = |v: &Value, version: &str| asset(v.to_string().as_bytes(), version);
        let info = parse(&release, tag).unwrap();
        assert_eq!(info.id, 7);
        assert!(verify(&info, b"abc").is_ok());
        assert!(verify(&info, b"ab").is_err());
        assert!(verify(&info, b"abd").is_err());
        assert!(parse(&release, "v98.0.0").is_err());
        for (field, bad) in [
            ("digest", Value::Null),
            ("name", "wrong".into()),
            ("size", (LIMIT + 1).into()),
            ("state", "draft".into()),
        ] {
            let mut invalid = release.clone();
            invalid["assets"][0][field] = bad;
            assert!(parse(&invalid, tag).is_err());
        }
        release["tag_name"] = "v0.0.0".into();
        assert!(parse(&release, "v0.0.0").is_err());
    }
}
