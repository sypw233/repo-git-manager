use super::*;
use std::time::SystemTime;

#[derive(PartialEq, Eq)]
struct Stamp {
    modified: SystemTime,
    size: u64,
    kind: fs::FileType,
    #[cfg(unix)]
    identity: (u64, i64, i64, u32),
}

fn stamp(path: &Path) -> Option<Option<Stamp>> {
    let m = match fs::symlink_metadata(path) {
        Ok(m) if !m.is_dir() => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Some(None),
        _ => return None,
    };
    Some(Some(Stamp {
        modified: m.modified().ok()?,
        size: m.len(),
        kind: m.file_type(),
        #[cfg(unix)]
        identity: {
            use std::os::unix::fs::MetadataExt;
            (m.ino(), m.ctime(), m.ctime_nsec(), m.mode())
        },
    }))
}

fn marker(path: &Path) -> Option<String> {
    let meta = path.metadata().ok()?;
    if !meta.is_file() || meta.len() > 8192 {
        return None;
    }
    Some(fs::read_to_string(path).ok()?.trim_end().to_string())
}

#[derive(PartialEq, Eq)]
pub(super) struct DiffKey {
    pub repo: String,
    pub file: ChangedFile,
    git: PathBuf,
    head: String,
    inputs: Vec<Option<Stamp>>,
}

impl DiffKey {
    pub fn read(repo: &str, file: &ChangedFile) -> Option<Self> {
        let root = Path::new(repo);
        let mut git = root.join(".git");
        if !git.is_dir() {
            git = root.join(marker(&git)?.strip_prefix("gitdir: ")?);
        }
        let common = if git.join("commondir").try_exists().ok()? {
            git.join(marker(&git.join("commondir"))?)
        } else {
            git.clone()
        };
        // 非文件形式的引用和子模块不能通过普通文件元数据可靠判断变化。
        if common.join("reftable").try_exists().ok()? {
            return None;
        }
        let mut head = marker(&git.join("HEAD"))?;
        let mut inputs = vec![stamp(&git.join("index"))?];
        if let Some(name) = head.strip_prefix("ref: ") {
            if !name.starts_with("refs/heads/") || name.contains("..") {
                return None;
            }
            let branch = common.join(name);
            let loose = stamp(&branch)?;
            if loose.is_none() {
                inputs.push(stamp(&common.join("packed-refs"))?);
            } else {
                let oid = marker(&branch)?;
                if oid.starts_with("ref:") {
                    return None;
                }
                head.push('\n');
                head.push_str(&oid);
            }
            inputs.push(loose);
        }
        inputs.push(stamp(&common.join("config"))?);
        inputs.push(stamp(&common.join("info/attributes"))?);
        for path in std::iter::once(&file.path).chain(&file.renamed_from) {
            inputs.push(stamp(&root.join(path))?);
            for parent in Path::new(path).ancestors().skip(1) {
                inputs.push(stamp(&root.join(parent).join(".gitattributes"))?);
            }
        }
        Some(Self {
            repo: repo.into(),
            file: file.clone(),
            git,
            head,
            inputs,
        })
    }
}
