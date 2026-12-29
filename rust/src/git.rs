use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::types::{ChangedFile, RepoInfo};

#[derive(Debug, Clone)]
pub struct GitResult {
    pub ok: bool,
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
    pub timed_out: bool,
}

const STRIPPED_GIT_ENV: &[&str] = &[
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_COMMON_DIR",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_PREFIX",
    "GIT_NAMESPACE",
];

fn git_command(cwd: &str, args: &[&str]) -> Command {
    let mut cmd = Command::new("git");
    cmd.arg("-C").arg(cwd);
    for a in args {
        cmd.arg(a);
    }
    for key in STRIPPED_GIT_ENV {
        cmd.env_remove(key);
    }
    cmd.env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    cmd
}

fn read_all<R: Read + Send + 'static>(mut r: R) -> std::thread::JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = r.read_to_end(&mut buf);
        buf
    })
}

pub fn git(cwd: &str, args: &[&str], timeout_ms: u64) -> GitResult {
    let mut cmd = git_command(cwd, args);
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            return GitResult {
                ok: false,
                code: -1,
                stdout: String::new(),
                stderr: e.to_string(),
                timed_out: false,
            }
        }
    };
    let stdout_handle = child.stdout.take().map(read_all);
    let stderr_handle = child.stderr.take().map(read_all);
    let start = Instant::now();
    let mut timed_out = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break Some(st),
            Ok(None) => {
                if start.elapsed() >= Duration::from_millis(timeout_ms) {
                    timed_out = true;
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
                std::thread::sleep(Duration::from_millis(8));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    let stdout = stdout_handle
        .and_then(|h| h.join().ok())
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    let stderr = stderr_handle
        .and_then(|h| h.join().ok())
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    let code = status.and_then(|s| s.code()).unwrap_or(-1);
    GitResult {
        ok: !timed_out && code == 0,
        code,
        stdout,
        stderr,
        timed_out,
    }
}

#[derive(Debug, Default, Clone)]
pub struct StatusData {
    pub branch: String,
    pub head: String,
    pub upstream: String,
    pub ahead: u32,
    pub behind: u32,
    pub staged: u32,
    pub unstaged: u32,
    pub untracked: u32,
    pub changes: Vec<ChangedFile>,
}

const MAX_CHANGES: usize = 200;

pub fn parse_status_v2(output: &str) -> StatusData {
    let mut data = StatusData {
        branch: "(detached)".to_string(),
        ..Default::default()
    };
    let nul = output.contains('\0');
    let records: Vec<&str> = if nul {
        output.split('\0').collect()
    } else {
        output.split('\n').collect()
    };
    let mut i = 0;
    while i < records.len() {
        let line = records[i];
        i += 1;
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix("# ") {
            if let Some(oid) = rest.strip_prefix("branch.oid ") {
                let oid = oid.trim();
                data.head = if oid == "(initial)" {
                    String::new()
                } else {
                    oid.chars().take(8).collect()
                };
            } else if let Some(b) = rest.strip_prefix("branch.head ") {
                data.branch = b.trim().to_string();
            } else if let Some(u) = rest.strip_prefix("branch.upstream ") {
                data.upstream = u.trim().to_string();
            } else if let Some(ab) = rest.strip_prefix("branch.ab ") {
                let mut parts = ab.split_whitespace();
                if let Some(a) = parts.next() {
                    data.ahead = a.trim_start_matches('+').parse().unwrap_or(0);
                }
                if let Some(b) = parts.next() {
                    data.behind = b.trim_start_matches('-').parse().unwrap_or(0);
                }
            }
            continue;
        }
        let kind = line.chars().next().unwrap_or(' ');
        if kind == '?' {
            data.untracked += 1;
            if data.changes.len() < MAX_CHANGES {
                let path = line.strip_prefix("? ").unwrap_or("").to_string();
                data.changes.push(ChangedFile {
                    xy: "??".to_string(),
                    path,
                });
            }
            continue;
        }
        let parts: Vec<&str> = line.split(' ').collect();
        if kind == '1' || kind == '2' {
            let xy = parts.get(1).copied().unwrap_or("..");
            let xy_chars: Vec<char> = xy.chars().collect();
            if xy_chars.first().copied().unwrap_or('.') != '.' {
                data.staged += 1;
            }
            if xy_chars.get(1).copied().unwrap_or('.') != '.' {
                data.unstaged += 1;
            }
            if data.changes.len() < MAX_CHANGES {
                let start = if kind == '2' { 9 } else { 8 };
                if parts.len() > start {
                    data.changes.push(ChangedFile {
                        xy: xy.to_string(),
                        path: parts[start..].join(" "),
                    });
                }
            }
            if kind == '2' && nul {
                i += 1;
            }
        } else if kind == 'u' {
            let xy = parts.get(1).copied().unwrap_or("UU");
            data.staged += 1;
            data.unstaged += 1;
            if data.changes.len() < MAX_CHANGES && parts.len() > 10 {
                data.changes.push(ChangedFile {
                    xy: xy.to_string(),
                    path: parts[10..].join(" "),
                });
            }
        }
    }
    data
}

pub fn rel_path(root_abs: &str, abs_path: &str) -> String {
    let root = std::path::Path::new(root_abs);
    let abs = std::path::Path::new(abs_path);
    if abs == root {
        return ".".to_string();
    }
    match abs.strip_prefix(root) {
        Ok(rest) => rest
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("/"),
        Err(_) => abs_path.replace('\\', "/"),
    }
}

pub fn group_of(rel: &str) -> String {
    if rel == "." || rel.is_empty() {
        return "<root>".to_string();
    }
    let parts: Vec<&str> = rel.split('/').collect();
    if parts.len() <= 1 {
        return "<root>".to_string();
    }
    let n = parts.len().saturating_sub(1).min(2);
    parts[..n].join("/")
}

pub fn read_repo_status(root_abs: &str, abs_path: &str) -> RepoInfo {
    let rel = rel_path(root_abs, abs_path);
    let name = std::path::Path::new(abs_path)
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| abs_path.to_string());
    let base = RepoInfo {
        abs_path: abs_path.to_string(),
        path: rel.clone(),
        name,
        group: group_of(&rel),
        remote: String::new(),
        remote_loaded: false,
        ..Default::default()
    };

    let status_res = git(
        abs_path,
        &[
            "status",
            "--porcelain=v2",
            "--branch",
            "--untracked-files=normal",
            "-z",
        ],
        15_000,
    );
    let log_res = git(
        abs_path,
        &[
            "log",
            "-1",
            "--pretty=format:%h%x1f%an%x1f%ar%x1f%at%x1f%s",
        ],
        15_000,
    );

    if !status_res.ok {
        let reason = if !status_res.stderr.trim().is_empty() {
            status_res.stderr.trim().to_string()
        } else if status_res.timed_out {
            "git status 超时".to_string()
        } else {
            "git status 失败".to_string()
        };
        return RepoInfo {
            branch: "(error)".to_string(),
            error: Some(reason),
            ..base
        };
    }

    let status = parse_status_v2(&status_res.stdout);
    let mut last_commit = String::new();
    let mut last_commit_author = String::new();
    let mut last_commit_date = String::new();
    let mut last_commit_ts = 0i64;
    if log_res.ok && !log_res.stdout.is_empty() {
        let parts: Vec<&str> = log_res.stdout.split('\x1f').collect();
        let hash = parts.first().copied().unwrap_or("");
        let author = parts.get(1).copied().unwrap_or("");
        let date = parts.get(2).copied().unwrap_or("");
        let ts = parts.get(3).copied().unwrap_or("");
        let subject = parts.get(4).copied().unwrap_or("");
        last_commit = format!("{} {}", hash, subject).trim().to_string();
        last_commit_author = author.to_string();
        last_commit_date = date.to_string();
        last_commit_ts = ts.trim().parse().unwrap_or(0);
    }
    let dirty = status.staged + status.unstaged + status.untracked > 0;
    RepoInfo {
        branch: status.branch,
        head: status.head,
        upstream: status.upstream,
        ahead: status.ahead,
        behind: status.behind,
        staged: status.staged,
        unstaged: status.unstaged,
        untracked: status.untracked,
        dirty,
        changes: status.changes,
        last_commit,
        last_commit_author,
        last_commit_date,
        last_commit_ts,
        ..base
    }
}

pub fn load_remote(repo: &mut RepoInfo) {
    let res = git(&repo.abs_path, &["remote", "-v"], 10_000);
    if !res.ok {
        repo.remote = "(无法读取 remote)".to_string();
        repo.remote_loaded = true;
        return;
    }
    let mut seen: Vec<(String, String)> = Vec::new();
    for line in res.stdout.lines() {
        // format: name\turl (fetch)
        let mut split = line.splitn(2, '\t');
        let name = split.next().unwrap_or("");
        let rest = split.next().unwrap_or("");
        if name.is_empty() || !rest.ends_with(" (fetch)") {
            continue;
        }
        let url = rest.trim_end_matches(" (fetch)").to_string();
        if !seen.iter().any(|(n, _)| n == name) {
            seen.push((name.to_string(), url));
        }
    }
    repo.remote = if seen.is_empty() {
        "(无 remote)".to_string()
    } else {
        seen.iter()
            .map(|(n, u)| format!("{} → {}", n, u))
            .collect::<Vec<_>>()
            .join("; ")
    };
    repo.remote_loaded = true;
}

pub fn load_remote_for(abs_path: &str) -> String {
    let res = git(abs_path, &["remote", "-v"], 10_000);
    if !res.ok {
        return "(无法读取 remote)".to_string();
    }
    let mut seen: Vec<(String, String)> = Vec::new();
    for line in res.stdout.lines() {
        let mut split = line.splitn(2, '\t');
        let name = split.next().unwrap_or("");
        let rest = split.next().unwrap_or("");
        if name.is_empty() || !rest.ends_with(" (fetch)") {
            continue;
        }
        let url = rest.trim_end_matches(" (fetch)").to_string();
        if !seen.iter().any(|(n, _)| n == name) {
            seen.push((name.to_string(), url));
        }
    }
    if seen.is_empty() {
        "(无 remote)".to_string()
    } else {
        seen.iter()
            .map(|(n, u)| format!("{} → {}", n, u))
            .collect::<Vec<_>>()
            .join("; ")
    }
}

pub fn recent_commit_subjects(repo_abs: &str, limit: usize) -> Vec<String> {
    let n = format!("-{}", limit.max(1));
    let res = git(repo_abs, &["log", &n, "--pretty=format:%s"], 10_000);
    if !res.ok {
        return Vec::new();
    }
    res.stdout
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect()
}

fn truncate_bytes_utf8(s: &str, max: usize) -> (&str, bool) {
    if s.len() <= max {
        return (s, false);
    }
    let mut end = max;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    (&s[..end], true)
}

pub fn diff_for_commit(repo_abs: &str, files: &[ChangedFile]) -> String {
    const PER_FILE_MAX: usize = 16 * 1024;
    const TOTAL_MAX: usize = 64 * 1024;
    let mut out = String::new();
    let mut total_truncated = false;
    for file in files {
        if out.len() >= TOTAL_MAX {
            total_truncated = true;
            out.push_str("\n...（总 diff 已截断，剩余文件省略）\n");
            break;
        }
        let header = format!(
            "\n=== 文件: {} ({}) ===\n",
            file.path, file.xy
        );
        let body = if file.xy == "??" {
            let full = std::path::Path::new(repo_abs).join(&file.path);
            match std::fs::read(&full) {
                Ok(bytes) => {
                    if bytes.iter().take(8192).any(|b| *b == 0) {
                        format!("[binary file: {} bytes]\n", bytes.len())
                    } else {
                        let text = String::from_utf8_lossy(&bytes);
                        let (piece, cut) = truncate_bytes_utf8(&text, PER_FILE_MAX);
                        let mut s = format!("diff --git a/{p} b/{p}\nnew file: {p}\n", p = file.path);
                        let mut line_count = 0usize;
                        for line in piece.lines() {
                            s.push('+');
                            s.push_str(line);
                            s.push('\n');
                            line_count += 1;
                        }
                        if cut {
                            s.push_str("...（文件内容已截断）\n");
                        }
                        let _ = line_count;
                        s
                    }
                }
                Err(e) => format!("[无法读取未跟踪文件: {}]\n", e),
            }
        } else {
            let res = git(
                repo_abs,
                &["diff", "--no-color", "--no-ext-diff", "HEAD", "--", &file.path],
                15_000,
            );
            let mut text = if res.ok {
                res.stdout
            } else {
                let cached = git(
                    repo_abs,
                    &["diff", "--cached", "--no-color", "--no-ext-diff", "--", &file.path],
                    15_000,
                );
                let unstaged = git(
                    repo_abs,
                    &["diff", "--no-color", "--no-ext-diff", "--", &file.path],
                    15_000,
                );
                format!("{}{}", cached.stdout, unstaged.stdout)
            };
            if text.trim().is_empty() {
                text = format!("[无文本 diff，状态 {}]\n", file.xy);
            }
            let (piece, cut) = truncate_bytes_utf8(&text, PER_FILE_MAX);
            let mut s = piece.to_string();
            if cut {
                s.push_str("\n...（单文件 diff 已截断）\n");
            }
            s
        };
        let remaining = TOTAL_MAX.saturating_sub(out.len());
        let (piece, cut) = truncate_bytes_utf8(&body, remaining.min(PER_FILE_MAX + 256));
        out.push_str(&header);
        out.push_str(piece);
        if cut {
            total_truncated = true;
            out.push_str("\n...（总 diff 已截断）\n");
            break;
        }
    }
    if total_truncated && !out.contains("已截断") {
        out.push_str("\n...（总 diff 已截断）\n");
    }
    out
}

pub fn commit_selected(
    repo_abs: &str,
    paths: &[String],
    message: &str,
    all_files: bool,
) -> Result<String, String> {
    if paths.is_empty() {
        return Err("没有勾选任何文件".to_string());
    }
    let msg = message.trim();
    if msg.is_empty() {
        return Err("提交信息不能为空".to_string());
    }
    let mut add_args: Vec<String> = vec![
        "--literal-pathspecs".to_string(),
        "add".to_string(),
        "-A".to_string(),
        "--".to_string(),
    ];
    add_args.extend(paths.iter().cloned());
    let add_ref: Vec<&str> = add_args.iter().map(|s| s.as_str()).collect();
    let add_res = git(repo_abs, &add_ref, 30_000);
    if !add_res.ok {
        let detail = if !add_res.stderr.trim().is_empty() {
            add_res.stderr.trim().to_string()
        } else if add_res.timed_out {
            "git add 超时".to_string()
        } else {
            "git add 失败".to_string()
        };
        return Err(format!("暂存选中文件失败：{}", detail));
    }
    let mut commit_args: Vec<String> = vec!["--literal-pathspecs".to_string(), "commit".to_string(), "-m".to_string(), msg.to_string()];
    if !all_files {
        commit_args.push("--".to_string());
        commit_args.extend(paths.iter().cloned());
    }
    let commit_ref: Vec<&str> = commit_args.iter().map(|s| s.as_str()).collect();
    let res = git(repo_abs, &commit_ref, 60_000);
    if res.ok {
        let mut out = String::new();
        if !res.stdout.trim().is_empty() {
            out.push_str(res.stdout.trim());
        }
        if !res.stderr.trim().is_empty() {
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(res.stderr.trim());
        }
        Ok(out)
    } else {
        let detail = if !res.stderr.trim().is_empty() {
            res.stderr.trim().to_string()
        } else if res.timed_out {
            "git commit 超时".to_string()
        } else {
            "git commit 失败".to_string()
        };
        Err(format!("提交失败：{}", detail))
    }
}
