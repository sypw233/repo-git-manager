use std::io::{self, Read};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::types::{ChangedFile, RepoInfo};

#[derive(Debug, Clone)]
pub struct GitResult {
    pub ok: bool,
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
    cmd.args(args);
    for key in STRIPPED_GIT_ENV {
        cmd.env_remove(key);
    }
    cmd.env("GIT_LITERAL_PATHSPECS", "1")
        .env_remove("GIT_GLOB_PATHSPECS")
        .env_remove("GIT_ICASE_PATHSPECS")
        .env_remove("GIT_NOGLOB_PATHSPECS")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    cmd
}

fn read_all<R: Read + Send + 'static>(mut r: R, limit: u64) -> std::thread::JoinHandle<io::Result<Vec<u8>>> {
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        r.by_ref().take(limit).read_to_end(&mut buf)?;
        io::copy(&mut r, &mut io::sink())?;
        Ok(buf)
    })
}

pub fn git(cwd: &str, args: &[&str], timeout_ms: u64) -> GitResult {
    run_git(cwd, args, timeout_ms, u64::MAX)
}

pub(crate) fn run_git(cwd: &str, args: &[&str], timeout_ms: u64, limit: u64) -> GitResult {
    let mut cmd = git_command(cwd, args);
    let fail = |msg: String, timed_out| GitResult {
        ok: false, stdout: String::new(), stderr: msg, timed_out,
    };
    let (ok, out, err) = match run_piped(&mut cmd, Duration::from_millis(timeout_ms), limit) {
        Ok(output) => output,
        Err(e) => return fail(e.to_string(), e.kind() == io::ErrorKind::TimedOut),
    };
    let stdout = match String::from_utf8(out) {
        Ok(s) => s,
        Err(_) if args.contains(&"--porcelain=v2") || args.contains(&"for-each-ref") || args.contains(&"--name-status") => {
            return fail("Git 返回了非 UTF-8 路径或引用，无法安全识别操作目标".into(), false);
        }
        Err(e) => String::from_utf8_lossy(e.as_bytes()).into_owned(),
    };
    GitResult { ok, stdout, stderr: String::from_utf8_lossy(&err).into_owned(), timed_out: false }
}

#[cfg(windows)]
fn child_job(child: &std::process::Child) -> Option<std::os::windows::io::OwnedHandle> {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows_sys::Win32::System::JobObjects::{AssignProcessToJobObject, CreateJobObjectW};
    // The newly created job handle belongs to this call, even if assignment fails.
    unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if job.is_null() { return None; }
        let owned = OwnedHandle::from_raw_handle(job);
        (AssignProcessToJobObject(job, child.as_raw_handle()) != 0).then_some(owned)
    }
}

pub(crate) fn run_piped(cmd: &mut Command, timeout: Duration, limit: u64) -> io::Result<(bool, Vec<u8>, Vec<u8>)> {
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(cmd, 0);
    let deadline = Instant::now() + timeout;
    let mut child = cmd.spawn()?;
    #[cfg(windows)]
    let job = child_job(&child);
    let out = read_all(child.stdout.take().unwrap(), limit);
    let err = read_all(child.stderr.take().unwrap(), 256 * 1024);
    // Wait for both pipes before reaping the group leader so its PID cannot be reused.
    loop {
        if out.is_finished() && err.is_finished() {
            if let Some(status) = child.try_wait()? {
                let reader_error = |_| io::Error::other("读取 Git 输出失败");
                return Ok((status.success(), out.join().map_err(reader_error)??, err.join().map_err(reader_error)??));
            }
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            #[cfg(unix)]
            unsafe { libc::killpg(child.id() as libc::pid_t, libc::SIGKILL); }
            #[cfg(windows)]
            if let Some(job) = job {
                use std::os::windows::io::AsRawHandle;
                unsafe { windows_sys::Win32::System::JobObjects::TerminateJobObject(job.as_raw_handle(), 1); }
            }
            let _ = child.kill();
            std::thread::spawn(move || child.wait());
            return Err(io::Error::new(io::ErrorKind::TimedOut, "Git 命令或输出读取超时"));
        }
        std::thread::sleep(remaining.min(Duration::from_millis(8)));
    }
}

#[derive(Debug, Default, Clone)]
pub struct StatusData {
    pub branch: String,
    pub head: String,
    pub upstream: String,
    pub comparison_known: bool,
    pub ahead: u32,
    pub behind: u32,
    pub staged: u32,
    pub unstaged: u32,
    pub untracked: u32,
    pub changes: Vec<ChangedFile>,
    pub changes_truncated: bool,
}

const MAX_CHANGES: usize = 200;

pub fn parse_status_v2(output: &str) -> StatusData {
    let mut data = StatusData {
        branch: "(detached)".to_string(),
        ..Default::default()
    };
    let nul = output.contains('\0');
    let mut records = output.split(if nul { '\0' } else { '\n' });
    while let Some(line) = records.next() {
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
                let ahead = parts.next().and_then(|s| s.strip_prefix('+')?.parse().ok());
                let behind = parts.next().and_then(|s| s.strip_prefix('-')?.parse().ok());
                if let (Some(a), Some(b)) = (ahead, behind) {
                    data.ahead = a;
                    data.behind = b;
                    data.comparison_known = true;
                }
            }
            continue;
        }
        let kind = line.chars().next().unwrap_or(' ');
        if matches!(kind, '?' | '1' | '2' | 'u') && data.changes.len() == MAX_CHANGES {
            data.changes_truncated = true;
        }
        if kind == '?' {
            data.untracked += 1;
            if data.changes.len() < MAX_CHANGES {
                let path = line.strip_prefix("? ").unwrap_or("").to_string();
                data.changes.push(ChangedFile {
                    xy: "??".to_string(),
                    renamed_from: None,
                    path,
                });
            }
            continue;
        }
        let path_index = match kind {
            '1' => 8,
            '2' => 9,
            'u' => 10,
            _ => continue,
        };
        let old = if kind == '2' && nul { records.next() } else { None };
        let mut fields = line.splitn(path_index + 1, ' ');
        let Some(xy) = fields.nth(1) else { continue };
        data.staged += u32::from(kind == 'u' || !xy.starts_with('.'));
        data.unstaged += u32::from(kind == 'u' || !xy.ends_with('.'));
        if data.changes.len() < MAX_CHANGES {
            if let Some(path) = fields.nth(path_index - 2) {
                data.changes.push(ChangedFile {
                    xy: xy.to_owned(),
                    renamed_from: old.filter(|_| xy.contains('R')).map(str::to_owned),
                    path: path.to_owned(),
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
            "--ahead-behind",
            "--untracked-files=all",
            "-z",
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

    let log_res = git(
        abs_path,
        &[
            "log",
            "-1",
            "--pretty=format:%h%x1f%an%x1f%ar%x1f%at%x1f%s",
        ],
        15_000,
    );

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
        comparison_known: status.comparison_known,
        ahead: status.ahead,
        behind: status.behind,
        staged: status.staged,
        unstaged: status.unstaged,
        untracked: status.untracked,
        dirty,
        changes: status.changes.into(),
        changes_truncated: status.changes_truncated,
        last_commit,
        last_commit_author,
        last_commit_date,
        last_commit_ts,
        ..base
    }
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

pub fn read_untracked(root: &str, path: &str, limit: usize) -> io::Result<Vec<u8>> {
    let full = Path::new(root).join(path);
    if !full.symlink_metadata()?.is_file() {
        return Err(io::Error::other("跳过符号链接或非普通文件"));
    }
    let mut bytes = Vec::new();
    std::fs::File::open(full)?.take(limit as u64 + 1).read_to_end(&mut bytes)?;
    Ok(bytes)
}

pub fn tracked_diff(root: &str, file: &ChangedFile, limit: usize) -> Result<String, String> {
    tracked_patch(root, file, limit, false)
}

pub fn tracked_patch(root: &str, file: &ChangedFile, limit: usize, full: bool) -> Result<String, String> {
    let run = |extra: &[&str]| {
        let mut args = vec!["diff", "--no-color", "--no-ext-diff", "--no-textconv"];
        if full && !extra.contains(&"--quiet") {
            args.extend([crate::diff::FULL_CONTEXT, "--find-renames"]);
        }
        args.extend_from_slice(extra);
        args.extend(["--", &file.path]);
        if let Some(old) = file.renamed_from.as_deref() {
            args.push(old);
        }
        run_git(root, &args, 20_000, limit as u64 + 1)
    };
    // 大仓库逐路径比较 HEAD 和工作树会遍历整棵树。先核实索引，避免依赖过期的状态列表。
    let quick: Option<&[&str]> = match file.xy.as_str() {
        ".M" | ".D" | ".T" if run(&["--cached", "--quiet", "HEAD"]).ok => Some(&[]),
        "M." | "A." | "D." | "T." | "R." if run(&["--quiet"]).ok => Some(&["--cached", "HEAD"]),
        _ => None,
    };
    if let Some(args) = quick {
        let result = run(args);
        if result.ok {
            return Ok(result.stdout);
        }
    }
    let head = run(&["HEAD"]);
    if head.ok { return Ok(head.stdout); }
    if full {
        if file.xy.starts_with('A') && !git(root, &["rev-parse", "--verify", "HEAD"], 5000).ok {
            return Ok(String::new());
        }
        return Err(head.stderr.trim().to_owned());
    }
    // 首次提交之前没有 HEAD，分别展示索引和工作树的变更。
    let staged = run(&["--cached"]);
    let unstaged = run(&[]);
    if staged.ok && unstaged.ok {
        Ok(staged.stdout + &unstaged.stdout)
    } else {
        Err(if head.timed_out { "git diff 超时".into() } else { head.stderr.trim().to_owned() })
    }
}

pub fn diff_for_commit(repo_abs: &str, files: &[ChangedFile]) -> String {
    const PER_FILE_MAX: usize = 16 * 1024;
    const TOTAL_MAX: usize = 64 * 1024;
    const END: &str = "\n...（总 diff 已截断）\n";
    let mut out = String::new();
    for file in files {
        let header = format!("\n=== 文件: {} ({}) ===\n", file.path, file.xy);
        let remaining = TOTAL_MAX - out.len() - END.len();
        if remaining <= header.len() {
            out.push_str(END);
            break;
        }
        out.push_str(&header);
        let text = if file.xy == "??" {
            match read_untracked(repo_abs, &file.path, PER_FILE_MAX) {
                Ok(bytes) if bytes.iter().take(8192).any(|b| *b == 0) => "[binary file]\n".into(),
                Ok(bytes) => String::from_utf8_lossy(&bytes).lines().map(|l| format!("+{l}\n")).collect(),
                Err(e) => format!("[无法读取未跟踪文件: {e}]\n"),
            }
        } else {
            tracked_diff(repo_abs, file, PER_FILE_MAX).unwrap_or_else(|e| format!("[git diff 失败: {e}]\n"))
        };
        let available = remaining - header.len();
        let (piece, cut) = truncate_bytes_utf8(&text, available.min(PER_FILE_MAX));
        out.push_str(piece);
        if cut {
            let mark = "\n...（单文件 diff 已截断）\n";
            if available < PER_FILE_MAX + mark.len() {
                out.push_str(END);
                break;
            }
            out.push_str(mark);
        }
    }
    out
}

pub fn commit_selected(
    repo_abs: &str,
    files: &[ChangedFile],
    message: &str,
) -> Result<String, String> {
    if files.is_empty() {
        return Err("没有勾选任何文件".to_string());
    }
    let msg = message.trim();
    if msg.is_empty() {
        return Err("提交信息不能为空".to_string());
    }
    // 路径提交直接读取工作树，只有未跟踪文件需要先让 Git 识别路径。
    let mut add = vec!["add", "-N", "--"];
    let mut commit = vec!["commit", "--only", "-m", msg, "--"];
    for file in files {
        let full = Path::new(repo_abs).join(&file.path);
        if full.symlink_metadata().is_ok_and(|meta| meta.is_dir()) {
            return Err(format!("{} 是目录，请单独处理子仓库或刷新后选择文件", file.path));
        }
        if let Some(old) = &file.renamed_from {
            if std::fs::symlink_metadata(std::path::Path::new(repo_abs).join(old)).is_ok() {
                return Err(format!("重命名原路径 {} 已重新存在，请先单独处理该路径", old));
            }
            commit.push(old);
        }
        if file.xy == "??" {
            add.push(&file.path);
        }
        commit.push(&file.path);
    }
    if add.len() > 3 {
        let res = git(repo_abs, &add, 30_000);
        if !res.ok {
            return Err(format!("登记新文件失败：{}", res.stderr.trim()));
        }
    }
    let res = git(repo_abs, &commit, 60_000);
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
        let note = if add.len() > 3 { "（已执行 git add -N，新文件可能保留意向添加标记）" } else { "" };
        Err(format!("提交失败：{detail}{note}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    struct TestRepo(std::path::PathBuf);

    impl Drop for TestRepo {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    impl TestRepo {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!(
                "rgm-{}-{:?}", std::process::id(), std::thread::current().id()
            ));
            fs::create_dir(&dir).unwrap();
            let repo = Self(dir);
            repo.run(&["init", "-q"]);
            for (key, value) in [
                ("user.name", "RGM test"), ("user.email", "test@example.invalid"),
                ("commit.gpgSign", "false"), ("core.hooksPath", ".git/no-hooks"),
                ("status.renames", "true"), ("core.autocrlf", "false"),
            ] {
                repo.run(&["config", key, value]);
            }
            repo
        }

        fn path(&self) -> &str { self.0.to_str().unwrap() }

        fn run(&self, args: &[&str]) -> String {
            let result = git(self.path(), args, 5000);
            assert!(result.ok, "{args:?}: {}", result.stderr);
            result.stdout
        }
    }

    #[test]
    fn history_pages_stay_on_the_original_tip_and_keep_empty_commits() {
        use crate::refs::list_commits;
        let repo = TestRepo::new();
        for msg in ["初始", "middle", "tip"] {
            repo.run(&["commit", "--allow-empty", "-m", msg]);
        }
        let (page, more) = list_commits(repo.path(), "HEAD", 0, 2).unwrap();
        assert!(more);
        assert_eq!(page.len(), 2);
        assert_eq!(page[0].author, "RGM test");
        assert_eq!(page[1].subject, "middle");
        repo.run(&["commit", "--allow-empty", "-m", "later"]);
        let (last, more) = list_commits(repo.path(), &page[0].hash, 2, 2).unwrap();
        assert!(!more);
        assert_eq!(last.len(), 1);
        assert_eq!(last[0].subject, "初始");
        let (rev, files) = crate::diff::Revision::load(repo.path(), page[0].hash.clone()).unwrap();
        assert!(files.is_empty());
        assert_eq!(rev.parent.as_deref(), Some(page[1].hash.as_str()));
    }

    #[test]
    fn history_previews_root_rename_and_deletion_without_reading_local_edits() {
        use crate::diff::Revision;
        let repo = TestRepo::new();
        let head = || repo.run(&["rev-parse", "HEAD"]).trim().to_string();
        fs::write(repo.0.join("old [x]"), "original\n").unwrap();
        repo.run(&["add", "-A"]);
        repo.run(&["commit", "-m", "root", "-m", "longer description"]);
        let root = head();
        repo.run(&["mv", "old [x]", "新文件"]);
        repo.run(&["commit", "-m", "rename"]);
        let rename = head();
        repo.run(&["rm", "新文件"]);
        repo.run(&["commit", "-m", "delete"]);
        fs::write(repo.0.join("old [x]"), "local\n").unwrap();
        repo.run(&["add", "-A"]);
        let before = repo.run(&["status", "--porcelain"]);
        let (rev, files) = Revision::load(repo.path(), root).unwrap();
        assert!(rev.parent.is_none());
        assert!(rev.description.contains("longer description"));
        assert_eq!(files[0].xy, "A");
        let patch = rev.patch(repo.path(), files[0].clone(), false);
        assert!(patch.lines.iter().any(|l| l.text == "+original"));
        assert!(!patch.lines.iter().any(|l| l.text.contains("local")));
        let (rev, files) = Revision::load(repo.path(), rename).unwrap();
        assert_eq!(files[0].xy, "R");
        assert_eq!(files[0].renamed_from.as_deref(), Some("old [x]"));
        assert_eq!(files[0].path, "新文件");
        let patch = rev.patch(repo.path(), files[0].clone(), false);
        let full = rev.patch(repo.path(), files[0].clone(), true);
        assert_eq!(full.lines[0].text, " original");
        assert!(patch.lines.iter().any(|l| l.text.starts_with("rename from")));
        let (rev, files) = Revision::load(repo.path(), head()).unwrap();
        assert_eq!(files[0].xy, "D");
        assert_eq!(rev.patch(repo.path(), files[0].clone(), true).removed, 1);
        assert_eq!(before, repo.run(&["status", "--porcelain"]));
    }

    #[test]
    fn full_diff_uses_the_requested_snapshot_and_keeps_distant_context() {
        use crate::diff::{load_file_diff, Revision};
        use crate::types::DiffLineKind;
        let repo = TestRepo::new();
        let path = repo.0.join("[file]");
        let original = format!("start\n{}-- old\n{}end\n", "before\n".repeat(3200), "after\n".repeat(12));
        fs::write(&path, &original).unwrap();
        let file = || read_repo_status(repo.path(), repo.path()).changes[0].clone();
        assert_eq!(load_file_diff(repo.path(), file(), true).added, 3215);
        repo.run(&["add", "-A"]);
        repo.run(&["commit", "-m", "base"]);
        fs::write(&path, original.replace("-- old", "++ new")).unwrap();
        let change = file();
        assert!(load_file_diff(repo.path(), change.clone(), false).lines.len() < 20);
        let full = load_file_diff(repo.path(), change, true);
        assert_eq!((full.added, full.removed), (1, 1));
        assert_eq!(full.lines.first().unwrap().text, " start");
        assert_eq!(full.lines.last().unwrap().text, " end");
        assert_eq!(full.lines[3201].kind, DiffLineKind::Del);
        assert_eq!(full.lines[3202].kind, DiffLineKind::Add);
        repo.run(&["commit", "-am", "change"]);
        fs::write(path, "local only").unwrap();
        let head = repo.run(&["rev-parse", "HEAD"]).trim().to_owned();
        let (rev, files) = Revision::load(repo.path(), head).unwrap();
        let snapshot = rev.patch(repo.path(), files[0].clone(), true);
        assert_eq!(snapshot.lines.len(), full.lines.len());
        assert_eq!(snapshot.lines[3202].text, "+++ new");
        assert_eq!(snapshot.lines.last().unwrap().text, " end");
    }

    #[test]
    fn history_resets_preserve_the_expected_index_and_worktree() {
        use crate::history::{Operation::*, Plan};
        let repo = TestRepo::new();
        let file = repo.0.join("file");
        let head = || repo.run(&["rev-parse", "HEAD"]).trim().to_string();
        fs::write(&file, "base").unwrap();
        repo.run(&["add", "file"]);
        repo.run(&["commit", "-m", "base"]);
        let base = head();
        fs::write(&file, "later").unwrap();
        repo.run(&["commit", "-am", "later"]);
        let tip = head();
        let info = read_repo_status(repo.path(), repo.path());
        for (op, index, worktree) in [(Soft, "later", "later"), (Mixed, "base", "later"), (Hard, "base", "base")] {
            let result = Plan { op, tip: tip.clone(), hash: base.clone(), name: String::new() }.run(&info);
            assert!(result.ok, "{}", result.output);
            assert_eq!(head(), base);
            assert_eq!(repo.run(&["show", ":file"]), index);
            assert_eq!(fs::read_to_string(&file).unwrap(), worktree);
            repo.run(&["reset", "--hard", &tip]);
        }
    }

    #[test]
    fn history_writes_target_the_picked_commit() {
        use crate::history::{Operation::*, Plan};
        let repo = TestRepo::new();
        let head = || repo.run(&["rev-parse", "HEAD"]).trim().to_string();
        repo.run(&["commit", "--allow-empty", "-m", "root"]);
        let root = head();
        let file = repo.0.join("added");
        fs::write(&file, "value").unwrap();
        repo.run(&["add", "added"]);
        repo.run(&["commit", "-m", "feature"]);
        let feature = head();
        let info = read_repo_status(repo.path(), repo.path());
        let execute = |op, hash: &str, name: &str| {
            let result = Plan { op, tip: head(), hash: hash.into(), name: name.into() }.run(&info);
            assert!(result.ok, "{}", result.output);
        };
        execute(Branch, &root, "topic/test");
        execute(Tag, &feature, "local-tag");
        assert_eq!(repo.run(&["rev-parse", "topic/test"]).trim(), root);
        assert_eq!(repo.run(&["rev-parse", "local-tag"]).trim(), feature);
        assert_eq!(head(), feature);
        execute(Revert, &feature, "");
        assert!(!file.exists());
        execute(CherryPick, &feature, "");
        assert_eq!(fs::read_to_string(&file).unwrap(), "value");
        execute(Detach, &root, "");
        assert_eq!(head(), root);
        assert_eq!(repo.run(&["branch", "--show-current"]).trim(), "");
    }

    #[test]
    fn history_reset_rejects_stale_or_busy_repos_and_local_changes() {
        use crate::history::{Operation, Plan};
        let repo = TestRepo::new();
        let head = || repo.run(&["rev-parse", "HEAD"]).trim().to_string();
        repo.run(&["commit", "--allow-empty", "-m", "root"]);
        let hash = head();
        repo.run(&["commit", "--allow-empty", "-m", "tip"]);
        let info = read_repo_status(repo.path(), repo.path());
        let plan = Plan { op: Operation::Hard, tip: head(), hash, name: String::new() };
        let blocked = |text: &str| {
            let before = head();
            let result = plan.run(&info);
            assert!(!result.ok && result.output.contains(text), "{}", result.output);
            assert_eq!(head(), before);
        };
        let marker = repo.0.join(".git/CHERRY_PICK_HEAD");
        fs::write(&marker, &plan.hash).unwrap();
        blocked("未结束");
        fs::remove_file(marker).unwrap();
        let local = repo.0.join("local");
        fs::write(&local, "keep me").unwrap();
        blocked("工作区有改动");
        repo.run(&["add", "local"]);
        blocked("工作区有改动");
        assert_eq!(fs::read_to_string(local).unwrap(), "keep me");
        repo.run(&["rm", "-f", "local"]);
        repo.run(&["checkout", "-b", "other"]);
        blocked("HEAD 已变化");
        repo.run(&["checkout", "-"]);
        repo.run(&["commit", "--allow-empty", "-m", "newer"]);
        blocked("HEAD 已变化");
    }

    #[test]
    fn history_compares_merge_to_first_parent() {
        let repo = TestRepo::new();
        repo.run(&["commit", "--allow-empty", "-m", "base"]);
        repo.run(&["checkout", "-b", "feature"]);
        fs::write(repo.0.join("binary"), [0, 1, 2]).unwrap();
        repo.run(&["add", "-A"]);
        repo.run(&["commit", "-m", "feature"]);
        repo.run(&["checkout", "-"]);
        repo.run(&["merge", "--no-ff", "-m", "merge", "feature"]);
        let (commits, _) = crate::refs::list_commits(repo.path(), "HEAD", 0, 3).unwrap();
        assert!(commits[0].merge && !commits[1].merge);
        let hash = repo.run(&["rev-parse", "HEAD"]);
        let (rev, files) = crate::diff::Revision::load(repo.path(), hash.trim().into()).unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].path, "binary");
        assert!(rev.patch(repo.path(), files[0].clone(), false).binary);
        assert!(rev.patch(repo.path(), files[0].clone(), true).binary);
    }

    #[test]
    fn upstream_requires_a_real_comparison_even_when_counts_are_zero() {
        use crate::types::SyncState;
        let repo = TestRepo::new();
        let status = || read_repo_status(repo.path(), repo.path());
        repo.run(&["commit", "--allow-empty", "-m", "base"]);
        assert_eq!(status().sync_state(), SyncState::NoUpstream);
        repo.run(&["remote", "add", "origin", "."]);
        let upstream = "refs/remotes/origin/base";
        repo.run(&["update-ref", upstream, "HEAD"]);
        repo.run(&["branch", "--set-upstream-to=origin/base"]);
        repo.run(&["config", "status.aheadBehind", "false"]);
        assert_eq!(status().sync_state(), SyncState::Synced);
        repo.run(&["commit", "--allow-empty", "-m", "one"]);
        assert_eq!(status().sync_state(), SyncState::Ahead);
        repo.run(&["update-ref", "-d", upstream]);
        assert_eq!(status().sync_state(), SyncState::Unknown);
        assert!(!parse_status_v2("# branch.ab +? -?\0").comparison_known);
    }

    #[test]
    #[cfg(unix)]
    fn inherited_pipes_do_not_extend_the_timeout() {
        let mut cmd = Command::new("sh");
        cmd.args(["-c", "sleep 4 & exit 0"]).stdout(Stdio::piped()).stderr(Stdio::piped());
        let start = Instant::now();
        let err = run_piped(&mut cmd, Duration::from_millis(150), 1024).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::TimedOut);
        assert!(start.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn push_explicit_branch_only_and_reject_non_fast_forward() {
        use crate::actions::{find_action, run_batch};
        use crate::types::ActionId;
        let repo = TestRepo::new();
        let remote = repo.0.join("target.git");
        repo.run(&["init", "--bare", "-q", remote.to_str().unwrap()]);
        repo.run(&["remote", "add", "dest", remote.to_str().unwrap()]);
        repo.run(&["commit", "--allow-empty", "-m", "first"]);
        repo.run(&["branch", "topic/src"]);
        repo.run(&["commit", "--allow-empty", "-m", "next"]);
        let head = repo.run(&["rev-parse", "HEAD"]);
        let source = repo.run(&["rev-parse", "topic/src"]);
        let refs = crate::refs::push_refs(repo.path()).unwrap();
        assert_eq!(refs.remotes, ["dest"]);
        assert_eq!(refs.local[1], "topic/src");
        let targets = [read_repo_status(repo.path(), repo.path())];
        let action = find_action(ActionId::Push).unwrap();
        let push = |arg| run_batch(&targets, &action, arg, true, &[], None).remove(0);
        for arg in ["", "dest :main", "dest +topic/src:main", "dest topic/src:a:b", "missing topic/src:main", "dest absent:main"] {
            assert!(push(arg).skipped, "{arg}");
        }
        let result = push("dest topic/src:review/test");
        assert!(result.ok, "{}", result.output);
        assert_eq!(repo.run(&["--git-dir=target.git", "rev-parse", "review/test"]), source);
        assert_eq!(repo.run(&["rev-parse", "HEAD"]), head);
        let mapping = format!("dest {}:review/test", refs.local[0]);
        assert!(push(&mapping).ok);
        assert!(!push("dest topic/src:review/test").ok);
        assert_eq!(repo.run(&["--git-dir=target.git", "rev-parse", "review/test"]), head);
    }

    #[test]
    fn unstage_rename_preserves_other_staged_files() {
        use crate::actions::{find_action, run_batch};
        use crate::types::ActionId;
        let repo = TestRepo::new();
        fs::write(repo.0.join("old [1]"), "base").unwrap();
        repo.run(&["add", "-A"]);
        repo.run(&["commit", "-m", "initial"]);
        repo.run(&["mv", "old [1]", "new name"]);
        fs::write(repo.0.join("other"), "keep").unwrap();
        repo.run(&["add", "other"]);
        let status = read_repo_status(repo.path(), repo.path());
        let action = find_action(ActionId::UnstageFile).unwrap();
        let results = run_batch(&[status], &action, "new name", false, &[], None);
        assert!(results[0].ok, "{}", results[0].output);
        assert_eq!(repo.run(&["diff", "--cached", "--name-only"]), "other\n");
        assert_eq!(fs::read_to_string(repo.0.join("new name")).unwrap(), "base");
    }

    #[test]
    fn checkout_missing_branch_never_restores_a_file() {
        use crate::actions::{find_action, run_batch};
        use crate::types::ActionId;
        let repo = TestRepo::new();
        let path = repo.0.join("local-file");
        fs::write(&path, "base").unwrap();
        repo.run(&["add", "local-file"]);
        repo.run(&["commit", "-m", "initial"]);
        fs::write(&path, "keep this").unwrap();
        let targets = [read_repo_status(repo.path(), repo.path())];
        let checkout = find_action(ActionId::Checkout).unwrap();
        repo.run(&["tag", "local-file"]);
        let missing = run_batch(&targets, &checkout, "local-file", true, &[], None);
        assert!(missing[0].skipped && missing[0].output.contains("没有此本地分支"));
        repo.run(&["symbolic-ref", "HEAD"]);
        repo.run(&["branch", "local-file"]);
        assert!(run_batch(&targets, &checkout, "local-file", true, &[], None)[0].ok);
        assert_eq!(repo.run(&["symbolic-ref", "HEAD"]).trim(), "refs/heads/local-file");
        let current = run_batch(&targets, &checkout, "local-file", true, &[], None);
        assert!(current[0].skipped && current[0].output.contains("已在目标分支"));
        assert_eq!(fs::read_to_string(path).unwrap(), "keep this");
    }

    #[test]
    fn selected_commit_preserves_unselected_index_and_literal_names() {
        let repo = TestRepo::new();
        fs::create_dir(repo.0.join("dir")).unwrap();
        for path in ["dir/文件[1]", "dir/文件1", "dir/other"] {
            fs::write(repo.0.join(path), path).unwrap();
        }
        repo.run(&["add", "dir/文件1"]);
        let status = read_repo_status(repo.path(), repo.path());
        assert_eq!(status.changes.len(), 3);
        let chosen = status.changes.iter().find(|f| f.path == "dir/文件[1]").unwrap();
        commit_selected(repo.path(), std::slice::from_ref(chosen), "initial").unwrap();
        assert_eq!(repo.run(&["ls-tree", "-rz", "--name-only", "HEAD"]), "dir/文件[1]\0");
        assert_eq!(repo.run(&["diff", "--cached", "--name-only", "-z"]), "dir/文件1\0");
        assert_eq!(repo.run(&["ls-files", "--others", "-z"]), "dir/other\0");
    }

    #[test]
    fn rename_commits_both_paths_and_leaves_other_changes_staged() {
        let repo = TestRepo::new();
        for name in ["old name", "other"] {
            fs::write(repo.0.join(name), name).unwrap();
        }
        repo.run(&["add", "-A"]);
        repo.run(&["commit", "-m", "initial"]);
        repo.run(&["mv", "old name", "new name"]);
        fs::write(repo.0.join("other"), "staged").unwrap();
        repo.run(&["add", "other"]);
        let status = read_repo_status(repo.path(), repo.path());
        let file = status.changes.iter().find(|f| f.path == "new name").unwrap();
        assert_eq!(file.renamed_from.as_deref(), Some("old name"));
        assert!(tracked_diff(repo.path(), file, 4096).unwrap().contains("old name"));
        commit_selected(repo.path(), std::slice::from_ref(file), "rename").unwrap();
        assert_eq!(repo.run(&["ls-tree", "--name-only", "HEAD"]), "new name\nother\n");
        assert_eq!(repo.run(&["show", "HEAD:other"]), "other");
        assert_eq!(repo.run(&["show", ":other"]), "staged");
    }

    #[test]
    fn preview_matches_head_even_if_the_index_changed_after_status() {
        let repo = TestRepo::new();
        let path = repo.0.join("a");
        fs::write(&path, "base\n").unwrap();
        repo.run(&["add", "a"]);
        repo.run(&["commit", "-m", "base"]);
        fs::write(&path, "staged\n").unwrap();
        let status = read_repo_status(repo.path(), repo.path());
        let file = &status.changes[0];
        assert_eq!(file.xy, ".M");
        let compare = |file: &ChangedFile| {
            assert_eq!(
                tracked_diff(repo.path(), file, 4096).unwrap(),
                repo.run(&["diff", "--no-color", "--no-ext-diff", "--no-textconv", "HEAD", "--", "a"])
            );
        };
        compare(file);
        repo.run(&["add", "a"]);
        compare(file);
        let staged = read_repo_status(repo.path(), repo.path());
        compare(&staged.changes[0]);
        fs::write(path, "working\n").unwrap();
        compare(&staged.changes[0]);
        compare(file);
    }

    #[test]
    fn status_counts_hidden_changes_without_selecting_them() {
        let input: String = (0..201).map(|i| format!("? file {i}\0")).collect();
        let status = parse_status_v2(&input);
        assert!(status.changes_truncated);
        assert_eq!(status.untracked, 201);
        assert_eq!(status.changes.len(), MAX_CHANGES);
        assert_eq!(status.changes.last().unwrap().path, "file 199");
    }
}
