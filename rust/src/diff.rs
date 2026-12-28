use std::fs;
use std::path::Path;

use crate::git::git;
use crate::types::{ChangedFile, DiffLine, DiffLineKind, FileDiff};

const MAX_DIFF_LINES: usize = 3000;
const MAX_UNTRACKED_BYTES: u64 = 512 * 1024;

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

fn parse_diff_output(output: &str) -> (Vec<DiffLine>, usize, usize, bool) {
    let mut raw: Vec<&str> = output.split('\n').collect();
    if raw.last() == Some(&"") {
        raw.pop();
    }
    let truncated = raw.len() > MAX_DIFF_LINES;
    let mut lines = Vec::new();
    let mut added = 0;
    let mut removed = 0;
    for text in raw {
        let kind = classify(text);
        match kind {
            DiffLineKind::Add => added += 1,
            DiffLineKind::Del => removed += 1,
            _ => {}
        }
        if lines.len() < MAX_DIFF_LINES {
            lines.push(DiffLine {
                kind,
                text: text.to_string(),
            });
        }
    }
    (lines, added, removed, truncated)
}

fn is_binary_buffer(buffer: &[u8]) -> bool {
    let limit = buffer.len().min(8192);
    buffer[..limit].contains(&0)
}

fn load_untracked_diff(repo_abs: &str, file: ChangedFile) -> FileDiff {
    let full = Path::new(repo_abs).join(&file.path);
    let meta = match fs::metadata(&full) {
        Ok(m) => m,
        Err(e) => {
            return FileDiff {
                file,
                lines: Vec::new(),
                added: 0,
                removed: 0,
                binary: false,
                truncated: false,
                error: Some(e.to_string()),
            }
        }
    };
    if !meta.is_file() {
        return FileDiff {
            file,
            lines: vec![DiffLine {
                kind: DiffLineKind::Meta,
                text: "(不是普通文件，无法预览)".to_string(),
            }],
            added: 0,
            removed: 0,
            binary: false,
            truncated: false,
            error: None,
        };
    }
    if meta.len() > MAX_UNTRACKED_BYTES {
        return FileDiff {
            file,
            lines: vec![DiffLine {
                kind: DiffLineKind::Meta,
                text: format!(
                    "未跟踪文件过大（{} KB），已省略预览",
                    (meta.len() as f64 / 1024.0).round() as u64
                ),
            }],
            added: 0,
            removed: 0,
            binary: false,
            truncated: true,
            error: None,
        };
    }
    let buffer = match fs::read(&full) {
        Ok(b) => b,
        Err(e) => {
            return FileDiff {
                file,
                lines: Vec::new(),
                added: 0,
                removed: 0,
                binary: false,
                truncated: false,
                error: Some(e.to_string()),
            }
        }
    };
    if is_binary_buffer(&buffer) {
        return FileDiff {
            file,
            lines: vec![DiffLine {
                kind: DiffLineKind::Meta,
                text: "Binary file（二进制文件，无法预览）".to_string(),
            }],
            added: 0,
            removed: 0,
            binary: true,
            truncated: false,
            error: None,
        };
    }
    let text = String::from_utf8_lossy(&buffer).into_owned();
    let mut raw: Vec<&str> = text.split('\n').collect();
    if raw.last() == Some(&"") {
        raw.pop();
    }
    let truncated = raw.len() > MAX_DIFF_LINES;
    let kept: Vec<&str> = raw.into_iter().take(MAX_DIFF_LINES).collect();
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
    for line in &kept {
        lines.push(DiffLine {
            kind: DiffLineKind::Add,
            text: format!("+{}", line),
        });
    }
    FileDiff {
        file,
        lines,
        added: kept.len(),
        removed: 0,
        binary: false,
        truncated,
        error: None,
    }
}

pub fn load_file_diff(repo_abs: &str, file: ChangedFile) -> FileDiff {
    if file.xy == "??" {
        return load_untracked_diff(repo_abs, file);
    }
    let res = git(
        repo_abs,
        &["diff", "--no-color", "--no-ext-diff", "HEAD", "--", &file.path],
        20_000,
    );
    let mut output = String::new();
    if res.ok {
        output = res.stdout;
    } else {
        let unstaged = git(
            repo_abs,
            &["diff", "--no-color", "--no-ext-diff", "--", &file.path],
            20_000,
        );
        let staged = git(
            repo_abs,
            &[
                "diff",
                "--cached",
                "--no-color",
                "--no-ext-diff",
                "--",
                &file.path,
            ],
            20_000,
        );
        if !unstaged.ok && !staged.ok {
            let reason = if !res.stderr.trim().is_empty() {
                res.stderr.trim().to_string()
            } else if !unstaged.stderr.trim().is_empty() {
                unstaged.stderr.trim().to_string()
            } else {
                "git diff 失败".to_string()
            };
            return FileDiff {
                file,
                lines: Vec::new(),
                added: 0,
                removed: 0,
                binary: false,
                truncated: false,
                error: Some(reason),
            };
        }
        let parts: Vec<String> = [staged.stdout, unstaged.stdout]
            .into_iter()
            .filter(|p| !p.trim().is_empty())
            .collect();
        output = parts.join("\n");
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
    let (lines, added, removed, truncated) = parse_diff_output(&output);
    let binary = lines.iter().any(|l| {
        l.text.starts_with("Binary files") || l.text.starts_with("GIT binary patch")
    });
    FileDiff {
        file,
        lines,
        added,
        removed,
        binary,
        truncated,
        error: None,
    }
}
