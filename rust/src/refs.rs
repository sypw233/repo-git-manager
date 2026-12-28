use crate::git::git;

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

pub fn list_branches(repo_abs: &str) -> Result<Vec<BranchInfo>, String> {
    let res = git(
        repo_abs,
        &[
            "for-each-ref",
            "--sort=-committerdate",
            "--format=%(refname:short)%09%(HEAD)%09%(upstream:short)%09%(committerdate:relative)",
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
    branches.sort_by(|a, b| b.current.cmp(&a.current));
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
