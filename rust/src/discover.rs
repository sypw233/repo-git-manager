use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, Mutex};

use wildmatch::WildMatch;

use crate::config::RuleTemplate;
use crate::git::read_repo_status;
use crate::types::RepoInfo;

pub const SKIP_DIRS: &[&str] = &[
    ".repo",
    "node_modules",
    "out",
    ".git",
    ".sisyphus",
    ".agents",
    ".codex",
    ".qoder",
    "ccache",
    ".gradle",
    ".idea",
    "__pycache__",
];

#[derive(Debug, Clone, Default)]
pub struct DiscoverOptions {
    pub max_depth: usize,
    pub nested_depth: usize,
    pub follow_symlinks: bool,
    pub ignore: HashSet<String>,
    pub rule: Option<RepoRule>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RepoRule {
    pub pattern: WildMatch,
    pub keep: WildMatch,
    pub template: Option<(String, String)>,
}

impl RepoRule {
    pub fn new(pattern: &str, keep: &str) -> Result<Self, String> {
        if pattern.trim().is_empty() || keep.trim().is_empty() {
            return Err("请同时填写匹配规则和保留规则".into());
        }
        Ok(Self {
            pattern: WildMatch::new_case_insensitive(pattern.trim()),
            keep: WildMatch::new_case_insensitive(keep.trim()),
            template: None,
        })
    }

    pub fn from_template(template: &RuleTemplate, value: &str) -> Result<Self, String> {
        let value = value.trim();
        if value.is_empty() {
            return Err("请输入模板参数".into());
        }
        let mut rule = Self::new(
            &template.pattern.replace("{value}", value),
            &template.keep.replace("{value}", value),
        )?;
        rule.template = Some((template.name.clone(), value.into()));
        Ok(rule)
    }

    fn allows(&self, path: &Path) -> bool {
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            return true;
        };
        !self.pattern.matches(name) || self.keep.matches(name)
    }
}

impl DiscoverOptions {
    pub fn max_depth(&self) -> usize {
        if self.max_depth == 0 {
            12
        } else {
            self.max_depth
        }
    }
    pub fn nested_depth(&self) -> usize {
        if self.nested_depth == 0 {
            2
        } else {
            self.nested_depth
        }
    }
}

fn is_valid_git_marker(dir: &Path) -> bool {
    let marker = dir.join(".git");
    match fs::symlink_metadata(&marker) {
        Ok(meta) => {
            if meta.is_file() {
                true
            } else if meta.is_dir() {
                marker.join("HEAD").exists()
            } else {
                // 可能是指向目录/文件的符号链接
                match fs::metadata(&marker) {
                    Ok(m) if m.is_file() => true,
                    Ok(m) if m.is_dir() => marker.join("HEAD").exists(),
                    _ => false,
                }
            }
        }
        Err(_) => false,
    }
}

pub fn discover_repos(root_abs: &str, opts: &DiscoverOptions) -> Vec<String> {
    let max_depth = opts.max_depth();
    let nested_depth = opts.nested_depth();
    let follow_symlinks = if opts.max_depth == 0 && opts.nested_depth == 0 {
        true
    } else {
        opts.follow_symlinks
    };
    let mut found = Vec::new();
    let mut visited: HashSet<PathBuf> = HashSet::new();
    walk(
        Path::new(root_abs),
        0,
        max_depth,
        nested_depth,
        follow_symlinks,
        &opts.ignore,
        &mut found,
        &mut visited,
    );
    if let Some(rule) = &opts.rule {
        found.retain(|path| rule.allows(Path::new(path)));
    }
    found.sort();
    found
}

#[test]
fn rules_only_restrict_matching_repository_names() {
    let rule = RepoRule::new("sdk_??", "sdk_en").unwrap();
    for path in ["a/sdk_en", "SDK_EN", "sdk_common", "sdk_fr/other", "other_fr"] {
        assert!(rule.allows(Path::new(path)), "{path}");
    }
    assert!(!rule.allows(Path::new("a/sdk_fr")));
    assert!(!rule.allows(Path::new("sdk_中文")));
    let rule = RepoRule::new("platform_*", "platform_linux*").unwrap();
    assert!(rule.allows(Path::new("platform_linux")));
    assert!(rule.allows(Path::new("platform_linux_arm")));
    assert!(!rule.allows(Path::new("platform_mac")));
}

#[allow(clippy::too_many_arguments)]
fn walk(
    dir: &Path,
    depth: usize,
    limit: usize,
    nested_depth: usize,
    follow_symlinks: bool,
    ignore: &HashSet<String>,
    found: &mut Vec<String>,
    visited: &mut HashSet<PathBuf>,
) {
    if depth > limit {
        return;
    }
    let real = match fs::canonicalize(dir) {
        Ok(p) => p,
        Err(_) => return,
    };
    if !visited.insert(real) {
        return;
    }
    let entries = match fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(_) => return,
    };
    let mut dirs: Vec<PathBuf> = Vec::new();
    let mut symlinks: Vec<PathBuf> = Vec::new();
    let mut has_git = false;
    for entry in entries.flatten() {
        let Ok(name) = entry.file_name().into_string() else { continue };
        let ft = match entry.file_type() {
            Ok(ft) => ft,
            Err(_) => continue,
        };
        if name == ".git" {
            has_git = true;
            continue;
        }
        if SKIP_DIRS.contains(&name.as_str()) || ignore.contains(&name) {
            continue;
        }
        let full = entry.path();
        if ft.is_dir() {
            dirs.push(full);
        } else if ft.is_symlink() && follow_symlinks {
            symlinks.push(full);
        }
    }
    let mut limit = limit;
    if has_git && is_valid_git_marker(dir) {
        let Some(path) = dir.to_str() else { return };
        found.push(path.to_owned());
        limit = limit.min(depth + nested_depth);
    }
    for d in dirs {
        walk(
            &d,
            depth + 1,
            limit,
            nested_depth,
            follow_symlinks,
            ignore,
            found,
            visited,
        );
    }
    for s in symlinks {
        if let Ok(meta) = fs::metadata(&s) {
            if meta.is_dir() {
                walk(
                    &s,
                    depth + 1,
                    limit,
                    nested_depth,
                    follow_symlinks,
                    ignore,
                    found,
                    visited,
                );
            }
        }
    }
}

/// 使用简单线程池并行映射，保持输入顺序。
pub fn map_pool<T, R, F>(items: &[T], concurrency: usize, f: F) -> Vec<R>
where
    T: Sync,
    R: Send,
    F: Fn(&T, usize) -> R + Sync,
{
    if items.is_empty() {
        return Vec::new();
    }
    let n = items.len();
    let workers = concurrency.max(1).min(n);
    let results: Mutex<Vec<Option<R>>> = Mutex::new((0..n).map(|_| None).collect());
    let next = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| loop {
                let idx = next.fetch_add(1, Ordering::SeqCst);
                if idx >= n {
                    break;
                }
                let r = f(&items[idx], idx);
                results.lock().unwrap()[idx] = Some(r);
            });
        }
    });
    results
        .into_inner()
        .unwrap()
        .into_iter()
        .map(|x| x.expect("map_pool result missing"))
        .collect()
}

/// 后台异步加载版本：每完成一个仓库发送一次进度，全部完成后发送结果。
pub fn spawn_load_repos(
    root_abs: String,
    opts: DiscoverOptions,
    concurrency: usize,
    tx: mpsc::Sender<LoadMessage>,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let paths = discover_repos(&root_abs, &opts);
        let total = paths.len();
        let _ = tx.send(LoadMessage::Discovered { total });
        let done = AtomicUsize::new(0);
        let repos = map_pool(&paths, concurrency, |path, _| {
            let info = read_repo_status(&root_abs, path);
            let done = done.fetch_add(1, Ordering::Relaxed) + 1;
            let _ = tx.send(LoadMessage::Progress { done, total });
            info
        });
        let _ = tx.send(LoadMessage::Done { repos });
    })
}

#[derive(Debug)]
pub enum LoadMessage {
    Discovered { total: usize },
    Progress { done: usize, total: usize },
    Done { repos: Vec<RepoInfo> },
}
