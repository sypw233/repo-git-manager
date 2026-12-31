use crate::discover::map_pool;
use crate::git::git;
use crate::types::{ActionId, BatchResult, RepoInfo};

type ActionSteps = fn(&str) -> Vec<Vec<String>>;

#[derive(Debug, Clone)]
pub struct PromptSpec {
    pub label: &'static str,
    pub placeholder: &'static str,
    pub validate: fn(&str) -> Option<String>,
}

#[derive(Debug, Clone)]
pub struct ActionDef {
    pub id: ActionId,
    pub key: &'static str,
    pub title: &'static str,
    pub description: &'static str,
    pub args: fn(&str) -> Vec<String>,
    pub steps: Option<ActionSteps>,
    pub prompt: Option<PromptSpec>,
    pub destructive: bool,
    pub timeout_ms: u64,
    pub concurrency: usize,
}

pub fn validate_branch_name(name: &str) -> Option<String> {
    let value = name.trim();
    if value.is_empty() {
        return Some("分支名不能为空".to_string());
    }
    if value.starts_with('-') {
        return Some("分支名不能以 - 开头".to_string());
    }
    if value == "@" || value == "HEAD" {
        return Some("非法分支名".to_string());
    }
    if value.chars().any(|c| {
        c.is_whitespace()
            || matches!(c, '~' | '^' | ':' | '?' | '*' | '[' | '\\' | '\x7f')
            || (c as u32) < 0x20
    }) {
        return Some("分支名包含非法字符".to_string());
    }
    if value.contains("..") || value.contains("@{") || value.contains("//") {
        return Some("分支名格式非法".to_string());
    }
    if value.starts_with('/') || value.ends_with('/') || value.ends_with('.') {
        return Some("分支名格式非法".to_string());
    }
    if value
        .split('/')
        .any(|seg| seg.starts_with('.') || seg.ends_with(".lock"))
    {
        return Some("分支名格式非法".to_string());
    }
    None
}

pub fn validate_reset_ref(arg: &str) -> Option<String> {
    let value = arg.trim();
    if value.is_empty() {
        return None;
    }
    if value.starts_with('-') {
        return Some("ref 不能以 - 开头".to_string());
    }
    if value.chars().any(|c| c.is_whitespace() || (c as u32) < 0x20 || c == '\x7f') {
        return Some("ref 不能包含空白或控制字符".to_string());
    }
    None
}

pub fn validate_action_arg(action: ActionId, arg: &str) -> Option<String> {
    match action {
        ActionId::Checkout | ActionId::Branch => validate_branch_name(arg),
        ActionId::ResetHard => validate_reset_ref(arg),
        _ => None,
    }
}

fn args_fetch(_: &str) -> Vec<String> {
    vec!["fetch".into(), "--all".into(), "--prune".into()]
}
fn args_pull(_: &str) -> Vec<String> {
    vec!["pull".into(), "--ff-only".into()]
}
fn push_parts(arg: &str) -> Option<(&str, &str, &str)> {
    let (remote, mapping) = arg.split_once(' ')?;
    let (src, dst) = mapping.split_once(':')?;
    [remote, src, dst].iter().all(|s| s.trim() == *s && validate_branch_name(s).is_none())
        .then_some((remote, src, dst))
}

fn args_push(arg: &str) -> Vec<String> {
    let Some((remote, src, dst)) = push_parts(arg) else { return vec![] };
    vec!["push".into(), "--no-follow-tags".into(), "--recurse-submodules=no".into(),
        "--".into(), remote.into(), format!("refs/heads/{src}:refs/heads/{dst}")]
}

fn push_skip_reason(repo: &RepoInfo, arg: &str) -> Option<String> {
    let Some((remote, src, _)) = push_parts(arg) else { return Some("推送参数无效".into()) };
    if !git(&repo.abs_path, &["remote", "get-url", "--push", "--", remote], 10_000).ok {
        return Some(format!("远端 {remote} 不可用"));
    }
    if !git(&repo.abs_path, &["show-ref", "--verify", "--quiet", &format!("refs/heads/{src}")], 10_000).ok {
        return Some(format!("缺少本地分支 {src}"));
    }
    None
}
fn args_status(_: &str) -> Vec<String> {
    vec!["status".into(), "-sb".into()]
}
fn args_log(_: &str) -> Vec<String> {
    vec!["log".into(), "-30".into(), "--oneline".into()]
}
fn args_stash(_: &str) -> Vec<String> {
    vec![
        "stash".into(),
        "push".into(),
        "-u".into(),
        "-m".into(),
        "repo-git-manager".into(),
    ]
}
fn args_stash_pop(_: &str) -> Vec<String> {
    vec!["stash".into(), "pop".into()]
}
fn args_add_all(_: &str) -> Vec<String> {
    vec!["add".into(), "-A".into()]
}
fn args_unstage_all(_: &str) -> Vec<String> {
    vec!["reset".into(), "-q".into()]
}
fn args_commit(arg: &str) -> Vec<String> {
    vec!["commit".into(), "-m".into(), arg.into()]
}
fn steps_commit(arg: &str) -> Vec<Vec<String>> {
    vec![
        vec!["add".into(), "-A".into()],
        vec!["commit".into(), "-m".into(), arg.into()],
    ]
}
fn args_discard(_: &str) -> Vec<String> {
    vec!["checkout".into(), "--".into(), ".".into()]
}
fn args_checkout(arg: &str) -> Vec<String> {
    // 缺少目标分支时禁止 Git 回退到还原同名文件。
    vec!["checkout".into(), arg.into(), "--".into()]
}
fn args_branch(arg: &str) -> Vec<String> {
    vec!["checkout".into(), "-b".into(), arg.into()]
}
fn args_reset_hard(arg: &str) -> Vec<String> {
    vec![
        "reset".into(),
        "--hard".into(),
        if arg.is_empty() { "HEAD".into() } else { arg.into() },
    ]
}
fn args_clean(_: &str) -> Vec<String> {
    vec!["clean".into(), "-fd".into()]
}
fn args_stage_file(arg: &str) -> Vec<String> {
    vec!["add".into(), "--".into(), arg.into()]
}
fn args_unstage_file(arg: &str) -> Vec<String> {
    vec!["reset".into(), "-q".into(), "HEAD".into(), "--".into(), arg.into()]
}
fn args_discard_file(arg: &str) -> Vec<String> {
    vec!["checkout".into(), "--".into(), arg.into()]
}
fn args_clean_file(arg: &str) -> Vec<String> {
    vec!["clean".into(), "-fd".into(), "--".into(), arg.into()]
}

pub fn actions() -> Vec<ActionDef> {
    vec![
        ActionDef {
            id: ActionId::Fetch,
            key: "f",
            title: "fetch",
            description: "git fetch --all --prune",
            args: args_fetch,
            steps: None,
            prompt: None,
            destructive: false,
            timeout_ms: 120_000,
            concurrency: 6,
        },
        ActionDef {
            id: ActionId::Pull,
            key: "p",
            title: "pull",
            description: "git pull --ff-only",
            args: args_pull,
            steps: None,
            prompt: None,
            destructive: false,
            timeout_ms: 120_000,
            concurrency: 6,
        },
        ActionDef {
            id: ActionId::Push,
            key: "P",
            title: "push",
            description: "指定远端、本地分支和目标分支…",
            args: args_push,
            steps: None,
            prompt: None,
            destructive: false,
            timeout_ms: 120_000,
            concurrency: 4,
        },
        ActionDef {
            id: ActionId::Status,
            key: "s",
            title: "status",
            description: "git status -sb",
            args: args_status,
            steps: None,
            prompt: None,
            destructive: false,
            timeout_ms: 15_000,
            concurrency: 12,
        },
        ActionDef {
            id: ActionId::Log,
            key: "l",
            title: "提交历史 Log",
            description: "浏览提交、文件和 Diff",
            args: args_log,
            steps: None,
            prompt: None,
            destructive: false,
            timeout_ms: 15_000,
            concurrency: 12,
        },
        ActionDef {
            id: ActionId::Stash,
            key: "t",
            title: "stash",
            description: "git stash push -u",
            args: args_stash,
            steps: None,
            prompt: None,
            destructive: false,
            timeout_ms: 30_000,
            concurrency: 6,
        },
        ActionDef {
            id: ActionId::StashPop,
            key: "o",
            title: "stash pop",
            description: "git stash pop",
            args: args_stash_pop,
            steps: None,
            prompt: None,
            destructive: false,
            timeout_ms: 30_000,
            concurrency: 6,
        },
        ActionDef {
            id: ActionId::AddAll,
            key: "A",
            title: "add -A",
            description: "git add -A（暂存全部改动）",
            args: args_add_all,
            steps: None,
            prompt: None,
            destructive: false,
            timeout_ms: 30_000,
            concurrency: 12,
        },
        ActionDef {
            id: ActionId::UnstageAll,
            key: "U",
            title: "unstage",
            description: "git reset -q（取消全部暂存）",
            args: args_unstage_all,
            steps: None,
            prompt: None,
            destructive: false,
            timeout_ms: 30_000,
            concurrency: 12,
        },
        ActionDef {
            id: ActionId::Commit,
            key: "m",
            title: "commit",
            description: "git add -A && git commit -m <msg>（提交全部改动）",
            args: args_commit,
            steps: Some(steps_commit),
            prompt: Some(PromptSpec {
                label: "提交信息",
                placeholder: "commit message",
                validate: |_| None,
            }),
            destructive: false,
            timeout_ms: 30_000,
            concurrency: 4,
        },
        ActionDef {
            id: ActionId::Discard,
            key: "x",
            title: "discard",
            description: "git checkout -- .（放弃未暂存改动）",
            args: args_discard,
            steps: None,
            prompt: None,
            destructive: true,
            timeout_ms: 30_000,
            concurrency: 6,
        },
        ActionDef {
            id: ActionId::Checkout,
            key: "c",
            title: "checkout",
            description: "git checkout <branch>",
            args: args_checkout,
            steps: None,
            prompt: Some(PromptSpec {
                label: "切换到分支",
                placeholder: "branch name",
                validate: validate_branch_name,
            }),
            destructive: false,
            timeout_ms: 30_000,
            concurrency: 6,
        },
        ActionDef {
            id: ActionId::Branch,
            key: "b",
            title: "branch",
            description: "git checkout -b <name>",
            args: args_branch,
            steps: None,
            prompt: Some(PromptSpec {
                label: "新建分支名",
                placeholder: "new branch name",
                validate: validate_branch_name,
            }),
            destructive: false,
            timeout_ms: 30_000,
            concurrency: 6,
        },
        ActionDef {
            id: ActionId::ResetHard,
            key: "r",
            title: "reset --hard",
            description: "git reset --hard <ref>（默认 HEAD）",
            args: args_reset_hard,
            steps: None,
            prompt: Some(PromptSpec {
                label: "重置到 ref（留空 = HEAD）",
                placeholder: "HEAD 或 commit hash",
                validate: validate_reset_ref,
            }),
            destructive: true,
            timeout_ms: 30_000,
            concurrency: 6,
        },
        ActionDef {
            id: ActionId::Clean,
            key: "C",
            title: "clean -fd",
            description: "git clean -fd（删除未跟踪文件/目录）",
            args: args_clean,
            steps: None,
            prompt: None,
            destructive: true,
            timeout_ms: 30_000,
            concurrency: 12,
        },
    ]
}

pub fn file_actions() -> Vec<ActionDef> {
    vec![
        ActionDef {
            id: ActionId::StageFile,
            key: "",
            title: "暂存文件",
            description: "git add -- <path>",
            args: args_stage_file,
            steps: None,
            prompt: None,
            destructive: false,
            timeout_ms: 30_000,
            concurrency: 1,
        },
        ActionDef {
            id: ActionId::UnstageFile,
            key: "",
            title: "取消暂存文件",
            description: "git reset -q HEAD -- <path>",
            args: args_unstage_file,
            steps: None,
            prompt: None,
            destructive: false,
            timeout_ms: 30_000,
            concurrency: 1,
        },
        ActionDef {
            id: ActionId::DiscardFile,
            key: "",
            title: "放弃文件改动",
            description: "git checkout -- <path>（放弃该文件未暂存改动）",
            args: args_discard_file,
            steps: None,
            prompt: None,
            destructive: true,
            timeout_ms: 30_000,
            concurrency: 1,
        },
        ActionDef {
            id: ActionId::CleanFile,
            key: "",
            title: "删除未跟踪文件",
            description: "git clean -fd -- <path>（删除未跟踪文件）",
            args: args_clean_file,
            steps: None,
            prompt: None,
            destructive: true,
            timeout_ms: 30_000,
            concurrency: 1,
        },
    ]
}

pub fn find_action(id: ActionId) -> Option<ActionDef> {
    actions()
        .into_iter()
        .chain(file_actions())
        .find(|a| a.id == id)
}

pub fn find_action_by_key(key: &str) -> Option<ActionDef> {
    actions().into_iter().find(|a| a.key == key)
}

pub fn action_steps(action: &ActionDef, arg: &str) -> Vec<Vec<String>> {
    match action.steps {
        Some(f) => f(arg),
        None => vec![(action.args)(arg)],
    }
}

pub fn shell_quote_arg(arg: &str) -> String {
    if arg.is_empty() {
        return "''".to_string();
    }
    if arg
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "_@%+=:,./-".contains(c))
    {
        return arg.to_string();
    }
    format!("'{}'", arg.replace('\'', "'\\''"))
}

pub fn action_command(action: &ActionDef, arg: &str) -> String {
    let steps = action_steps(action, arg)
        .into_iter()
        .map(|step| {
            let args = step.iter()
                .map(|s| shell_quote_arg(s))
                .collect::<Vec<_>>()
                .join(" ");
            format!("git {args}")
        })
        .collect::<Vec<_>>()
        .join(" && ");
    steps
}

pub fn has_remote(repo: &RepoInfo) -> bool {
    if !repo.remote_loaded {
        return true;
    }
    !repo.remote.is_empty() && repo.remote != "(无 remote)" && repo.remote != "(无法读取 remote)"
}

pub fn unavailable_reason(action: ActionId, repo: &RepoInfo) -> Option<String> {
    if matches!(
        action,
        ActionId::StageFile | ActionId::UnstageFile | ActionId::DiscardFile | ActionId::CleanFile
    ) {
        return None;
    }
    if repo.error.is_some() {
        return Some("仓库读取失败".to_string());
    }
    match action {
        ActionId::Fetch | ActionId::Push => {
            if has_remote(repo) {
                None
            } else {
                Some("无 remote".to_string())
            }
        }
        ActionId::Pull => {
            if !has_remote(repo) {
                return Some("无 remote".to_string());
            }
            if repo.branch == "(detached)" {
                return Some("detached HEAD".to_string());
            }
            if repo.upstream.is_empty() {
                return Some("无 upstream".to_string());
            }
            None
        }
        ActionId::Status => None,
        ActionId::Log => {
            if repo.head.is_empty() && repo.last_commit.is_empty() {
                Some("无提交".to_string())
            } else {
                None
            }
        }
        ActionId::Stash | ActionId::AddAll | ActionId::Commit => {
            if repo.dirty {
                None
            } else {
                Some("工作区干净".to_string())
            }
        }
        ActionId::StashPop => None,
        ActionId::UnstageAll => {
            if repo.staged > 0 {
                None
            } else {
                Some("无暂存改动".to_string())
            }
        }
        ActionId::Discard => {
            if repo.unstaged > 0 {
                None
            } else {
                Some("无未暂存改动".to_string())
            }
        }
        ActionId::Checkout | ActionId::Branch => None,
        ActionId::ResetHard => {
            if repo.last_commit.is_empty() {
                Some("无提交".to_string())
            } else {
                None
            }
        }
        ActionId::Clean => {
            if repo.untracked > 0 {
                None
            } else {
                Some("无未跟踪文件".to_string())
            }
        }
        _ => None,
    }
}

pub fn checkout_skip_reason(list: &crate::refs::BranchList, name: &str) -> Option<String> {
    let branches = match list {
        Ok(branches) => branches,
        Err(e) => return Some(format!("读取分支失败：{e}")),
    };
    match branches.iter().find(|b| b.name == name) {
        None => Some("没有此本地分支".into()),
        Some(b) if b.current => Some("已在目标分支".into()),
        _ => None,
    }
}

pub fn run_batch(
    targets: &[RepoInfo],
    action: &ActionDef,
    arg: &str,
    skip_unavailable: bool,
    prechecked: &[Option<String>],
    on_progress: Option<&(dyn Fn(usize, usize) + Sync)>,
) -> Vec<BatchResult> {
    let total = targets.len();
    let done = std::sync::atomic::AtomicUsize::new(0);
    map_pool(targets, action.concurrency, |repo, idx| {
        let start = std::time::Instant::now();
        let reason = if action.id == ActionId::Push {
            prechecked.get(idx).cloned().flatten().or_else(|| push_skip_reason(repo, arg))
        } else if skip_unavailable {
            unavailable_reason(action.id, repo).or_else(|| {
                if action.id != ActionId::Checkout { return None; }
                match prechecked.get(idx) {
                    Some(reason) => reason.clone(),
                    None => checkout_skip_reason(&crate::refs::list_branches(&repo.abs_path), arg),
                }
            })
        } else { None };
        let result = if let Some(reason) = reason {
            BatchResult {
                repo_path: repo.path.clone(),
                repo_abs: repo.abs_path.clone(),
                ok: false,
                skipped: true,
                output: format!("跳过：{}", reason),
                duration_ms: 0,
            }
        } else {
            execute_action(repo, action, arg, start)
        };
        let d = done.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
        if let Some(cb) = on_progress {
            cb(d, total);
        }
        result
    })
}

fn execute_action(
    repo: &RepoInfo,
    action: &ActionDef,
    arg: &str,
    start: std::time::Instant,
) -> BatchResult {
    let mut steps = action_steps(action, arg);
    if action.id == ActionId::UnstageFile {
        if let Some(old) = repo.changes.iter().find(|f| f.path == arg)
            .and_then(|f| f.renamed_from.as_ref())
        {
            steps[0].push(old.clone());
        }
    }
    let mut outputs: Vec<String> = Vec::new();
    let mut ok = true;
    let mut timed_out = false;
    for (step_index, step_args) in steps.iter().enumerate() {
        let args_ref: Vec<&str> = step_args.iter().map(|s| s.as_str()).collect();
        let res = git(&repo.abs_path, &args_ref, action.timeout_ms);
        let mut text_parts = Vec::new();
        if !res.stdout.trim().is_empty() {
            text_parts.push(res.stdout.trim().to_string());
        }
        if !res.stderr.trim().is_empty() {
            text_parts.push(res.stderr.trim().to_string());
        }
        if !text_parts.is_empty() {
            outputs.push(text_parts.join("\n"));
        }
        if !res.ok {
            ok = false;
            timed_out = res.timed_out;
            if step_index > 0 {
                let applied = steps[..step_index]
                    .iter()
                    .map(|step| {
                        format!(
                            "git {}",
                            step.iter()
                                .map(|s| shell_quote_arg(s))
                                .collect::<Vec<_>>()
                                .join(" ")
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(" && ");
                if action.id == ActionId::Commit {
                    outputs.push("注意：add -A 已执行，改动已暂存但 commit 失败（可执行 unstage 取消暂存）".to_string());
                } else {
                    outputs.push(format!(
                        "注意：前置步骤已执行（{}），改动已生效但后续步骤失败",
                        applied
                    ));
                }
            }
            break;
        }
    }
    let output = if outputs.is_empty() {
        if timed_out {
            "超时，已终止".to_string()
        } else {
            "(无输出)".to_string()
        }
    } else {
        outputs.join("\n")
    };
    BatchResult {
        repo_path: repo.path.clone(),
        repo_abs: repo.abs_path.clone(),
        ok,
        skipped: false,
        output,
        duration_ms: start.elapsed().as_millis(),
    }
}

