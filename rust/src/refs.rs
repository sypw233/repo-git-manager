use crate::git::git;

pub type BranchList = Result<Vec<BranchInfo>, String>;

#[derive(Debug, Clone, Default)]
pub struct PushRefs {
    pub remotes: Vec<String>,
    pub local: Vec<String>,
    pub tracking: Vec<String>,
}

pub fn push_refs(path: &str) -> Result<PushRefs, String> {
    let names = git(path, &["remote"], 10_000);
    if !names.ok {
        return Err(names.stderr);
    }
    let mut result = PushRefs::default();
    let valid = |s: &str| s.trim() == s && crate::actions::validate_branch_name(s).is_none();
    result
        .remotes
        .extend(names.stdout.lines().filter(|s| valid(s)).map(String::from));
    if result.remotes.is_empty() {
        return Err("无可用远端".into());
    }
    let refs = git(
        path,
        &[
            "for-each-ref",
            "--sort=-committerdate",
            "--format=%(refname)%09%(HEAD)%09%(symref)",
            "refs/heads",
            "refs/remotes",
        ],
        15_000,
    );
    if !refs.ok {
        return Err(refs.stderr);
    }
    for row in refs.stdout.lines() {
        let mut fields = row.split('\t');
        let name = fields.next().unwrap_or_default();
        let current = fields.next() == Some("*");
        if fields.next() != Some("") {
            continue;
        }
        if let Some(local) = name.strip_prefix("refs/heads/").filter(|s| valid(s)) {
            if current {
                result.local.insert(0, local.into());
            } else {
                result.local.push(local.into());
            }
        } else if let Some(remote) = name.strip_prefix("refs/remotes/") {
            result.tracking.push(remote.into());
        }
    }
    if result.local.is_empty() {
        return Err("没有可推送的本地分支".into());
    }
    Ok(result)
}

#[derive(Debug, Clone)]
pub struct BranchInfo {
    pub name: String,
    pub current: bool,
    pub upstream: String,
    pub date: String,
}

#[derive(Debug, Clone)]
pub struct CommitInfo {
    pub hash: String,
    pub short: String,
    pub subject: String,
    pub author: String,
    pub date: String,
}

pub fn list_branches(repo_abs: &str) -> BranchList {
    let res = git(
        repo_abs,
        &[
            "for-each-ref",
            "--sort=-committerdate",
            "--format=%(refname:strip=2)%09%(HEAD)%09%(upstream:short)%09%(committerdate:relative)",
            "refs/heads",
        ],
        15_000,
    );
    if !res.ok {
        return Err(if !res.stderr.trim().is_empty() {
            res.stderr.trim().to_string()
        } else {
            "读取分支失败".to_string()
        });
    }
    let mut branches = Vec::new();
    for line in res.stdout.lines() {
        if line.trim().is_empty() {
            continue;
        }
        let parts: Vec<&str> = line.split('\t').collect();
        let name = parts.first().copied().unwrap_or("");
        if name.is_empty() {
            continue;
        }
        branches.push(BranchInfo {
            name: name.to_string(),
            current: parts.get(1).copied().unwrap_or("") == "*",
            upstream: parts.get(2).copied().unwrap_or("").to_string(),
            date: parts.get(3).copied().unwrap_or("").to_string(),
        });
    }
    branches.sort_by_key(|branch| !branch.current);
    Ok(branches)
}

pub fn list_commits(
    repo_abs: &str,
    skip: usize,
    limit: usize,
) -> Result<(Vec<CommitInfo>, bool), String> {
    let res = git(
        repo_abs,
        &[
            "log",
            &format!("--skip={}", skip),
            &format!("-n{}", limit + 1),
            "--format=%H%x1f%h%x1f%s%x1f%an%x1f%ar",
        ],
        15_000,
    );
    if !res.ok {
        return Err(if !res.stderr.trim().is_empty() {
            res.stderr.trim().to_string()
        } else {
            "读取提交失败".to_string()
        });
    }
    let lines: Vec<&str> = res.stdout.lines().filter(|l| !l.is_empty()).collect();
    let has_more = lines.len() > limit;
    let mut commits = Vec::new();
    for line in lines.into_iter().take(limit) {
        let parts: Vec<&str> = line.split('\x1f').collect();
        let hash = parts.first().copied().unwrap_or("");
        if hash.is_empty() {
            continue;
        }
        let short = parts.get(1).copied().unwrap_or("");
        commits.push(CommitInfo {
            hash: hash.to_string(),
            short: if short.is_empty() {
                hash.chars().take(8).collect()
            } else {
                short.to_string()
            },
            subject: parts.get(2).copied().unwrap_or("").to_string(),
            author: parts.get(3).copied().unwrap_or("").to_string(),
            date: parts.get(4).copied().unwrap_or("").to_string(),
        });
    }
    Ok((commits, has_more))
}
