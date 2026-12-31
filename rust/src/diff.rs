use crate::git::{read_untracked, run_git, tracked_patch};
use crate::types::{ChangedFile, DiffLine, DiffLineKind, FileDiff};

const MAX_DIFF_LINES: usize = 3000;
const MAX_BYTES: usize = 1024 * 1024;
const MAX_UNTRACKED_BYTES: usize = 512 * 1024;
pub const FULL_CONTEXT: &str = "--unified=1000000";
const FULL_BYTES: usize = 8 * MAX_BYTES;
const FULL_LINES: usize = 100_000;
const TOO_LARGE: &str = "完整预览超过 8 MiB 或 10 万行，请按 f 返回差异";

fn classify(line: &str) -> DiffLineKind {
    if line.starts_with("diff --git ")
        || line.starts_with("index ")
        || line.starts_with("--- ")
        || line.starts_with("+++ ")
        || line.starts_with("new file mode")
        || line.starts_with("deleted file mode")
        || line.starts_with("old mode")
        || line.starts_with("new mode")
        || line.starts_with("similarity index")
        || line.starts_with("dissimilarity index")
        || line.starts_with("rename from")
        || line.starts_with("rename to")
        || line.starts_with("copy from")
        || line.starts_with("copy to")
        || line.starts_with("Binary files")
        || line.starts_with("GIT binary patch")
        || line.starts_with("\\ No newline")
    {
        return DiffLineKind::Meta;
    }
    if line.starts_with("@@") {
        return DiffLineKind::Hunk;
    }
    if line.starts_with('+') {
        return DiffLineKind::Add;
    }
    if line.starts_with('-') {
        return DiffLineKind::Del;
    }
    if line.starts_with(' ') {
        return DiffLineKind::Context;
    }
    DiffLineKind::Plain
}

fn parse_diff_output(output: &str, full: bool) -> (Vec<DiffLine>, usize, usize, bool) {
    let mut truncated = false;
    let mut lines = Vec::new();
    let mut added = 0;
    let mut removed = 0;
    let mut in_hunk = false;
    let limit = if full { FULL_LINES } else { MAX_DIFF_LINES };
    for text in output.split_terminator('\n') {
        if text.starts_with("diff ") {
            in_hunk = false;
        }
        let kind = match text.as_bytes().first() {
            Some(b'+') if in_hunk => DiffLineKind::Add,
            Some(b'-') if in_hunk => DiffLineKind::Del,
            _ => classify(text),
        };
        if kind == DiffLineKind::Hunk {
            in_hunk = true;
        }
        if full && (kind == DiffLineKind::Hunk || (!in_hunk && kind == DiffLineKind::Meta)) {
            continue;
        }
        match kind {
            DiffLineKind::Add => added += 1,
            DiffLineKind::Del => removed += 1,
            _ => {}
        }
        if lines.len() < limit {
            lines.push(DiffLine {
                kind,
                text: text.to_string(),
            });
        } else {
            truncated = true;
            if full {
                break;
            }
        }
    }
    (lines, added, removed, truncated)
}

fn is_binary_buffer(buffer: &[u8]) -> bool {
    let limit = buffer.len().min(8192);
    buffer[..limit].contains(&0)
}

fn load_untracked_diff(repo_abs: &str, file: ChangedFile) -> FileDiff {
    let buffer = match read_untracked(repo_abs, &file.path, MAX_UNTRACKED_BYTES) {
        Ok(bytes) if bytes.len() <= MAX_UNTRACKED_BYTES => bytes,
        Ok(_) => {
            return FileDiff {
                file,
                lines: vec![DiffLine {
                    kind: DiffLineKind::Meta,
                    text: "未跟踪文件超过 512 KiB，已省略预览".into(),
                }],
                added: 0,
                removed: 0,
                binary: false,
                truncated: true,
                error: None,
            }
        }
        Err(e) => return diff_error(file, e.to_string()),
    };
    if is_binary_buffer(&buffer) {
        return binary_file(file);
    }
    let text = String::from_utf8_lossy(&buffer).into_owned();
    let mut raw = text.split_terminator('\n');
    let mut lines = vec![
        DiffLine {
            kind: DiffLineKind::Meta,
            text: format!("diff --git a/{} b/{}", file.path, file.path),
        },
        DiffLine {
            kind: DiffLineKind::Meta,
            text: "new file mode 100644".to_string(),
        },
        DiffLine {
            kind: DiffLineKind::Meta,
            text: "--- /dev/null".to_string(),
        },
        DiffLine {
            kind: DiffLineKind::Meta,
            text: format!("+++ b/{}", file.path),
        },
    ];
    for line in raw.by_ref().take(MAX_DIFF_LINES) {
        lines.push(DiffLine {
            kind: DiffLineKind::Add,
            text: format!("+{}", line),
        });
    }
    FileDiff {
        file,
        added: lines.len() - 4,
        lines,
        removed: 0,
        binary: false,
        truncated: raw.next().is_some(),
        error: None,
    }
}

fn diff_error(file: ChangedFile, error: String) -> FileDiff {
    FileDiff {
        file,
        lines: Vec::new(),
        added: 0,
        removed: 0,
        binary: false,
        truncated: false,
        error: Some(error),
    }
}

pub fn load_file_diff(repo_abs: &str, file: ChangedFile, full: bool) -> FileDiff {
    if file.xy == "??" {
        if full {
            return whole_text(repo_abs, file, None);
        }
        return load_untracked_diff(repo_abs, file);
    }
    let patch = tracked_patch(
        repo_abs,
        &file,
        if full { FULL_BYTES } else { MAX_BYTES },
        full,
    );
    parse_patch(repo_abs, file, patch, full, None)
}

#[derive(Debug, Clone)]
pub struct Revision {
    pub hash: String,
    pub parent: Option<String>,
    pub description: String,
}

impl Revision {
    fn compare(
        &self,
        repo: &str,
        file: Option<&ChangedFile>,
        full: bool,
    ) -> Result<String, String> {
        let mut args = vec![
            "diff-tree",
            "--root",
            "-r",
            "--no-commit-id",
            "--find-renames",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "--ignore-submodules=none",
        ];
        let limit = if file.is_some() {
            args.push("-p");
            if full {
                args.push(FULL_CONTEXT);
                FULL_BYTES + 1
            } else {
                MAX_BYTES + 1
            }
        } else {
            args.extend(["--name-status", "-z"]);
            16 * MAX_BYTES + 1
        };
        if let Some(parent) = &self.parent {
            args.push(parent);
        }
        args.extend([self.hash.as_str(), "--"]);
        if let Some(file) = file {
            args.push(&file.path);
            if let Some(old) = &file.renamed_from {
                args.push(old);
            }
        }
        let result = run_git(repo, &args, 30_000, limit as u64);
        if !result.ok {
            return Err(result.stderr.trim().into());
        }
        if file.is_none() && result.stdout.len() >= limit {
            return Err("提交文件列表超过 16 MiB，请使用 git show 查看".into());
        }
        Ok(result.stdout)
    }

    pub fn load(repo: &str, hash: String) -> Result<(Self, Vec<ChangedFile>), String> {
        let info = run_git(
            repo,
            &[
                "log",
                "-1",
                "--no-show-signature",
                "--no-color",
                "--no-notes",
                "--format=%P%x00%an · %ai%n%B",
                &hash,
                "--",
            ],
            15_000,
            64 * 1024,
        );
        if !info.ok {
            return Err(info.stderr.trim().into());
        }
        let (parents, message) = info.stdout.split_once('\0').ok_or("无法读取提交详情")?;
        let parent = parents.split_whitespace().next().map(String::from);
        let base = match &parent {
            Some(id) => format!("第一父提交 {}", &id[..8]),
            None => "初始提交或浅克隆边界".into(),
        };
        let description = format!("{} · {}\n{}", &hash[..8], base, message.trim());
        Self {
            hash,
            parent,
            description,
        }
        .files(repo)
    }

    pub fn range(
        repo: &str,
        base: String,
        tip: String,
    ) -> Result<(Self, Vec<ChangedFile>), String> {
        Self {
            description: format!(
                "区间对比  {} → {}（打开历史时的 HEAD）",
                &base[..8],
                &tip[..8]
            ),
            parent: Some(base),
            hash: tip,
        }
        .files(repo)
    }

    fn files(self, repo: &str) -> Result<(Self, Vec<ChangedFile>), String> {
        let revision = self;
        let names = revision.compare(repo, None, false)?;
        let mut fields = names.split_terminator('\0');
        let mut files = Vec::new();
        while let Some(status) = fields.next() {
            let xy = status.chars().next().ok_or("缺少文件状态")?;
            let mut path = fields.next().ok_or("缺少文件路径")?;
            let mut renamed_from = None;
            if matches!(xy, 'R' | 'C') {
                renamed_from = Some(path.into());
                path = fields.next().ok_or("缺少目标路径")?;
            }
            files.push(ChangedFile {
                xy: xy.to_string(),
                renamed_from,
                path: path.into(),
            });
        }
        Ok((revision, files))
    }

    pub fn patch(&self, repo: &str, file: ChangedFile, full: bool) -> FileDiff {
        let result = self.compare(repo, Some(&file), full);
        parse_patch(repo, file, result, full, Some(&self.hash))
    }
}

// Pure renames and mode changes have no patch body. Read the matching snapshot only.
fn whole_text(repo: &str, file: ChangedFile, revision: Option<&str>) -> FileDiff {
    let text = if let Some(hash) = revision {
        let blob = run_git(
            repo,
            &["cat-file", "blob", &format!("{hash}:{}", file.path)],
            20_000,
            FULL_BYTES as u64 + 1,
        );
        if !blob.ok {
            return diff_error(file, blob.stderr.trim().into());
        }
        blob.stdout
    } else {
        match read_untracked(repo, &file.path, FULL_BYTES) {
            Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
            Err(e) => return diff_error(file, e.to_string()),
        }
    };
    if is_binary_buffer(text.as_bytes()) {
        return binary_file(file);
    }
    if text.len() > FULL_BYTES {
        return diff_error(file, TOO_LARGE.into());
    }
    let new = file.xy == "??" || file.xy.starts_with('A');
    let mut lines = Vec::new();
    for line in text.split_terminator('\n') {
        if lines.len() == FULL_LINES {
            return diff_error(file, TOO_LARGE.into());
        }
        lines.push(DiffLine {
            kind: if new {
                DiffLineKind::Add
            } else {
                DiffLineKind::Context
            },
            text: format!("{}{line}", if new { '+' } else { ' ' }),
        });
    }
    FileDiff {
        file,
        added: if new { lines.len() } else { 0 },
        lines,
        removed: 0,
        binary: false,
        truncated: false,
        error: None,
    }
}

fn binary_file(file: ChangedFile) -> FileDiff {
    FileDiff {
        file,
        lines: vec![DiffLine {
            kind: DiffLineKind::Meta,
            text: "二进制文件，无法预览".into(),
        }],
        added: 0,
        removed: 0,
        binary: true,
        truncated: false,
        error: None,
    }
}

fn parse_patch(
    repo: &str,
    file: ChangedFile,
    result: Result<String, String>,
    full: bool,
    revision: Option<&str>,
) -> FileDiff {
    let mut output = match result {
        Ok(text) => text,
        Err(reason) => return diff_error(file, reason),
    };
    if full {
        if output.len() > FULL_BYTES {
            return diff_error(file, TOO_LARGE.into());
        }
        if is_binary_buffer(output.as_bytes())
            || output
                .lines()
                .any(|s| s.starts_with("Binary files ") || s == "GIT binary patch")
        {
            return binary_file(file);
        }
        if !output.lines().any(|s| s.starts_with("@@")) {
            if output.lines().any(|s| s.starts_with("deleted file mode")) {
                return FileDiff {
                    file,
                    lines: Vec::new(),
                    added: 0,
                    removed: 0,
                    binary: false,
                    truncated: false,
                    error: None,
                };
            }
            return whole_text(repo, file, revision);
        }
    }
    let byte_limit = !full && output.len() > MAX_BYTES;
    if byte_limit {
        output.truncate(output.floor_char_boundary(MAX_BYTES));
    }
    if output.trim().is_empty() {
        return FileDiff {
            file,
            lines: vec![DiffLine {
                kind: DiffLineKind::Meta,
                text: "(没有可显示的差异文本，可能仅涉及模式/重命名等元数据变更)".to_string(),
            }],
            added: 0,
            removed: 0,
            binary: false,
            truncated: false,
            error: None,
        };
    }
    let (lines, added, removed, truncated) = parse_diff_output(&output, full);
    if full && truncated {
        return diff_error(file, TOO_LARGE.into());
    }
    let binary = lines
        .iter()
        .any(|l| l.text.starts_with("Binary files") || l.text.starts_with("GIT binary patch"));
    FileDiff {
        file,
        lines,
        added,
        removed,
        binary,
        truncated: truncated || byte_limit,
        error: None,
    }
}
