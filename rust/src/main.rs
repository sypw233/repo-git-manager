mod acp;
mod actions;
mod app;
mod clipboard;
mod config;
mod diff;
mod discover;
mod display;
mod git;
mod refs;
mod render;
mod store;
mod text;
mod theme;
mod types;

use std::collections::HashSet;
use std::env;
use std::fs;
use std::io::{self, IsTerminal};
use std::path::{Path, PathBuf};
use crossterm::event::{DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture};
use crossterm::execute;
use crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};

use app::App;
use discover::DiscoverOptions;

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn expand_home(input: &str) -> String {
    if input == "~" {
        if let Ok(home) = env::var("HOME").or_else(|_| env::var("USERPROFILE")) {
            return home;
        }
    }
    if let Some(rest) = input.strip_prefix("~/") {
        if let Ok(home) = env::var("HOME").or_else(|_| env::var("USERPROFILE")) {
            return Path::new(&home).join(rest).to_string_lossy().into_owned();
        }
    }
    input.to_string()
}

fn help_text() -> String {
    format!(
        "repo-git-manager {} — TUI Git 仓库批量管理工具\n\n\
用法：\n  repo-git-manager [目录] [选项]\n  repo-git-manager --dir <目录> [选项]\n\n\
目录选择：\n  不传目录参数时直接使用当前工作目录；支持相对路径、绝对路径与 ~/ 开头路径。\n  也可通过环境变量 REPO_MANAGER_ROOT 指定默认目录（优先级低于命令行目录参数）。\n\n\
选项：\n  -d, --dir <目录>        指定要扫描的根目录（等价于位置参数）\n      --root <目录>       同 --dir\n  -i, --ignore <名称>     忽略扫描目录（可重复，如 --ignore build --ignore dist）\n  -p, --province <代码>   筛选 cmcc_XX 仓库，例如 -p sx（两位英文字母）\n  -h, --help              显示帮助\n  -v, --version           显示版本\n\n\
示例：\n  repo-git-manager\n  repo-git-manager /path/to/projects\n  repo-git-manager --dir ../projects --ignore node_modules\n",
        VERSION
    )
}

struct Cli {
    root: String,
    opts: DiscoverOptions,
    help: bool,
    version: bool,
}

fn parse_args(args: &[String]) -> Result<Cli, String> {
    let cwd = env::current_dir()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| ".".to_string());
    let mut root_arg: Option<String> = None;
    let mut help = false;
    let mut version = false;
    let mut ignore: HashSet<String> = HashSet::new();
    let mut province = None;
    let mut i = 0;
    while i < args.len() {
        let item = &args[i];
        if item == "-h" || item == "--help" {
            help = true;
        } else if item == "-v" || item == "--version" {
            version = true;
        } else if item == "-d" || item == "--dir" || item == "--root" {
            let value = args
                .get(i + 1)
                .ok_or_else(|| format!("参数 {} 缺少目录值", item))?
                .clone();
            if value.is_empty() {
                return Err(format!("参数 {} 缺少目录值", item));
            }
            root_arg = Some(value);
            i += 1;
        } else if let Some(v) = item.strip_prefix("--dir=") {
            if v.is_empty() {
                return Err("参数 --dir 缺少目录值".to_string());
            }
            root_arg = Some(v.to_string());
        } else if let Some(v) = item.strip_prefix("--root=") {
            if v.is_empty() {
                return Err("参数 --root 缺少目录值".to_string());
            }
            root_arg = Some(v.to_string());
        } else if item == "--ignore" || item == "-i" {
            let value = args
                .get(i + 1)
                .ok_or_else(|| format!("参数 {} 缺少目录值", item))?
                .clone();
            if !value.is_empty() {
                ignore.insert(value);
            }
            i += 1;
        } else if let Some(v) = item.strip_prefix("--ignore=") {
            if !v.is_empty() {
                ignore.insert(v.to_string());
            }
        } else if item == "-p" || item == "--province" || item.starts_with("--province=") {
            let code = match item.strip_prefix("--province=") {
                Some(value) => value,
                None => {
                    i += 1;
                    args.get(i).ok_or("缺少省份代码，例如 -p sx")?.as_str()
                }
            };
            if !discover::is_province_code(code) {
                return Err("省份代码须为两位英文字母，例如 sx".to_string());
            }
            province = Some(code.to_ascii_lowercase());
        } else if item == "--" {
            let rest: Vec<String> = args[i + 1..].to_vec();
            if !rest.is_empty() {
                if root_arg.is_some() {
                    return Err(format!("只能指定一个目录，多余参数：{}", rest.join(" ")));
                }
                root_arg = Some(rest[0].clone());
                if rest.len() > 1 {
                    return Err(format!(
                        "只能指定一个目录，多余参数：{}",
                        rest[1..].join(" ")
                    ));
                }
            }
            break;
        } else if item.starts_with('-') && item != "-" {
            return Err(format!("未知参数：{}", item));
        } else if root_arg.is_none() {
            root_arg = Some(item.clone());
        } else {
            return Err(format!("只能指定一个目录，多余参数：{}", item));
        }
        i += 1;
    }
    let raw_root = root_arg
        .or_else(|| env::var("REPO_MANAGER_ROOT").ok())
        .unwrap_or(cwd);
    let expanded = expand_home(&raw_root);
    let root_path = if Path::new(&expanded).is_absolute() {
        PathBuf::from(expanded)
    } else {
        env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(expanded)
    };
    let root = root_path.to_string_lossy().into_owned();
    Ok(Cli {
        root,
        opts: DiscoverOptions { ignore, province, ..Default::default() },
        help,
        version,
    })
}

fn validate_root(root: &str) -> Option<String> {
    let p = Path::new(root);
    if !p.exists() {
        return Some(format!("目录不存在：{}", root));
    }
    match fs::metadata(p) {
        Ok(meta) if meta.is_dir() => None,
        Ok(_) => Some(format!("不是目录：{}", root)),
        Err(e) => Some(format!("无法访问目录：{}（{}）", root, e)),
    }
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let cli = match parse_args(&args) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("错误：{}", e);
            eprintln!("使用 --help 查看用法");
            std::process::exit(1);
        }
    };
    if cli.help {
        print!("{}", help_text());
        return;
    }
    if cli.version {
        println!("{}", VERSION);
        return;
    }
    if let Some(err) = validate_root(&cli.root) {
        eprintln!("错误：{}", err);
        std::process::exit(1);
    }
    if !io::stdout().is_terminal() {
        eprintln!("错误：需要在交互式终端中运行");
        std::process::exit(1);
    }
    let root_abs = fs::canonicalize(&cli.root)
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| cli.root.clone());
    if let Err(e) = run(root_abs, cli.opts) {
        eprintln!("错误：{}", e);
        std::process::exit(1);
    }
}

fn run(root: String, opts: DiscoverOptions) -> io::Result<()> {
    crossterm::style::force_color_output(true);
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = restore_terminal();
        hook(info);
    }));
    enable_raw_mode()?;
    let result = run_tui(root, opts);
    result.and(restore_terminal())
}

fn restore_terminal() -> io::Result<()> {
    let raw = disable_raw_mode();
    raw.and(execute!(io::stdout(), DisableBracketedPaste, DisableMouseCapture, LeaveAlternateScreen, crossterm::cursor::Show))
}

fn run_tui(root: String, opts: DiscoverOptions) -> io::Result<()> {
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen, EnableMouseCapture, EnableBracketedPaste)?;
    let mut app = App::new(root, opts, config::Config::load());
    app.start_load(true);
    display::run(&mut app, &mut stdout)
}
