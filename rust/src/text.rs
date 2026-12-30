use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

pub fn display_width(s: &str) -> usize {
    UnicodeWidthStr::width(s)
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
    use super::input_window;

    #[test]
    fn input_scroll_uses_columns() {
        assert_eq!(input_window("修改分支A", 5, 6), ("分支A", 5));
        assert_eq!(input_window("修改分支A", 3, 6), ("改分支", 4));
        assert_eq!(input_window("中文", 1, 1), ("", 0));
        assert_eq!(input_window("abc", 2, 0), ("", 0));
        assert_eq!(input_window("ab", 99, 2), ("b", 1));
    }
}
