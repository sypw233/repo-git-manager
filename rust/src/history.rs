use crate::actions::{shell_quote_arg, validate_branch_name};
use crate::git::git;
use crate::types::{BatchResult, RepoInfo};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    Branch,
    Tag,
    Detach,
    Revert,
    CherryPick,
    Soft,
    Mixed,
    Hard,
}

impl Operation {
    pub fn label(self) -> &'static str {
        match self {
            Self::Branch => "新建分支",
            Self::Tag => "新建标签",
            Self::Detach => "检出此提交",
            Self::Revert => "撤销此提交",
            Self::CherryPick => "拣选此提交",
            Self::Soft => "重置 Soft",
            Self::Mixed => "重置 Mixed",
            Self::Hard => "重置 Hard",
        }
    }

    pub fn effect(self) -> &'static str {
        match self {
            Self::Branch => "创建本地分支，保持当前分支不变。",
            Self::Tag => "创建本地轻量标签，不推送。",
            Self::Detach => "切换到分离 HEAD。后续提交请先创建并切换分支。",
            Self::Revert => "反向应用此提交并生成新提交。冲突时需手动处理。",
            Self::CherryPick => "在当前分支重新应用此提交。冲突或空提交需手动处理。",
            Self::Soft => "移动分支，回退的改动保留在暂存区。",
            Self::Mixed => "移动分支并重置暂存区，工作区内容保留。",
            Self::Hard => "移动分支并覆盖暂存区和工作区。挡路的忽略文件也可能被删除。",
        }
    }

    pub fn needs_name(self) -> bool {
        matches!(self, Self::Branch | Self::Tag)
    }
}

#[derive(Clone, Debug)]
pub struct Plan {
    pub op: Operation,
    pub tip: String,
    pub hash: String,
    pub name: String,
}

impl Plan {
    fn args(&self) -> Vec<&str> {
        use Operation::*;
        let mut args = match self.op {
            Branch => vec!["branch", "--no-track", "--", &self.name],
            Tag => vec!["tag", "--no-sign", "--", &self.name],
            Detach => vec!["checkout", "--detach", "--no-overwrite-ignore"],
            Revert => vec!["revert", "--no-edit"],
            CherryPick => vec!["cherry-pick"],
            Soft => vec!["reset", "--soft"],
            Mixed => vec!["reset", "--mixed"],
            Hard => vec!["reset", "--hard"],
        };
        args.push(&self.hash);
        if matches!(self.op, Soft | Mixed | Hard) {
            args.push("--");
        }
        args
    }

    pub fn command(&self) -> String {
        let args = self
            .args()
            .into_iter()
            .map(shell_quote_arg)
            .collect::<Vec<_>>();
        format!("git {}", args.join(" "))
    }

    fn check(&self, repo: &RepoInfo) -> Result<(), String> {
        if !matches!(self.hash.len(), 40 | 64) || !self.hash.bytes().all(|c| c.is_ascii_hexdigit())
        {
            return Err("提交哈希无效".into());
        }
        if self.op.needs_name() {
            return validate_branch_name(&self.name).map_or(Ok(()), Err);
        }
        if repo.branch.is_empty() || repo.branch == "(detached)" {
            return Err("请先切换到本地分支".into());
        }
        let dir = git(&repo.abs_path, &["rev-parse", "--absolute-git-dir"], 5000);
        if !dir.ok || dir.stdout.trim_end().is_empty() {
            return Err("无法检查 Git 操作状态".into());
        }
        let dir = std::path::Path::new(dir.stdout.trim_end_matches(['\r', '\n']));
        for marker in [
            "MERGE_HEAD",
            "REVERT_HEAD",
            "CHERRY_PICK_HEAD",
            "rebase-apply",
            "rebase-merge",
            "sequencer",
            "BISECT_START",
            "index.lock",
        ] {
            if dir.join(marker).try_exists().unwrap_or(true) {
                return Err(format!("检测到未结束的 Git 操作（{marker}），请先处理"));
            }
        }
        let status = git(
            &repo.abs_path,
            &[
                "status",
                "--porcelain=v2",
                "-z",
                "--branch",
                "--no-ahead-behind",
                "--untracked-files=normal",
                "--ignore-submodules=none",
            ],
            15000,
        );
        if !status.ok {
            return Err(format!("无法检查工作区：{}", status.stderr.trim()));
        }
        let mut records = status.stdout.split('\0');
        if !records
            .clone()
            .any(|line| line.strip_prefix("# branch.oid ") == Some(&self.tip))
            || !records
                .clone()
                .any(|line| line.strip_prefix("# branch.head ") == Some(&repo.branch))
        {
            return Err("分支或 HEAD 已变化，请刷新仓库后重新打开历史".into());
        }
        if records.any(|line| !line.is_empty() && !line.starts_with("# ")) {
            return Err("工作区有改动或未跟踪文件，请先提交或贮藏".into());
        }
        Ok(())
    }

    pub fn run(&self, repo: &RepoInfo) -> BatchResult {
        let start = std::time::Instant::now();
        let mut result = BatchResult {
            repo_abs: repo.abs_path.clone(),
            repo_path: repo.path.clone(),
            ok: false,
            skipped: false,
            output: String::new(),
            duration_ms: 0,
        };
        if let Err(reason) = self.check(repo) {
            result.output = format!("未执行：{reason}");
        } else {
            let res = git(&repo.abs_path, &self.args(), 60000);
            result.ok = res.ok;
            result.output = format!(
                "{}\n{}\n{}",
                self.command(),
                res.stdout.trim(),
                res.stderr.trim()
            )
            .trim_end()
            .to_string();
            if res.timed_out {
                result.output.push_str("\n操作超时，请检查仓库状态");
            }
        }
        result.duration_ms = start.elapsed().as_millis();
        result
    }
}
