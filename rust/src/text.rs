use unicode_segmentation::UnicodeSegmentation;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

pub fn display_width(s: &str) -> usize {
    UnicodeWidthStr::width(s)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PathDisplay {
    Middle,
    Tail,
    Name,
    Head,
}

impl PathDisplay {
    pub const ALL: [Self; 4] = [Self::Middle, Self::Tail, Self::Name, Self::Head];

    pub fn key(self) -> &'static str {
        match self {
            Self::Middle => "middle",
            Self::Tail => "tail",
            Self::Name => "name",
            Self::Head => "head",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Middle => "保留首尾",
            Self::Tail => "保留末尾",
            Self::Name => "仅文件名",
            Self::Head => "保留开头",
        }
    }

    pub fn format(self, path: &str, width: usize) -> String {
        // Git 在各平台都用 / 分隔路径，反斜杠可以是文件名的一部分。
        let name = path.rsplit('/').next().unwrap_or(path);
        let text = if self == Self::Name { name } else { path };
        if width == 0 {
            return String::new();
        }
        if display_width(text) <= width {
            return text.to_owned();
        }
        let budget = width - 1;
        let head_limit = match self {
            Self::Head => budget,
            Self::Tail => 0,
            _ => {
                let first = text.graphemes(true).next().map_or(0, display_width);
                let name_width = display_width(name);
                let mut head = budget * 2 / 5;
                if name_width + first <= budget {
                    head = head.min(budget - name_width);
                }
                head.max(first).min(budget)
            }
        };
        let mut remaining = budget;
        let mut end = 0;
        for g in text.graphemes(true) {
            let w = display_width(g);
            if budget - remaining + w > head_limit {
                break;
            }
            remaining -= w;
            end += g.len();
        }
        let mut start = text.len();
        if self != Self::Head {
            for g in text[end..].graphemes(true).rev() {
                let w = display_width(g);
                if w > remaining {
                    break;
                }
                remaining -= w;
                start -= g.len();
            }
        }
        let (head, tail) = (&text[..end], &text[start..]);
        if self == Self::Middle {
            if let (Some(left), Some(right)) = (head.rfind('/'), tail.find('/')) {
                return format!("{}…{}", &head[..=left], &tail[right..]);
            }
        }
        format!("{head}…{tail}")
    }

    pub fn with_prefix(self, prefix: &str, path: &str, width: usize) -> String {
        let available = width.saturating_sub(display_width(prefix));
        format!("{prefix}{}", self.format(path, available))
    }
}

/// 输入光标按字符索引移动，窗口按终端列宽裁剪并为光标留一列。
pub fn input_window(line: &str, cursor: usize, width: usize) -> (&str, usize) {
    if width == 0 { return ("", 0); }
    let at = line.char_indices().nth(cursor).map_or(line.len(), |(i, _)| i);
    let mut start = at;
    let mut col = 0;
    for (i, ch) in line[..at].char_indices().rev() {
        let w = ch.width().unwrap_or(0);
        if col + w >= width { break; }
        col += w;
        start = i;
    }
    let mut end = at;
    let mut remaining = width - col;
    for ch in line[at..].chars() {
        let w = ch.width().unwrap_or(0);
        if w > remaining { break; }
        remaining -= w;
        end += ch.len_utf8();
    }
    (&line[start..end], col)
}

/// 按显示宽度截断，超宽时末尾加 `…`。
pub fn truncate(s: &str, max: usize) -> String {
    if max == 0 {
        return String::new();
    }
    if display_width(s) <= max {
        return s.to_string();
    }
    if max == 1 {
        return "…".to_string();
    }
    let limit = max - 1;
    let mut out = String::new();
    let mut w = 0;
    for ch in s.chars() {
        let cw = UnicodeWidthChar::width(ch).unwrap_or(0);
        if w + cw > limit {
            break;
        }
        out.push(ch);
        w += cw;
    }
    out.push('…');
    out
}

/// 截断并右侧补空格到 max 显示宽度（不超出 max）。
pub fn fit(s: &str, max: usize) -> String {
    let t = truncate(s, max);
    let w = display_width(&t);
    if w >= max {
        t
    } else {
        format!("{}{}", t, " ".repeat(max - w))
    }
}

/// 左侧补空格到 width。
pub fn pad_left(s: &str, width: usize) -> String {
    let w = display_width(s);
    if w >= width {
        s.to_string()
    } else {
        format!("{}{}", " ".repeat(width - w), s)
    }
}

/// 右侧补空格到 width。
pub fn pad_right(s: &str, width: usize) -> String {
    let w = display_width(s);
    if w >= width {
        s.to_string()
    } else {
        format!("{}{}", s, " ".repeat(width - w))
    }
}

/// 按显示宽度折行，保留段落换行。
pub fn wrap_text(s: &str, max: usize) -> Vec<String> {
    if max == 0 {
        return vec![String::new()];
    }
    let mut lines = Vec::new();
    for raw in s.split('\n') {
        if raw.is_empty() {
            lines.push(String::new());
            continue;
        }
        let mut cur = String::new();
        let mut cur_w = 0usize;
        for ch in raw.chars() {
            if ch == '\r' {
                continue;
            }
            if ch == '\t' {
                for _ in 0..4 {
                    if cur_w + 1 > max {
                        lines.push(std::mem::take(&mut cur));
                        cur_w = 0;
                    }
                    cur.push(' ');
                    cur_w += 1;
                }
                continue;
            }
            let cw = UnicodeWidthChar::width(ch).unwrap_or(0);
            if cur_w + cw > max {
                lines.push(std::mem::take(&mut cur));
                cur_w = 0;
            }
            cur.push(ch);
            cur_w += cw;
        }
        lines.push(cur);
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::{display_width, input_window, PathDisplay};

    #[test]
    fn file_paths_keep_the_filename_when_it_fits() {
        use PathDisplay::*;
        let path = "sdk/frameworks/base/services/PowerManagerService.java";
        assert_eq!(Middle.format(path, 28), "sdk…PowerManagerService.java");
        assert_eq!(Middle.format("sdk/frameworks/base/services/Main.java", 21), "sdk/…/Main.java");
        assert_eq!(Tail.format(path, 10), "…vice.java");
        assert_eq!(Name.format(path, 40), "PowerManagerService.java");
        assert_eq!(Head.format(path, 8), "sdk/fra…");
        assert_eq!(Name.format("src/longfilename.rs", 9), "lon…me.rs");
        assert_eq!(Middle.format("src/lib.rs", 10), "src/lib.rs");
    }

    #[test]
    fn path_modes_respect_columns_and_graphemes() {
        let path = "目录/中文/工具/👩‍💻e\u{301}.rs";
        for mode in PathDisplay::ALL {
            for width in 0..=display_width(path) {
                let shown = mode.format(path, width);
                assert!(display_width(&shown) <= width, "{mode:?}: {shown} ({width})");
                assert!(!shown.contains('👩') || shown.contains("👩‍💻"));
                assert!(!shown.contains('\u{301}') || shown.contains("e\u{301}"));
            }
        }
        assert_eq!(PathDisplay::Middle.format("中文/目录/组件.rs", 10), "中…组件.rs");
    }

    #[test]
    fn input_scroll_uses_columns() {
        assert_eq!(input_window("修改分支A", 5, 6), ("分支A", 5));
        assert_eq!(input_window("修改分支A", 3, 6), ("改分支", 4));
        assert_eq!(input_window("中文", 1, 1), ("", 0));
        assert_eq!(input_window("abc", 2, 0), ("", 0));
        assert_eq!(input_window("ab", 99, 2), ("b", 1));
    }
}
