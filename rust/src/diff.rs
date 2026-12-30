use crate::git::{read_untracked, tracked_diff};
use crate::types::{ChangedFile, DiffLine, DiffLineKind, FileDiff};

const MAX_DIFF_LINES: usize = 3000;
const MAX_UNTRACKED_BYTES: usize = 512 * 1024;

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
    let mut truncated = false;
    let mut lines = Vec::new();
    let mut added = 0;
    let mut removed = 0;
    for text in output.split_terminator('\n') {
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
        } else {
            truncated = true;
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
        Ok(_) => return FileDiff {
            file,
            lines: vec![DiffLine { kind: DiffLineKind::Meta, text: "未跟踪文件超过 512 KiB，已省略预览".into() }],
            added: 0, removed: 0, binary: false, truncated: true, error: None,
        },
        Err(e) => return diff_error(file, e.to_string()),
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
    FileDiff { file, lines: Vec::new(), added: 0, removed: 0, binary: false, truncated: false, error: Some(error) }
}

pub fn load_file_diff(repo_abs: &str, file: ChangedFile) -> FileDiff {
    if file.xy == "??" {
        return load_untracked_diff(repo_abs, file);
    }
    const MAX_BYTES: usize = 1024 * 1024;
    let mut output = match tracked_diff(repo_abs, &file, MAX_BYTES) {
        Ok(text) => text,
        Err(reason) => return diff_error(file, reason),
    };
    let byte_limit = output.len() > MAX_BYTES;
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
        truncated: truncated || byte_limit,
        error: None,
    }
}
