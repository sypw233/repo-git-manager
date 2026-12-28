use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};

use crate::git::read_repo_status;
use crate::types::{LoadProgress, RepoInfo};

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
}

impl DiscoverOptions {
    pub fn with_ignore(ignore: HashSet<String>) -> Self {
        DiscoverOptions {
            ignore,
            ..Default::default()
        }
    }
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
    found.sort();
    found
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
        let name = entry.file_name().to_string_lossy().into_owned();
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
        found.push(dir.to_string_lossy().into_owned());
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

pub fn load_repos(
    root_abs: &str,
    opts: &DiscoverOptions,
    concurrency: usize,
    on_progress: Option<&(dyn Fn(LoadProgress) + Sync)>,
) -> Vec<RepoInfo> {
    let paths = discover_repos(root_abs, opts);
    let total = paths.len();
    let done = AtomicUsize::new(0);
    let results: Mutex<Vec<Option<RepoInfo>>> = Mutex::new((0..total).map(|_| None).collect());
    let workers = concurrency.max(1).min(total.max(1));
    let next = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| loop {
                let idx = next.fetch_add(1, Ordering::SeqCst);
                if idx >= total {
                    break;
                }
                let info = read_repo_status(root_abs, &paths[idx]);
                results.lock().unwrap()[idx] = Some(info);
                let d = done.fetch_add(1, Ordering::SeqCst) + 1;
                if let Some(cb) = on_progress {
                    cb(LoadProgress { done: d, total });
                }
            });
        }
    });
    results
        .into_inner()
        .unwrap()
        .into_iter()
        .map(|x| x.expect("load_repos result missing"))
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
        if total == 0 {
            let _ = tx.send(LoadMessage::Done {
                repos: Vec::new(),
                elapsed_ms: 0,
            });
            return;
        }
        let results: Mutex<Vec<Option<RepoInfo>>> = Mutex::new((0..total).map(|_| None).collect());
        let next = AtomicUsize::new(0);
        let done = AtomicUsize::new(0);
        let workers = concurrency.max(1).min(total);
        let tx_ref = &tx;
        std::thread::scope(|scope| {
            for _ in 0..workers {
                scope.spawn(|| loop {
                    let idx = next.fetch_add(1, Ordering::SeqCst);
                    if idx >= total {
                        break;
                    }
                    let info = read_repo_status(&root_abs, &paths[idx]);
                    results.lock().unwrap()[idx] = Some(info);
                    let d = done.fetch_add(1, Ordering::SeqCst) + 1;
                    let _ = tx_ref.send(LoadMessage::Progress { done: d, total });
                });
            }
        });
        let repos = results
            .into_inner()
            .unwrap()
            .into_iter()
            .flatten()
            .collect();
        let _ = tx.send(LoadMessage::Done {
            repos,
            elapsed_ms: 0,
        });
    })
}

#[derive(Debug)]
pub enum LoadMessage {
    Discovered { total: usize },
    Progress { done: usize, total: usize },
    Done { repos: Vec<RepoInfo>, elapsed_ms: u64 },
}
