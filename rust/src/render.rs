use ratatui::layout::{Alignment, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Paragraph};
use ratatui::Frame;

use crate::actions::{actions, find_action, unavailable_reason};
use crate::app::sel_cols_from;
use crate::app::{
    help_content, App, ContextTarget, HelpLineKind, HitId, HitRegion, MenuKind, Mode, PickerKind,
    ScrollArea, SettingField,
};
use crate::store::RepoStore;
use crate::text::{display_width, fit, pad_left, pad_right, truncate, wrap_text};
use crate::theme;
use crate::types::{ActionId, ChangedFile, DiffLineKind, ListRow, RepoInfo};

fn style_fg(fg: Color) -> Style {
    Style::default().fg(fg)
}

fn sp(s: impl Into<String>, fg: Color) -> Span<'static> {
    Span::styled(s.into(), Style::default().fg(fg))
}

fn sp_bold(s: impl Into<String>, fg: Color) -> Span<'static> {
    Span::styled(
        s.into(),
        Style::default().fg(fg).add_modifier(Modifier::BOLD),
    )
}

fn sp_bg(s: impl Into<String>, fg: Color, bg: Color) -> Span<'static> {
    Span::styled(s.into(), Style::default().fg(fg).bg(bg))
}

fn block(title: &str, border: Color, bg: Color, border_type: BorderType) -> Block<'static> {
    Block::default()
        .borders(Borders::ALL)
        .border_type(border_type)
        .border_style(Style::default().fg(border))
        .style(Style::default().bg(bg).fg(theme::TEXT))
        .title(Span::styled(
            format!(" {} ", title),
            Style::default().fg(border).add_modifier(Modifier::BOLD),
        ))
}

impl App {
    pub fn render(&mut self, frame: &mut Frame) {
        self.hit_regions.clear();
        self.toolbar_buttons.clear();
        self.input_cursor_pos = None;
        if self.mode != Mode::List {
            self.clear_detail_selection();
        }
        let area = frame.area();
        self.term_size = (area.width, area.height);
        let width = area.width.max(10);
        let height = area.height;
        frame.render_widget(
            Block::default().style(Style::default().bg(theme::BG).fg(theme::TEXT)),
            area,
        );

        let header_rect = Rect::new(0, 0, width, 1);
        self.draw_header(frame, header_rect);

        let toolbar_h = if self.mode == Mode::List { 1 } else { 0 };
        let mut y = 1u16;
        if toolbar_h > 0 && height > 2 {
            let rect = Rect::new(0, y, width, 1);
            self.draw_toolbar(frame, rect);
            y += 1;
        }

        let footer_h = 2u16.min(height.saturating_sub(y));
        let input_h = if self.input.is_some() { 3u16 } else { 0 };
        let reserved_bottom = footer_h.saturating_add(input_h);
        let body_h = height.saturating_sub(y).saturating_sub(reserved_bottom);
        let body_rect = Rect::new(0, y, width, body_h);

        match self.mode {
            Mode::List => self.draw_list_body(frame, body_rect),
            Mode::Batch => self.draw_batch(frame, body_rect),
            Mode::Diff => self.draw_diff(frame, body_rect),
            Mode::Help => self.draw_help(frame, body_rect),
            Mode::Result => self.draw_result(frame, body_rect),
            Mode::Confirm => self.draw_confirm(frame, body_rect),
            Mode::Picker => {
                self.draw_list_body(frame, body_rect);
            }
            Mode::Commit => self.draw_commit(frame, body_rect),
            Mode::Settings => self.draw_settings(frame, body_rect),
        }

        // 输入框区域
        if self.input.is_some() && input_h > 0 {
            let input_rect = Rect::new(0, y + body_h, width, input_h);
            self.draw_input(frame, input_rect);
        }

        let footer_y = height.saturating_sub(footer_h);
        if footer_h > 0 {
            let footer_rect = Rect::new(0, footer_y, width, footer_h);
            self.draw_footer(frame, footer_rect);
        }

        if self.picker.is_some() {
            self.draw_picker(frame, area);
        }
        if self.menu.is_some() {
            self.draw_menu(frame, area);
        }
        self.draw_toast(frame, area);

        if let Some((x, y)) = self.input_cursor_pos {
            frame.set_cursor_position((x, y));
        }
        self.maybe_load_cursor_remote();
    }

    fn draw_header(&mut self, frame: &mut Frame, rect: Rect) {
        let width = rect.width as usize;
        let stats = self.store.stats(
            self.rows
                .iter()
                .filter(|r| matches!(r, ListRow::Repo { .. }))
                .count(),
        );
        let mut full = format!(
            " repo-git-manager│ {}│ {} 仓库 · {} 有改动",
            self.store.root, stats.total, stats.dirty
        );
        let mut compact = format!(
            "{}│ {}仓·{}改",
            self.store
                .root
                .trim_end_matches('/')
                .rsplit('/')
                .next()
                .unwrap_or(&self.store.root),
            stats.total,
            stats.dirty
        );
        if self.store.dirty_only {
            full.push_str("│ 仅改动");
            compact.push_str("│ 仅改动");
        }
        if let Some(dir) = &self.store.dir_scope {
            full.push_str(&format!("│ 仅看 {}", dir));
            compact.push_str(&format!("│ 目{}", dir));
        }
        if self.store.has_filter() {
            full.push_str(&format!(
                "│ 过滤 \"{}\" 显示 {}",
                self.store.filter, stats.shown
            ));
            compact.push_str(&format!("│ 滤\"{}\" {}", self.store.filter, stats.shown));
        }
        if stats.selected > 0 {
            full.push_str(&format!("│ 已选 {}", stats.selected));
            compact.push_str(&format!("│ 选{}", stats.selected));
        }
        if self.scanning {
            let total = if self.load_total > 0 {
                self.load_total.to_string()
            } else {
                "?".to_string()
            };
            full.push_str(&format!("│ 扫描 {}/{}", self.load_done, total));
            compact.push_str(&format!("│ 扫 {}/{}", self.load_done, total));
        }
        let text = if display_width(&full) <= width {
            full
        } else if display_width(&compact) <= width {
            compact
        } else {
            truncate(&compact, width)
        };
        let line = Line::from(vec![Span::styled(
            fit(&text, width),
            Style::default().fg(theme::TEXT),
        )]);
        frame.render_widget(
            Paragraph::new(line).style(Style::default().bg(theme::PANEL_ALT)),
            rect,
        );
    }

    fn current_hint(&self, width: usize) -> String {
        let (full, short): (&str, &str) = if self.menu.is_some() {
            if self.menu.as_ref().map(|m| m.kind == MenuKind::Context).unwrap_or(false) {
                (
                    " ↑↓ 选择 · Enter 执行 · Esc 关闭（禁用项灰显原因，鼠标点击/滚轮可用）",
                    " ↑↓ Enter Esc",
                )
            } else {
                (" ↑↓ 选择 · Enter 确认 · 数字键直选 · Esc 关闭（也可鼠标点击）", " ↑↓ Enter 数字 Esc")
            }
        } else if self.picker.is_some() {
            (
                " ↑↓ 选择 · Enter 确认 · r 刷新 · i 手动输入 · Esc 取消（可点击按钮/滚轮）",
                " ↑↓ Enter r i Esc",
            )
        } else if self.input.is_some() {
            match self.input.as_ref().map(|i| &i.purpose) {
                Some(crate::app::InputPurpose::Filter) => (
                    " 多词 AND · -词排除 · @dirty/@behind/@selected 等  Enter 确认  Esc 清除 · 可点击右侧按钮",
                    " Enter 确认 Esc 清除",
                ),
                Some(crate::app::InputPurpose::OpenRoot) => (
                    " 输入目录路径（相对当前根目录，支持 ~/）· Tab 补全 · Ctrl+U 清空 · Enter 打开 · Esc 取消",
                    " Tab 补全 Enter 打开 Esc 取消",
                ),
                _ => (" Enter 确认   Esc 取消 · 可点击右侧按钮", " Enter 确认 Esc 取消"),
            }
        } else if self.busy {
            (" 执行中…  Ctrl+C 退出", " 执行中…")
        } else {
            match self.mode {
                Mode::List => (
                    " ↑↓ 移动 · Space 勾选 · 右键/m 菜单 · 点击变更文件看 Diff · ? 帮助",
                    " ↑↓ 移动 Space 勾选 ? 帮助",
                ),
                Mode::Batch => (" 点击操作项或按快捷键执行  Esc 返回列表", " 点击/快捷键 Esc 返回"),
                Mode::Result => (
                    " ↑↓/滚轮 滚动  PgUp/PgDn 翻页  g/G 顶部/底部  Esc 或点击按钮返回",
                    " ↑↓ 滚动 PgUp/PgDn Esc 返回",
                ),
                Mode::Confirm => (" 点击按钮 或 y 确认 · n/Esc 取消", " y 确认 n/Esc 取消"),
                Mode::Diff => (
                    " ↑↓/jk 切换文件  PgUp/PgDn 滚动 diff  g/G 顶/底  右键/m 文件菜单  滚轮/点击/工具栏  Esc/d 返回",
                    " ↑↓ 文件 PgUp/PgDn 滚动 Esc 返回",
                ),
                Mode::Help => (
                    " ↑↓/PgUp/PgDn 滚动帮助  Esc / ? / q 关闭 · 可点击顶部按钮",
                    " ↑↓ 滚动 Esc 关闭",
                ),
                Mode::Picker => (" ↑↓ 选择 · Enter 确认 · Esc 取消", " ↑↓ Enter Esc"),
                Mode::Commit => (
                    " 输入提交信息 · Ctrl+G AI 生成 · Ctrl+S 提交 · Esc 取消 · 点击复选框选择文件",
                    " Ctrl+G AI Ctrl+S 提交 Esc 取消",
                ),
                Mode::Settings => (
                    " ↑↓ 选择设置项 · Enter 编辑/切换 · r 刷新模型 · Esc 关闭 · 支持鼠标点击/滚轮",
                    " ↑↓ Enter 编辑 Esc 关闭",
                ),
            }
        };
        if display_width(full) <= width {
            full.to_string()
        } else {
            short.to_string()
        }
    }

    fn draw_footer(&mut self, frame: &mut Frame, rect: Rect) {
        let width = rect.width as usize;
        let max = width.saturating_sub(2);
        let status = truncate(&self.status.0, max);
        let status_color = self.status.1;
        let hint = self.current_hint(max);
        let hint = truncate(&hint, max);
        let lines = vec![
            Line::from(vec![
                sp(" ", theme::MUTED),
                sp(status, status_color),
            ]),
            Line::from(vec![sp(" ", theme::MUTED), sp(hint, theme::DIM)]),
        ];
        frame.render_widget(
            Paragraph::new(lines).style(Style::default().bg(theme::PANEL_ALT)),
            rect,
        );
    }

    /// 通用响应式按钮栏：返回 (可见按钮 (key,label,danger,x,width), more_x, 隐藏按钮)
    fn layout_buttons(
        labels: &[(String, String, bool)],
        pin: Option<(String, String, bool)>,
        avail: usize,
    ) -> (Vec<(String, String, bool, u16, u16)>, Option<u16>, Vec<(String, String)>) {
        let more_label = "更多 ▾";
        let more_w = display_width(more_label) + 2;
        let pin_w = pin
            .as_ref()
            .map(|(_, l, _)| display_width(l) + 2)
            .unwrap_or(0);
        let pin_reserve = if pin.is_some() { pin_w + 1 } else { 0 };
        let widths: Vec<usize> = labels.iter().map(|(_, l, _)| display_width(l) + 2).collect();
        let total: usize = widths.iter().sum::<usize>()
            + labels.len().saturating_sub(1)
            + pin_reserve;
        if total <= avail {
            let mut out = Vec::new();
            let mut x = 0usize;
            for (i, (key, label, danger)) in labels.iter().enumerate() {
                let w = widths[i];
                out.push((key.clone(), label.clone(), *danger, x as u16, w as u16));
                x += w + 1;
            }
            return (out, None, Vec::new());
        }
        let mut out = Vec::new();
        let mut hidden = Vec::new();
        let mut x = 0usize;
        let mut used = 0usize;
        for (i, (key, label, danger)) in labels.iter().enumerate() {
            let w = widths[i];
            let need = used + if used > 0 { 1 } else { 0 } + w + 1 + more_w + pin_reserve;
            if need <= avail {
                let bx = x;
                out.push((key.clone(), label.clone(), *danger, bx as u16, w as u16));
                x += w + 1;
                used = x.saturating_sub(1);
            } else {
                hidden.push((key.clone(), label.clone()));
            }
        }
        let more_x = if hidden.is_empty() { None } else { Some(x as u16) };
        (out, more_x, hidden)
    }

    fn draw_button(
        &self,
        frame: &mut Frame,
        x: u16,
        y: u16,
        w: u16,
        label: &str,
        active: bool,
        danger: bool,
        hovered: bool,
    ) {
        let (fg, bg) = if active {
            if hovered {
                (theme::ACTIVE_TEXT, theme::HOVER_ACCENT_BG)
            } else {
                (theme::ACTIVE_TEXT, theme::ACCENT)
            }
        } else if danger {
            if hovered {
                (theme::BRIGHT, theme::HOVER_DANGER_BG)
            } else {
                (theme::BRIGHT, theme::DANGER_BG)
            }
        } else if hovered {
            (theme::BRIGHT, theme::HOVER_BUTTON_BG)
        } else {
            (theme::TEXT, theme::BUTTON_BG)
        };
        let text = format!(" {} ", label);
        let text = fit(&text, w as usize);
        frame.render_widget(
            Paragraph::new(Line::from(vec![Span::styled(
                text,
                Style::default().fg(fg).bg(bg),
            )]))
            .style(Style::default().bg(bg)),
            Rect::new(x, y, w, 1),
        );
    }

    fn draw_toolbar(&mut self, frame: &mut Frame, rect: Rect) {
        let width = rect.width as usize;
        frame.render_widget(
            Paragraph::new("").style(Style::default().bg(theme::PANEL_ALT)),
            rect,
        );
        let avail = width.saturating_sub(2);
        let list = self.toolbar_buttons_list();
        let labels: Vec<(String, String, bool)> = list
            .iter()
            .map(|(k, l, _, _)| (k.clone(), l.clone(), false))
            .collect();
        let pin = ("quit".to_string(), "退出 q".to_string(), true);
        let (visible, more_x, hidden) = Self::layout_buttons(&labels, Some(pin.clone()), avail);
        let base_x = rect.x + 1;
        let y = rect.y;
        for (key, label, danger, bx, w) in &visible {
            let active = list
                .iter()
                .find(|(k, _, _, _)| k == key)
                .map(|(_, _, a, _)| *a)
                .unwrap_or(false);
            let hovered = matches!(&self.hover, Some(HitId::Toolbar(k)) if k == key);
            let x = base_x + *bx;
            self.draw_button(frame, x, y, *w, label, active, *danger, hovered);
            if key == "sort" {
                self.sort_button_x = x;
            }
            self.hit_regions.push(HitRegion {
                rect: Rect::new(x, y, *w, 1),
                id: HitId::Toolbar(key.clone()),
            });
            self.toolbar_buttons.push((key.clone(), label.clone(), Rect::new(x, y, *w, 1)));
        }
        if let Some(mx) = more_x {
            let x = base_x + mx;
            let w = (display_width("更多 ▾") + 2) as u16;
            let hovered = matches!(&self.hover, Some(HitId::Toolbar(k)) if k == "more");
            self.draw_button(frame, x, y, w, "更多 ▾", false, false, hovered);
            self.more_button_x = x;
            self.hit_regions.push(HitRegion {
                rect: Rect::new(x, y, w, 1),
                id: HitId::Toolbar("more".to_string()),
            });
        }
        let pin_w = display_width(&pin.1) + 2;
        let px = base_x + avail.saturating_sub(pin_w) as u16;
        let hovered = matches!(&self.hover, Some(HitId::Toolbar(k)) if k == "quit");
        self.draw_button(frame, px, y, pin_w as u16, &pin.1, false, true, hovered);
        self.hit_regions.push(HitRegion {
            rect: Rect::new(px, y, pin_w as u16, 1),
            id: HitId::Toolbar("quit".to_string()),
        });
        self.toolbar_hidden = hidden;
        self.toolbar_hidden_prefix = "toolbar".to_string();
    }

    fn draw_scrollbar(
        &mut self,
        frame: &mut Frame,
        track: Rect,
        total: usize,
        view: usize,
        offset: usize,
        area: ScrollArea,
        bg: Color,
    ) {
        if track.height == 0 || track.width == 0 {
            return;
        }
        self.hit_regions.push(HitRegion {
            rect: track,
            id: HitId::ScrollBar(area),
        });
        if total <= view || view == 0 {
            return;
        }
        let h = track.height as usize;
        let thumb_h = ((h * view) / total).max(1).min(h);
        let max_off = total.saturating_sub(view);
        let thumb_pos = if max_off == 0 {
            0
        } else {
            (offset.min(max_off) * (h - thumb_h)) / max_off
        };
        let x = track.x + track.width - 1;
        for i in 0..h {
            let sym = if i >= thumb_pos && i < thumb_pos + thumb_h {
                "█"
            } else {
                "│"
            };
            let fg = if i >= thumb_pos && i < thumb_pos + thumb_h {
                theme::ACCENT
            } else {
                theme::BORDER
            };
            frame.buffer_mut().set_string(
                x,
                track.y + i as u16,
                sym,
                Style::default().fg(fg).bg(bg),
            );
        }
    }

    fn draw_list_body(&mut self, frame: &mut Frame, rect: Rect) {
        if rect.height < 3 {
            return;
        }
        let width = rect.width.max(40) as usize;
        let stacked = width < 108;
        let (list_rect, detail_rect) = if stacked {
            let list_h = ((rect.height as usize * 55) / 100).max(3) as u16;
            let list_h = list_h.min(rect.height.saturating_sub(3)).max(1);
            (
                Rect::new(rect.x, rect.y, rect.width, list_h),
                Rect::new(
                    rect.x,
                    rect.y + list_h,
                    rect.width,
                    rect.height.saturating_sub(list_h),
                ),
            )
        } else {
            let list_w = ((width * 58) / 100).max(24) as u16;
            let list_w = list_w.min(rect.width.saturating_sub(10));
            (
                Rect::new(rect.x, rect.y, list_w, rect.height),
                Rect::new(
                    rect.x + list_w,
                    rect.y,
                    rect.width.saturating_sub(list_w),
                    rect.height,
                ),
            )
        };
        self.draw_list(frame, list_rect);
        self.draw_detail(frame, detail_rect);
    }

    fn list_title(&self) -> String {
        let shown = self
            .rows
            .iter()
            .filter(|r| matches!(r, ListRow::Repo { .. }))
            .count();
        let stats = self.store.stats(shown);
        let mut title = format!("仓库 {}", shown);
        if self.store.filter_active() {
            title.push_str(&format!(" / {}", stats.total));
        }
        title.push_str(&format!(" · 排序 {}", self.store.sort.label()));
        if self.store.dirty_only {
            title.push_str(" · 仅改动");
        }
        if let Some(dir) = &self.store.dir_scope {
            title.push_str(&format!(" · 仅看 {}", dir));
        }
        let collapsed = self.store.collapsed_count();
        if collapsed > 0 {
            title.push_str(&format!(" · 折叠 {}", collapsed));
        }
        if stats.selected > 0 {
            title.push_str(&format!(" · 已选 {}", stats.selected));
        }
        title
    }

    fn draw_list(&mut self, frame: &mut Frame, rect: Rect) {
        let title = self.list_title();
        let blk = block(&title, theme::BORDER, theme::PANEL, BorderType::Plain);
        let inner = blk.inner(rect);
        frame.render_widget(blk, rect);
        let new_h = inner.height as usize;
        let resized = new_h != self.list_view_h;
        self.list_view_h = new_h;
        if resized {
            self.ensure_cursor_visible();
        }
        let scrollable = self.rows.len() > inner.height as usize;
        let row_w = inner.width.saturating_sub(if scrollable { 1 } else { 0 }) as usize;
        let max_scroll = self.rows.len().saturating_sub(inner.height as usize);
        self.list_max_scroll = max_scroll;
        if self.list_scroll > max_scroll {
            self.list_scroll = max_scroll;
        }
        let hover_idx = match &self.hover {
            Some(HitId::ListRow(i)) | Some(HitId::ListSel(i)) | Some(HitId::ListFold(i)) => Some(*i),
            _ => None,
        };
        for vis in 0..inner.height as usize {
            let idx = self.list_scroll + vis;
            let Some(row) = self.rows.get(idx) else { break };
            let y = inner.y + vis as u16;
            let is_cursor = idx == self.cursor;
            let is_hover = hover_idx == Some(idx);
            let row_bg = if is_cursor {
                theme::CURSOR_BG
            } else if is_hover {
                theme::HOVER_BG
            } else {
                theme::PANEL
            };
            let mut spans: Vec<Span> = Vec::new();
            match row {
                ListRow::Dir {
                    label,
                    depth,
                    collapsed,
                    repos,
                    dir,
                    ..
                } => {
                    let selected_count = repos
                        .iter()
                        .filter(|r| self.store.selection.contains(&r.abs_path))
                        .count();
                    let all_selected = !repos.is_empty() && selected_count == repos.len();
                    let some_selected = selected_count > 0 && !all_selected;
                    let marker = if all_selected {
                        "[✓] "
                    } else if some_selected {
                        "[-] "
                    } else {
                        "[ ] "
                    };
                    let checkbox_hover = matches!(&self.hover, Some(HitId::ListSel(i)) if *i == idx);
                    let marker_color = if checkbox_hover {
                        theme::BRIGHT
                    } else if all_selected {
                        theme::ACCENT
                    } else if some_selected {
                        theme::YELLOW
                    } else {
                        theme::DIM
                    };
                    spans.push(sp_bg(marker, marker_color, row_bg));
                    let indent = "  ".repeat(*depth);
                    spans.push(sp_bg(indent.clone(), theme::DIM, row_bg));
                    let fold_hover = matches!(&self.hover, Some(HitId::ListFold(i)) if *i == idx);
                    let arrow = if *collapsed { "▸" } else { "▾" };
                    let arrow_color = if fold_hover {
                        theme::BRIGHT
                    } else if *collapsed {
                        theme::YELLOW
                    } else {
                        theme::ACCENT
                    };
                    spans.push(sp_bg(format!("{} ", arrow), arrow_color, row_bg));
                    let dirty = repos.iter().filter(|r| r.is_dirty_or_error()).count();
                    let mut text = format!("{}  ({})", label, repos.len());
                    if dirty > 0 {
                        text.push_str(&format!("  ●{}", dirty));
                    }
                    if selected_count > 0 {
                        text.push_str(&format!("  ✓{}", selected_count));
                    }
                    let _ = dir;
                    let avail = row_w.saturating_sub(4 + indent.len() + 2);
                    let text = truncate(&text, avail.max(1));
                    let fg = if is_cursor || is_hover {
                        theme::BRIGHT
                    } else {
                        theme::GROUP_FG
                    };
                    spans.push(sp_bg(pad_right(&text, avail.max(1)), fg, row_bg));
                }
                ListRow::Repo { repo, depth, .. } => {
                    let selected = self.store.selection.contains(&repo.abs_path);
                    let marker = if selected { "[✓] " } else { "[ ] " };
                    let checkbox_hover = matches!(&self.hover, Some(HitId::ListSel(i)) if *i == idx);
                    let marker_color = if checkbox_hover {
                        theme::BRIGHT
                    } else if selected {
                        theme::ACCENT
                    } else {
                        theme::DIM
                    };
                    spans.push(sp_bg(marker, marker_color, row_bg));
                    let indent = "  ".repeat(*depth);
                    spans.push(sp_bg(indent.clone(), theme::DIM, row_bg));
                    let (dot, dot_color) = if repo.error.is_some() {
                        ("✕ ", theme::RED)
                    } else if repo.dirty {
                        ("● ", theme::YELLOW)
                    } else {
                        ("○ ", theme::DIM)
                    };
                    spans.push(sp_bg(dot, dot_color, row_bg));
                    let compact = row_w < 52;
                    let indent_w = indent.len();
                    let branch_w = if compact { 0 } else { 14 };
                    let sync_w = if compact { 0 } else { 9 };
                    let path_w = row_w
                        .saturating_sub(4 + indent_w + 2 + branch_w + sync_w)
                        .max(6);
                    let name = fit(&truncate(&repo.name, path_w), path_w);
                    let name_color = if repo.error.is_some() {
                        theme::RED
                    } else if is_cursor || is_hover || selected {
                        theme::BRIGHT
                    } else {
                        theme::TEXT
                    };
                    spans.push(sp_bg(name, name_color, row_bg));
                    if !compact {
                        let branch = pad_right(&truncate(&repo.branch, branch_w), branch_w);
                        let branch_color = if repo.error.is_some() {
                            theme::RED
                        } else {
                            theme::MAGENTA
                        };
                        spans.push(sp_bg(branch, branch_color, row_bg));
                        let sync = sync_label(repo);
                        let sync_color = if repo.behind > 0 {
                            theme::RED
                        } else if repo.ahead > 0 {
                            theme::GREEN
                        } else if repo.dirty && repo.change_total() > 0 {
                            theme::YELLOW
                        } else {
                            theme::MUTED
                        };
                        spans.push(sp_bg(pad_left(&truncate(&sync, sync_w), sync_w), sync_color, row_bg));
                    }
                }
            }
            let line = Line::from(spans);
            frame.render_widget(
                Paragraph::new(line).style(Style::default().bg(row_bg)),
                Rect::new(inner.x, y, row_w as u16, 1),
            );
            self.hit_regions.push(HitRegion {
                rect: Rect::new(inner.x, y, row_w as u16, 1),
                id: HitId::ListRow(idx),
            });
            self.hit_regions.push(HitRegion {
                rect: Rect::new(inner.x, y, 4.min(row_w as u16), 1),
                id: HitId::ListSel(idx),
            });
            if let ListRow::Dir { depth, .. } = row {
                let fx = inner.x + 4 + (*depth as u16) * 2;
                if fx < inner.x + row_w as u16 {
                    self.hit_regions.push(HitRegion {
                        rect: Rect::new(fx, y, 2.min(inner.x + row_w as u16 - fx), 1),
                        id: HitId::ListFold(idx),
                    });
                }
            }
        }
        if scrollable {
            let track = Rect::new(inner.x + inner.width - 1, inner.y, 1, inner.height);
            self.draw_scrollbar(
                frame,
                track,
                self.rows.len(),
                inner.height as usize,
                self.list_scroll,
                ScrollArea::List,
                theme::PANEL,
            );
        }
    }

    fn draw_detail(&mut self, frame: &mut Frame, rect: Rect) {
        let blk = block("详情", theme::ACCENT, theme::PANEL, BorderType::Plain);
        let inner = blk.inner(rect);
        frame.render_widget(blk, rect);
        self.detail_view = Some(inner);
        self.detail_lines.clear();
        let row = self.current_row();
        let mut lines: Vec<(Line<'static>, Option<(HitId, Color)>)> = Vec::new();
        self.detail_files.clear();
        self.detail_repo_abs = None;
        match row {
            Some(ListRow::Repo { repo, .. }) => {
                self.detail_files = repo.changes.clone();
                self.detail_repo_abs = Some(repo.abs_path.clone());
                lines.push((
                    Line::from(vec![sp_bold(format!(" {}", repo.path), theme::BRIGHT)]),
                    None,
                ));
                lines.push((Line::from(vec![sp("─".repeat(inner.width as usize), theme::BORDER)]), None));
                let kv = |label: &str, value: &str, color: Color| -> Line<'static> {
                    Line::from(vec![
                        sp(pad_right(&format!(" {}", label), 10), theme::MUTED),
                        sp(value.to_string(), color),
                    ])
                };
                lines.push((kv("branch", &repo.branch, theme::BRIGHT), None));
                lines.push((
                    kv(
                        "head",
                        &if repo.head.is_empty() { "(无提交)".into() } else { repo.head.clone() },
                        theme::TEXT,
                    ),
                    None,
                ));
                lines.push((
                    kv(
                        "upstream",
                        &if repo.upstream.is_empty() { "(未设置)".into() } else { repo.upstream.clone() },
                        theme::TEXT,
                    ),
                    None,
                ));
                let sync = if repo.ahead == 0 && repo.behind == 0 {
                    "已同步".to_string()
                } else {
                    format!("+{} ahead  -{} behind", repo.ahead, repo.behind)
                };
                let sync_color = if repo.behind > 0 {
                    theme::RED
                } else if repo.ahead > 0 {
                    theme::GREEN
                } else {
                    theme::MUTED
                };
                lines.push((kv("sync", &sync, sync_color), None));
                lines.push((
                    kv(
                        "changes",
                        &format!(
                            "staged {} · unstaged {} · untracked {}",
                            repo.staged, repo.unstaged, repo.untracked
                        ),
                        if repo.dirty { theme::YELLOW } else { theme::GREEN },
                    ),
                    None,
                ));
                let selected = self.store.selection.contains(&repo.abs_path);
                lines.push((
                    kv(
                        "selected",
                        if selected { "是（批量操作将包含）" } else { "否" },
                        if selected { theme::ACCENT } else { theme::DIM },
                    ),
                    None,
                ));
                let remote = if repo.remote_loaded {
                    if repo.remote.is_empty() { "(无 remote)".to_string() } else { repo.remote.clone() }
                } else {
                    "加载中…".to_string()
                };
                lines.push((kv("remote", &remote, theme::TEXT), None));
                lines.push((
                    kv(
                        "last",
                        &if repo.last_commit.is_empty() { "(无提交)".into() } else { repo.last_commit.clone() },
                        theme::TEXT,
                    ),
                    None,
                ));
                if !repo.last_commit_author.is_empty() {
                    lines.push((
                        kv(
                            "author",
                            &format!("{} · {}", repo.last_commit_author, repo.last_commit_date),
                            theme::TEXT,
                        ),
                        None,
                    ));
                }
                if let Some(err) = &repo.error {
                    lines.push((
                        Line::from(vec![sp(format!(" 错误: {}", err), theme::RED)]),
                        None,
                    ));
                }
                lines.push((Line::from(vec![sp("─".repeat(inner.width as usize), theme::BORDER)]), None));
                if repo.changes.is_empty() {
                    if repo.error.is_none() {
                        lines.push((
                            Line::from(vec![sp(" 工作区干净", theme::GREEN)]),
                            None,
                        ));
                    }
                } else {
                    let selected_paths = self.commit_selected_paths_for(&repo.abs_path, &repo.changes);
                    let selected_count = selected_paths.len();
                    let all_selected = selected_count == repo.changes.len();
                    let commit_hover = matches!(&self.hover, Some(HitId::DetailAction("commit")));
                    let commit_bg = if commit_hover { theme::HOVER_BUTTON_BG } else { theme::BUTTON_BG };
                    let commit_label = format!(
                        " [ 提交选中 {}/{} 个文件 (c) ]",
                        selected_count,
                        repo.changes.len()
                    );
                    lines.push((
                        Line::from(vec![Span::styled(
                            fit(&commit_label, inner.width as usize),
                            Style::default()
                                .fg(theme::BRIGHT)
                                .bg(commit_bg)
                                .add_modifier(Modifier::BOLD),
                        )]),
                        Some((HitId::DetailAction("commit"), commit_bg)),
                    ));
                    let all_hover = matches!(&self.hover, Some(HitId::DetailAction("all")));
                    let all_bg = if all_hover { theme::HOVER_BUTTON_BG } else { theme::BUTTON_BG };
                    let all_label = if all_selected { " [ 取消全选 ]" } else { " [ 全选文件 ]" };
                    lines.push((
                        Line::from(vec![Span::styled(
                            fit(all_label, inner.width as usize),
                            Style::default().fg(theme::BRIGHT).bg(all_bg),
                        )]),
                        Some((HitId::DetailAction("all"), all_bg)),
                    ));
                    lines.push((
                        Line::from(vec![
                            sp_bold(format!(" 变更文件 ({})", repo.changes.len()), theme::BRIGHT),
                            sp(format!(" · 已选 {} · 点击文件查看 diff", selected_count), theme::MUTED),
                        ]),
                        None,
                    ));
                    let max_files = repo.changes.len().min(200);
                    for i in 0..max_files {
                        let file = &repo.changes[i];
                        let checked = self.is_commit_file_selected(&repo.abs_path, &file.path);
                        let hovered_file = matches!(&self.hover, Some(HitId::DetailFile(idx)) if *idx == i);
                        let hovered_check = matches!(&self.hover, Some(HitId::DetailCheck(idx)) if *idx == i);
                        let hovered = hovered_file || hovered_check;
                        let color = if file.xy == "??" {
                            theme::MUTED
                        } else if file.xy.chars().next().map(|c| c != '.').unwrap_or(false) {
                            theme::GREEN
                        } else {
                            theme::YELLOW
                        };
                        let mark = if checked { "✓" } else { " " };
                        let label = format!(
                            " [{}] {}{}",
                            mark,
                            pad_right(&file.xy, 3),
                            file.path
                        );
                        let text = truncate(&label, inner.width as usize);
                        let fg = if hovered { theme::BRIGHT } else { color };
                        let bg = if hovered { theme::HOVER_BG } else { theme::PANEL };
                        lines.push((
                            Line::from(vec![Span::styled(
                                fit(&text, inner.width as usize),
                                Style::default().fg(fg).bg(bg),
                            )]),
                            Some((HitId::DetailFile(i), bg)),
                        ));
                    }
                    if repo.changes.len() > 200 {
                        lines.push((
                            Line::from(vec![sp(
                                format!(" … 其余 {} 项已省略", repo.changes.len() - 200),
                                theme::MUTED,
                            )]),
                            None,
                        ));
                    }
                }
            }
            Some(ListRow::Dir {
                dir,
                repos,
                collapsed,
                ..
            }) => {
                lines.push((
                    Line::from(vec![sp_bold(format!(" {}", dir), theme::BRIGHT)]),
                    None,
                ));
                lines.push((Line::from(vec![sp("─".repeat(inner.width as usize), theme::BORDER)]), None));
                let kv = |label: &str, value: &str, color: Color| -> Line<'static> {
                    Line::from(vec![
                        sp(pad_right(&format!(" {}", label), 10), theme::MUTED),
                        sp(value.to_string(), color),
                    ])
                };
                let dirty = repos.iter().filter(|r| r.is_dirty_or_error()).count();
                let selected = repos
                    .iter()
                    .filter(|r| self.store.selection.contains(&r.abs_path))
                    .count();
                let ahead: u32 = repos.iter().map(|r| r.ahead).sum();
                let behind: u32 = repos.iter().map(|r| r.behind).sum();
                lines.push((kv("类型", "目录", theme::TEXT), None));
                lines.push((kv("仓库数", &format!("{}（含子目录）", repos.len()), theme::TEXT), None));
                lines.push((
                    kv("有改动", &dirty.to_string(), if dirty > 0 { theme::YELLOW } else { theme::GREEN }),
                    None,
                ));
                lines.push((
                    kv(
                        "领先/落后",
                        &format!("{} 领先 · {} 落后", ahead, behind),
                        if behind > 0 { theme::RED } else { theme::MUTED },
                    ),
                    None,
                ));
                lines.push((
                    kv(
                        "已勾选",
                        &selected.to_string(),
                        if selected > 0 { theme::ACCENT } else { theme::DIM },
                    ),
                    None,
                ));
                lines.push((
                    kv(
                        "折叠状态",
                        if collapsed { "已折叠" } else { "已展开" },
                        if collapsed { theme::YELLOW } else { theme::GREEN },
                    ),
                    None,
                ));
                lines.push((Line::from(vec![sp("─".repeat(inner.width as usize), theme::BORDER)]), None));
                lines.push((
                    Line::from(vec![sp(
                        " ←/→ 或 h/l 折叠/展开 · z 切换当前目录 · Z/X 全部折叠/展开（也可点箭头/双击/工具栏）",
                        theme::MUTED,
                    )]),
                    None,
                ));
                lines.push((
                    Line::from(vec![sp(
                        " Space 或点击 [ ] 勾选整组 · Enter 或工具栏 [批量] 对目录下所有仓库执行操作",
                        theme::MUTED,
                    )]),
                    None,
                ));
            }
            None => {
                let empty = if let Some(dir) = &self.store.dir_scope {
                    format!("目录 {} 下没有仓库", dir)
                } else if self.store.dirty_only && self.store.has_filter() {
                    "没有同时满足过滤与仅改动的仓库".to_string()
                } else if self.store.dirty_only {
                    "当前没有有改动/错误的仓库（按 D 关闭仅改动）".to_string()
                } else {
                    "没有匹配的仓库".to_string()
                };
                lines.push((
                    Line::from(vec![sp(format!(" {}", empty), theme::MUTED)]),
                    None,
                ));
            }
        }
        let visible: Vec<(Line<'static>, Option<(HitId, Color)>)> =
            lines.into_iter().take(inner.height as usize).collect();
        for (i, (line, hit)) in visible.iter().enumerate() {
            let plain: String = line.spans.iter().map(|sp| sp.content.as_ref()).collect();
            self.detail_lines.push(plain);
        }
        for (i, (line, hit)) in visible.into_iter().enumerate() {
            let y = inner.y + i as u16;
            let (bg, rect) = match &hit {
                Some((_, bg)) => (*bg, Rect::new(inner.x, y, inner.width, 1)),
                None => (theme::PANEL, Rect::new(inner.x, y, inner.width, 1)),
            };
            frame.render_widget(
                Paragraph::new(line).style(Style::default().bg(bg)),
                rect,
            );
            if let Some((start, end)) = self.detail_selected_cols(i, inner.width as usize) {
                let buf = frame.buffer_mut();
                for col in start..end {
                    if col < inner.width as usize {
                        if let Some(cell) = buf.cell_mut((inner.x + col as u16, y)) {
                            cell.set_bg(theme::TEXT_SELECTED_BG);
                            cell.set_fg(theme::BRIGHT);
                        }
                    }
                }
            }
            if let Some((id, _)) = hit {
                let check_idx = match &id {
                    HitId::DetailFile(idx) if inner.width >= 6 => Some(*idx),
                    _ => None,
                };
                self.hit_regions.push(HitRegion { rect, id });
                if let Some(idx) = check_idx {
                    self.hit_regions.push(HitRegion {
                        rect: Rect::new(inner.x + 1, y, 5, 1),
                        id: HitId::DetailCheck(idx),
                    });
                }
            }
        }
    }

    fn draw_diff(&mut self, frame: &mut Frame, rect: Rect) {
        if rect.height < 4 {
            return;
        }
        let width = rect.width.max(40) as usize;
        // 工具栏
        let toolbar_rect = Rect::new(rect.x, rect.y, rect.width, 1);
        frame.render_widget(
            Paragraph::new("").style(Style::default().bg(theme::PANEL_ALT)),
            toolbar_rect,
        );
        let labels: Vec<(String, String, bool)> = vec![
            ("back".into(), "← 返回 Esc".into(), false),
            ("prev".into(), "文件↑ k".into(), false),
            ("next".into(), "文件↓ j".into(), false),
            ("pgup".into(), "上页 PgUp".into(), false),
            ("pgdn".into(), "下页 PgDn".into(), false),
            ("top".into(), "顶部 g".into(), false),
            ("bottom".into(), "底部 G".into(), false),
            ("all".into(), "全选 a".into(), false),
            ("commit".into(), "提交… c".into(), false),
        ];
        let avail = (rect.width as usize).saturating_sub(2);
        let (visible, more_x, hidden) = Self::layout_buttons(&labels, None, avail);
        let base_x = rect.x + 1;
        for (key, label, danger, bx, w) in &visible {
            let hovered = matches!(&self.hover, Some(HitId::DiffBtn(k)) if k == key);
            self.draw_button(frame, base_x + *bx, toolbar_rect.y, *w, label, false, *danger, hovered);
            self.hit_regions.push(HitRegion {
                rect: Rect::new(base_x + *bx, toolbar_rect.y, *w, 1),
                id: HitId::DiffBtn(diff_static_key(key)),
            });
        }
        if let Some(mx) = more_x {
            let x = base_x + mx;
            let w = (display_width("更多 ▾") + 2) as u16;
            let hovered = matches!(&self.hover, Some(HitId::DiffBtn("more")));
            self.draw_button(frame, x, toolbar_rect.y, w, "更多 ▾", false, false, hovered);
            self.more_button_x = x;
            self.hit_regions.push(HitRegion {
                rect: Rect::new(x, toolbar_rect.y, w, 1),
                id: HitId::DiffBtn("more"),
            });
        }
        self.toolbar_hidden = hidden;
        self.toolbar_hidden_prefix = "diff".to_string();

        let body = Rect::new(rect.x, rect.y + 1, rect.width, rect.height - 1);
        let left_w = ((width * 30) / 100).clamp(24, 42) as u16;
        let left_w = left_w.min(body.width.saturating_sub(20));
        let left_rect = Rect::new(body.x, body.y, left_w, body.height);
        let right_rect = Rect::new(
            body.x + left_w,
            body.y,
            body.width.saturating_sub(left_w),
            body.height,
        );

        let Some(diff) = self.diff.as_ref() else {
            return;
        };
        // 左侧文件列表
        let selected_files_count = diff
            .files
            .iter()
            .filter(|f| self.is_commit_file_selected(&diff.repo.abs_path, &f.path))
            .count();
        let file_title = format!("变更文件 ({}) · 已选 {}", diff.files.len(), selected_files_count);
        let left_blk = block(&file_title, theme::BORDER, theme::PANEL, BorderType::Plain);
        let left_inner = left_blk.inner(left_rect);
        frame.render_widget(left_blk, left_rect);
        self.diff_view_h = right_rect.height.saturating_sub(2) as usize;
        if let Some(d) = self.diff.as_mut() {
            d.files_view_h = left_inner.height as usize;
        }
        let file_h = left_inner.height as usize;
        if file_h > 0 {
            let files_len = self.diff.as_ref().map(|d| d.files.len()).unwrap_or(0);
            let selected = self.diff.as_ref().map(|d| d.selected).unwrap_or(0);
            let mut fscroll = self.diff.as_ref().map(|d| d.file_scroll).unwrap_or(0);
            if selected < fscroll {
                fscroll = selected;
            } else if selected >= fscroll + file_h {
                fscroll = selected + 1 - file_h;
            }
            if let Some(d) = self.diff.as_mut() {
                d.file_scroll = fscroll;
            }
            let hover_idx = match &self.hover {
                Some(HitId::DiffFile(i)) | Some(HitId::DiffCheck(i)) => Some(*i),
                _ => None,
            };
            for vis in 0..file_h {
                let idx = fscroll + vis;
                if idx >= files_len {
                    break;
                }
                let (file, is_sel, is_hover) = {
                    let d = self.diff.as_ref().unwrap();
                    let f = d.files[idx].clone();
                    (f, idx == selected, hover_idx == Some(idx))
                };
                let bg = if is_sel {
                    theme::CURSOR_BG
                } else if is_hover {
                    theme::HOVER_BG
                } else {
                    theme::PANEL
                };
                let marker = if is_sel {
                    "▸"
                } else if is_hover {
                    "›"
                } else {
                    " "
                };
                let xy_color = if file.xy == "??" {
                    theme::MUTED
                } else if file.xy.chars().next().map(|c| c != '.').unwrap_or(false) {
                    theme::GREEN
                } else {
                    theme::YELLOW
                };
                let path_color = if is_sel || is_hover { theme::BRIGHT } else { theme::TEXT };
                let inner_w = left_inner.width as usize;
                let path_w = inner_w.saturating_sub(8).max(1);
                let checked = self.diff.as_ref().map(|d| {
                    self.is_commit_file_selected(&d.repo.abs_path, &file.path)
                }).unwrap_or(true);
                let mark = if checked { "✓" } else { " " };
                let check_hover = matches!(&self.hover, Some(HitId::DiffCheck(i)) if *i == idx);
                let check_fg = if check_hover {
                    theme::ACCENT
                } else if checked {
                    theme::GREEN
                } else {
                    theme::MUTED
                };
                let text = format!(
                    "{} [{}] {} {}",
                    marker,
                    mark,
                    pad_right(&file.xy, 2),
                    truncate(&file.path, path_w)
                );
                let text = fit(&text, inner_w);
                let line = Line::from(vec![
                    sp_bg(text, path_color, bg),
                ]);
                let y = left_inner.y + vis as u16;
                frame.render_widget(
                    Paragraph::new(line).style(Style::default().bg(bg)),
                    Rect::new(left_inner.x, y, inner_w as u16, 1),
                );
                // 复选框单独着色
                if inner_w >= 5 {
                    let buf = frame.buffer_mut();
                    for col in 2..5usize {
                        if let Some(cell) = buf.cell_mut((left_inner.x + col as u16, y)) {
                            cell.set_fg(check_fg);
                            cell.set_bg(bg);
                        }
                    }
                }
                let _ = xy_color;
                self.hit_regions.push(HitRegion {
                    rect: Rect::new(left_inner.x, y, inner_w as u16, 1),
                    id: HitId::DiffFile(idx),
                });
                if inner_w >= 5 {
                    self.hit_regions.push(HitRegion {
                        rect: Rect::new(left_inner.x + 2, y, 3, 1),
                        id: HitId::DiffCheck(idx),
                    });
                }
            }
            let track = Rect::new(left_inner.x + left_inner.width - 1, left_inner.y, 1, left_inner.height);
            self.draw_scrollbar(
                frame,
                track,
                files_len,
                file_h,
                fscroll,
                ScrollArea::List,
                theme::PANEL,
            );
        }

        // 右侧 diff 内容
        let title = match self.diff.as_ref().and_then(|d| d.files.get(d.selected)) {
            Some(file) => format!("Diff · {}", file.path),
            None => "Diff".to_string(),
        };
        let right_blk = block(&truncate(&title, 60), theme::BORDER, theme::PANEL, BorderType::Plain);
        let right_inner = right_blk.inner(right_rect);
        frame.render_widget(right_blk, right_rect);
        let view_h = right_inner.height as usize;
        let right_w = right_inner.width.saturating_sub(1) as usize;
        let mut lines: Vec<Line<'static>> = Vec::new();
        if let Some(d) = self.diff.as_ref() {
            if d.loading {
                lines.push(Line::from(vec![sp(" 正在加载 diff…", theme::YELLOW)]));
            } else if let Some(err) = &d.error {
                lines.push(Line::from(vec![sp(format!(" 加载失败: {}", err), theme::RED)]));
            } else if let Some(fd) = &d.diff {
                if let Some(err) = &fd.error {
                    lines.push(Line::from(vec![sp(format!(" 加载失败: {}", err), theme::RED)]));
                } else {
                    lines.push(Line::from(vec![sp_bold(format!(" {}", fd.file.path), theme::BRIGHT)]));
                    let mut summary: Vec<Span> = vec![sp(format!(" {}", fd.file.xy), theme::MUTED)];
                    summary.push(sp(format!("+{}", fd.added), theme::GREEN));
                    summary.push(sp(format!("-{}", fd.removed), theme::RED));
                    if fd.binary {
                        summary.push(sp("   [二进制文件]", theme::YELLOW));
                    }
                    if fd.truncated {
                        summary.push(sp("   [内容过长，已截断]", theme::YELLOW));
                    }
                    summary.push(sp(format!("   {} 行", fd.lines.len()), theme::MUTED));
                    lines.push(Line::from(summary));
                    let rule_len = right_w.max(12).min(80);
                    lines.push(Line::from(vec![sp("─".repeat(rule_len), theme::BORDER)]));
                    for dl in &fd.lines {
                        let color = match dl.kind {
                            DiffLineKind::Add => theme::GREEN,
                            DiffLineKind::Del => theme::RED,
                            DiffLineKind::Hunk => theme::ACCENT,
                            DiffLineKind::Meta => theme::MUTED,
                            DiffLineKind::Context => theme::TEXT,
                            DiffLineKind::Plain => theme::MUTED,
                        };
                        for wrapped in wrap_text(&dl.text, right_w.max(1)) {
                            lines.push(Line::from(vec![sp(wrapped, color)]));
                        }
                    }
                }
            } else {
                lines.push(Line::from(vec![sp(" 正在加载 diff…", theme::YELLOW)]));
            }
        }
        let max_scroll = lines.len().saturating_sub(view_h);
        let mut scroll = self.diff.as_ref().map(|d| d.scroll).unwrap_or(0);
        if scroll > max_scroll {
            scroll = max_scroll;
        }
        if let Some(d) = self.diff.as_mut() {
            d.max_scroll = max_scroll;
            d.view_h = view_h;
            d.scroll = scroll;
        }
        self.diff_max_scroll = max_scroll;
        self.diff_scroll = scroll;
        self.diff_view = Some(Rect::new(
            right_inner.x,
            right_inner.y,
            right_w as u16,
            right_inner.height,
        ));
        self.diff_lines = lines
            .iter()
            .map(|l| l.spans.iter().map(|sp| sp.content.as_ref()).collect::<String>())
            .collect();
        for vis in 0..view_h {
            let idx = scroll + vis;
            let Some(line) = lines.get(idx) else { break };
            let y = right_inner.y + vis as u16;
            frame.render_widget(
                Paragraph::new(line.clone()).style(Style::default().bg(theme::PANEL)),
                Rect::new(right_inner.x, y, right_w as u16, 1),
            );
            if let Some((start, end)) = sel_cols_from(self.diff_sel, idx, right_w) {
                let buf = frame.buffer_mut();
                for col in start..end {
                    if col < right_w {
                        if let Some(cell) = buf.cell_mut((right_inner.x + col as u16, y)) {
                            cell.set_bg(theme::TEXT_SELECTED_BG);
                            cell.set_fg(theme::BRIGHT);
                        }
                    }
                }
            }
        }
        if right_inner.width > 0 {
            let track = Rect::new(
                right_inner.x + right_inner.width - 1,
                right_inner.y,
                1,
                right_inner.height,
            );
            self.draw_scrollbar(
                frame,
                track,
                lines.len(),
                view_h,
                scroll,
                ScrollArea::Diff,
                theme::PANEL,
            );
        }
    }

    fn draw_help(&mut self, frame: &mut Frame, rect: Rect) {
        if rect.height < 4 {
            return;
        }
        let toolbar_rect = Rect::new(rect.x, rect.y, rect.width, 1);
        frame.render_widget(
            Paragraph::new("").style(Style::default().bg(theme::OVERLAY_BG)),
            toolbar_rect,
        );
        let labels: Vec<(String, String, bool)> = vec![
            ("close".into(), "← 关闭 Esc".into(), false),
            ("pgup".into(), "上页 PgUp".into(), false),
            ("pgdn".into(), "下页 PgDn".into(), false),
            ("top".into(), "顶部 g".into(), false),
            ("bottom".into(), "底部 G".into(), false),
        ];
        let avail = (rect.width as usize).saturating_sub(2);
        let (visible, more_x, hidden) = Self::layout_buttons(&labels, None, avail);
        let base_x = rect.x + 1;
        for (key, label, danger, bx, w) in &visible {
            let hovered = matches!(&self.hover, Some(HitId::HelpBtn(k)) if k == key);
            self.draw_button(frame, base_x + *bx, toolbar_rect.y, *w, label, false, *danger, hovered);
            self.hit_regions.push(HitRegion {
                rect: Rect::new(base_x + *bx, toolbar_rect.y, *w, 1),
                id: HitId::HelpBtn(help_static_key(key)),
            });
        }
        if let Some(mx) = more_x {
            let x = base_x + mx;
            let w = (display_width("更多 ▾") + 2) as u16;
            let hovered = matches!(&self.hover, Some(HitId::HelpBtn("more")));
            self.draw_button(frame, x, toolbar_rect.y, w, "更多 ▾", false, false, hovered);
            self.more_button_x = x;
            self.hit_regions.push(HitRegion {
                rect: Rect::new(x, toolbar_rect.y, w, 1),
                id: HitId::HelpBtn("more"),
            });
        }
        self.toolbar_hidden = hidden;
        self.toolbar_hidden_prefix = "help".to_string();

        let body = Rect::new(rect.x, rect.y + 1, rect.width, rect.height - 1);
        let blk = block("帮助 · 快捷键", theme::ACCENT, theme::OVERLAY_BG, BorderType::Double);
        let inner = blk.inner(body);
        frame.render_widget(blk, body);
        let inner_w = inner.width as usize;
        let mut lines: Vec<Line<'static>> = Vec::new();
        for (si, (title, items)) in help_content().iter().enumerate() {
            if si > 0 {
                lines.push(Line::from(""));
            }
            let prefix = format!(" ── {} ", title);
            let fill = inner_w.saturating_sub(display_width(&prefix)).max(2);
            lines.push(Line::from(vec![sp_bold(
                format!("{}{}", prefix, "─".repeat(fill)),
                theme::ACCENT,
            )]));
            for (key, desc) in items.iter() {
                let key_text = pad_right(&format!(" {}", key), 24);
                let avail_desc = inner_w.saturating_sub(24 + 1).max(8);
                let desc_lines = wrap_text(desc, avail_desc);
                for (di, dl) in desc_lines.into_iter().enumerate() {
                    if di == 0 {
                        lines.push(Line::from(vec![
                            sp_bold(key_text.clone(), theme::ACCENT),
                            sp(format!(" {}", dl), theme::TEXT),
                        ]));
                    } else {
                        lines.push(Line::from(vec![
                            sp(" ".repeat(24), theme::MUTED),
                            sp(format!(" {}", dl), theme::TEXT),
                        ]));
                    }
                }
            }
        }
        let close_line = " 按 Esc / ? / q 或点击 [← 关闭] 关闭帮助；↑↓ / PgUp/PgDn / g/G 或按钮/滚轮可滚动";
        for l in wrap_text(close_line, inner_w.max(1)) {
            lines.push(Line::from(vec![sp(l, theme::MUTED)]));
        }
        let view_h = inner.height as usize;
        let max_scroll = lines.len().saturating_sub(view_h);
        self.help_view_h = view_h;
        self.help_max_scroll = max_scroll;
        if self.help_scroll > max_scroll {
            self.help_scroll = max_scroll;
        }
        let scroll = self.help_scroll;
        let content_w = inner.width.saturating_sub(1).max(1);
        self.help_view = Some(Rect::new(inner.x, inner.y, content_w, inner.height));
        self.help_lines = lines
            .iter()
            .map(|l| l.spans.iter().map(|sp| sp.content.as_ref()).collect::<String>())
            .collect();
        for vis in 0..view_h {
            let idx = scroll + vis;
            let Some(line) = lines.get(idx) else { break };
            let y = inner.y + vis as u16;
            frame.render_widget(
                Paragraph::new(line.clone()).style(Style::default().bg(theme::OVERLAY_BG)),
                Rect::new(inner.x, y, content_w, 1),
            );
            if let Some((start, end)) = sel_cols_from(self.help_sel, idx, content_w as usize) {
                let buf = frame.buffer_mut();
                for col in start..end {
                    if col < content_w as usize {
                        if let Some(cell) = buf.cell_mut((inner.x + col as u16, y)) {
                            cell.set_bg(theme::TEXT_SELECTED_BG);
                            cell.set_fg(theme::BRIGHT);
                        }
                    }
                }
            }
        }
        if inner.width > 0 {
            let track = Rect::new(inner.x + inner.width - 1, inner.y, 1, inner.height);
            self.draw_scrollbar(
                frame,
                track,
                lines.len(),
                view_h,
                scroll,
                ScrollArea::Help,
                theme::OVERLAY_BG,
            );
        }
    }

    fn draw_batch(&mut self, frame: &mut Frame, rect: Rect) {
        let targets = self.store.targets_for(self.current_row().as_ref());
        let selected_count = self.store.selection.len();
        let current_label = match self.current_row() {
            Some(ListRow::Repo { repo, .. }) => repo.path.clone(),
            Some(ListRow::Dir { dir, .. }) => format!("目录 {}", dir),
            None => "-".to_string(),
        };
        let blk = block("批量操作", theme::ACCENT, theme::OVERLAY_BG, BorderType::Plain);
        let inner = blk.inner(rect);
        frame.render_widget(blk, rect);
        let inner_w = inner.width as usize;
        let mut lines: Vec<(Line<'static>, Option<(HitId, Color)>)> = Vec::new();
        let origin = if selected_count > 0 {
            format!("来自已勾选 {} 个", selected_count)
        } else {
            format!("当前: {}", current_label)
        };
        lines.push((
            Line::from(vec![sp_bold(
                format!(" 目标: {} 个仓库（{}）", targets.len(), origin),
                theme::BRIGHT,
            )]),
            None,
        ));
        lines.push((Line::from(""), None));
        let back_hover = matches!(&self.hover, Some(HitId::BatchBack));
        let back_bg = if back_hover { theme::HOVER_BG } else { theme::OVERLAY_BG };
        lines.push((
            Line::from(vec![Span::styled(
                fit(" [Esc] 返回列表（可点击）", inner_w),
                Style::default().fg(theme::TEXT).bg(back_bg),
            )]),
            Some((HitId::BatchBack, back_bg)),
        ));
        lines.push((Line::from(""), None));
        let action_list = actions();
        let view_h = inner.height as usize;
        self.batch.view_h = view_h;
        let max_scroll = action_list.len().saturating_sub(view_h.saturating_sub(lines.len()));
        if self.batch.selected >= action_list.len() {
            self.batch.selected = action_list.len().saturating_sub(1);
        }
        let fixed_h = lines.len();
        let list_view_h = view_h.saturating_sub(fixed_h).max(1);
        if self.batch.selected < self.batch.scroll {
            self.batch.scroll = self.batch.selected;
        } else if self.batch.selected >= self.batch.scroll + list_view_h {
            self.batch.scroll = self.batch.selected + 1 - list_view_h;
        }
        if self.batch.scroll > max_scroll {
            self.batch.scroll = max_scroll;
        }
        for (i, def) in action_list.iter().enumerate() {
            if i < self.batch.scroll || i >= self.batch.scroll + list_view_h {
                continue;
            }
            let (enabled, reason, hint) = action_availability_for(&targets, def.id);
            let is_sel = i == self.batch.selected;
            let is_hover = matches!(&self.hover, Some(HitId::BatchItem(idx)) if *idx == i);
            let bg = if is_sel {
                theme::CURSOR_BG
            } else if is_hover {
                theme::HOVER_BG
            } else {
                theme::OVERLAY_BG
            };
            let key_part = fit(&format!(" [{}]", def.key), 6);
            let title_part = fit(&format!(" {}", def.title), 15);
            let mut spans: Vec<Span> = vec![
                sp_bg(key_part, if is_sel { theme::BRIGHT } else { theme::ACCENT }, bg),
                sp_bg(
                    title_part,
                    if !enabled {
                        theme::DIM
                    } else if is_sel {
                        theme::BRIGHT
                    } else {
                        theme::TEXT
                    },
                    bg,
                ),
                sp_bg(format!(" {}", def.description), if enabled { theme::MUTED } else { theme::DIM }, bg),
            ];
            if !enabled {
                spans.push(sp_bg(format!("  ✕ {}", reason), theme::YELLOW, bg));
            } else if !hint.is_empty() {
                spans.push(sp_bg(format!("  [{}]", hint), theme::ACCENT, bg));
            }
            if def.destructive {
                spans.push(sp_bg("  ⚠ 不可逆", theme::RED, bg));
            }
            let text_w = inner_w.saturating_sub(1);
            lines.push((
                Line::from(spans),
                Some((HitId::BatchItem(i), bg)),
            ));
            let _ = text_w;
        }
        let mut y = inner.y;
        for (line, hit) in lines {
            if y >= inner.y + inner.height {
                break;
            }
            let bg = hit.as_ref().map(|(_, b)| *b).unwrap_or(theme::OVERLAY_BG);
            frame.render_widget(
                Paragraph::new(line).style(Style::default().bg(bg)),
                Rect::new(inner.x, y, inner.width.saturating_sub(1).max(1), 1),
            );
            if let Some((id, _)) = hit {
                self.hit_regions.push(HitRegion {
                    rect: Rect::new(inner.x, y, inner.width, 1),
                    id,
                });
            }
            y += 1;
        }
        if inner.width > 0 {
            let track = Rect::new(inner.x + inner.width - 1, inner.y, 1, inner.height);
            self.draw_scrollbar(
                frame,
                track,
                action_list.len(),
                list_view_h,
                self.batch.scroll,
                ScrollArea::Batch,
                theme::OVERLAY_BG,
            );
        }
    }

    fn draw_result(&mut self, frame: &mut Frame, rect: Rect) {
        if rect.height < 4 {
            return;
        }
        let blk = block("执行结果", theme::BORDER, theme::PANEL, BorderType::Plain);
        let inner = blk.inner(rect);
        frame.render_widget(blk, rect);
        let Some(result) = self.result.clone() else { return };
        let inner_w = inner.width as usize;
        let ok = result.results.iter().filter(|r| r.ok).count();
        let fail = result.results.iter().filter(|r| !r.ok && !r.skipped).count();
        let skipped = result.results.iter().filter(|r| r.skipped).count();
        let mut header: Vec<Span> = vec![
            sp_bold(format!(" {}  ", result.title), theme::BRIGHT),
            sp(format!("✓ {}", ok), theme::GREEN),
            sp("   ", theme::MUTED),
            sp(format!("✕ {}", fail), if fail > 0 { theme::RED } else { theme::MUTED }),
        ];
        if skipped > 0 {
            header.push(sp("   ", theme::MUTED));
            header.push(sp(format!("⊘ {}", skipped), theme::YELLOW));
        }
        header.push(sp(format!("   共 {} 个仓库", result.total), theme::MUTED));
        let y_header = inner.y;
        frame.render_widget(
            Paragraph::new(Line::from(header)).style(Style::default().bg(theme::PANEL)),
            Rect::new(inner.x, y_header, inner.width, 1),
        );
        // 工具栏
        let toolbar_rect = Rect::new(inner.x, y_header + 1, inner.width, 1);
        frame.render_widget(
            Paragraph::new("").style(Style::default().bg(theme::PANEL_ALT)),
            toolbar_rect,
        );
        let labels: Vec<(String, String, bool)> = vec![
            ("pgup".into(), "上页 PgUp".into(), false),
            ("pgdn".into(), "下页 PgDn".into(), false),
            ("top".into(), "顶部 g".into(), false),
            ("bottom".into(), "底部 G".into(), false),
        ];
        let pin = ("back".to_string(), "← 返回列表 Esc".to_string(), false);
        let avail = inner_w.saturating_sub(1);
        let (visible, more_x, hidden) = Self::layout_buttons(&labels, Some(pin.clone()), avail);
        for (key, label, danger, bx, w) in &visible {
            let hovered = matches!(&self.hover, Some(HitId::ResultBtn(k)) if k == key);
            self.draw_button(
                frame,
                inner.x + *bx,
                toolbar_rect.y,
                *w,
                label,
                false,
                *danger,
                hovered,
            );
            self.hit_regions.push(HitRegion {
                rect: Rect::new(inner.x + *bx, toolbar_rect.y, *w, 1),
                id: HitId::ResultBtn(result_static_key(key)),
            });
        }
        if let Some(mx) = more_x {
            let x = inner.x + mx;
            let w = (display_width("更多 ▾") + 2) as u16;
            let hovered = matches!(&self.hover, Some(HitId::ResultBtn("more")));
            self.draw_button(frame, x, toolbar_rect.y, w, "更多 ▾", false, false, hovered);
            self.more_button_x = x;
            self.hit_regions.push(HitRegion {
                rect: Rect::new(x, toolbar_rect.y, w, 1),
                id: HitId::ResultBtn("more"),
            });
        }
        let pin_w = display_width(&pin.1) + 2;
        let px = inner.x + avail.saturating_sub(pin_w) as u16;
        let hovered = matches!(&self.hover, Some(HitId::ResultBtn(k)) if *k == "back");
        self.draw_button(frame, px, toolbar_rect.y, pin_w as u16, &pin.1, false, false, hovered);
        self.hit_regions.push(HitRegion {
            rect: Rect::new(px, toolbar_rect.y, pin_w as u16, 1),
            id: HitId::ResultBtn("back"),
        });
        self.toolbar_hidden = hidden;
        self.toolbar_hidden_prefix = "result".to_string();

        // 内容
        let content_rect = Rect::new(
            inner.x,
            toolbar_rect.y + 1,
            inner.width,
            inner.height.saturating_sub(2),
        );
        let content_w = content_rect.width.saturating_sub(1).max(1) as usize;
        let mut lines: Vec<Line<'static>> = Vec::new();
        if result.executing {
            lines.push(Line::from(vec![sp(
                format!(" 正在执行…（{}/{}）", result.done, result.total),
                theme::YELLOW,
            )]));
        }
        for r in &result.results {
            if r.skipped {
                let mut first = vec![
                    sp(" ⊘", theme::YELLOW),
                    sp_bold(format!(" {}", r.repo_path), theme::BRIGHT),
                    sp("  跳过", theme::YELLOW),
                ];
                let _ = &mut first;
                lines.push(Line::from(first));
                for (i, line) in r.output.lines().take(3).enumerate() {
                    if i == 0 {
                        // 跳过原因已经显示；仍按 TS 输出前 3 行
                    }
                    lines.push(Line::from(vec![sp(
                        format!("   {}", truncate(line, content_w.saturating_sub(3))),
                        theme::MUTED,
                    )]));
                }
                lines.push(Line::from(vec![sp("─".repeat(40), theme::BORDER)]));
            } else {
                let (icon, color) = if r.ok {
                    ("✓", theme::GREEN)
                } else {
                    ("✕", theme::RED)
                };
                lines.push(Line::from(vec![
                    sp(format!(" {}", icon), color),
                    sp_bold(format!(" {}", r.repo_path), theme::BRIGHT),
                    sp(format!("  {}ms", r.duration_ms), theme::MUTED),
                ]));
                let out_lines: Vec<&str> = r.output.lines().collect();
                let shown: Vec<&str> = out_lines.iter().take(12).copied().collect();
                let out_color = if r.ok { theme::TEXT } else { theme::RED };
                for line in shown {
                    for wrapped in wrap_text(&format!("   {}", line), content_w.max(1)) {
                        lines.push(Line::from(vec![sp(wrapped, out_color)]));
                    }
                }
                if out_lines.len() > 12 {
                    lines.push(Line::from(vec![sp(
                        format!("   … ({} 行已省略)", out_lines.len() - 12),
                        theme::MUTED,
                    )]));
                }
                lines.push(Line::from(vec![sp("─".repeat(40), theme::BORDER)]));
            }
        }
        let view_h = content_rect.height as usize;
        let max_scroll = lines.len().saturating_sub(view_h);
        self.result_view_h = view_h;
        self.result_max_scroll = max_scroll;
        if self.result_scroll > max_scroll {
            self.result_scroll = max_scroll;
        }
        let scroll = self.result_scroll;
        self.result_view = Some(Rect::new(
            content_rect.x,
            content_rect.y,
            content_w as u16,
            content_rect.height,
        ));
        self.result_lines = lines
            .iter()
            .map(|l| l.spans.iter().map(|sp| sp.content.as_ref()).collect::<String>())
            .collect();
        for vis in 0..view_h {
            let idx = scroll + vis;
            let Some(line) = lines.get(idx) else { break };
            let y = content_rect.y + vis as u16;
            frame.render_widget(
                Paragraph::new(line.clone()).style(Style::default().bg(theme::PANEL)),
                Rect::new(content_rect.x, y, content_w as u16, 1),
            );
            if let Some((start, end)) = sel_cols_from(self.result_sel, idx, content_w) {
                let buf = frame.buffer_mut();
                for col in start..end {
                    if col < content_w {
                        if let Some(cell) = buf.cell_mut((content_rect.x + col as u16, y)) {
                            cell.set_bg(theme::TEXT_SELECTED_BG);
                            cell.set_fg(theme::BRIGHT);
                        }
                    }
                }
            }
        }
        if content_rect.width > 0 {
            let track = Rect::new(
                content_rect.x + content_rect.width - 1,
                content_rect.y,
                1,
                content_rect.height,
            );
            self.draw_scrollbar(
                frame,
                track,
                lines.len(),
                view_h,
                scroll,
                ScrollArea::Result,
                theme::PANEL,
            );
        }
    }

    fn draw_confirm(&mut self, frame: &mut Frame, rect: Rect) {
        let blk = block("确认操作", theme::RED, theme::OVERLAY_BG, BorderType::Double);
        let inner = blk.inner(rect);
        frame.render_widget(blk, rect);
        let Some(confirm) = self.confirm.as_ref() else { return };
        let Some(def) = find_action(confirm.action) else { return };
        let command = crate::actions::action_command(&def, &confirm.arg);
        let n = confirm.targets.len();
        let paths: Vec<String> = confirm.targets.iter().map(|r| r.path.clone()).collect();
        let scope = if paths.len() <= 5 {
            paths.join(", ")
        } else {
            format!("{} 等 {} 个", paths[..5].join(", "), n)
        };
        let lines = vec![
            Line::from(vec![sp_bold(
                format!("⚠ 即将对 {} 个仓库执行不可逆操作", n),
                theme::BRIGHT,
            )]),
            Line::from(""),
            Line::from(vec![sp(" 命令: ", theme::MUTED), sp(command, theme::ACCENT)]),
            Line::from(vec![sp(" 范围: ", theme::MUTED), sp(scope, theme::TEXT)]),
            Line::from(""),
        ];
        let inner_w = inner.width as usize;
        let text_h = lines.len() as u16;
        let total_h = text_h + 2;
        let top = inner.y + inner.height.saturating_sub(total_h) / 2;
        for (i, line) in lines.into_iter().enumerate() {
            let y = top + i as u16;
            if y >= inner.y + inner.height {
                break;
            }
            frame.render_widget(
                Paragraph::new(line)
                    .alignment(Alignment::Center)
                    .style(Style::default().bg(theme::OVERLAY_BG)),
                Rect::new(inner.x, y, inner.width, 1),
            );
        }
        // 按钮行
        let yes_label = " [y] 确认执行 ";
        let no_label = " [n / Esc] 取消 ";
        let yes_w = display_width(yes_label) as u16;
        let no_w = display_width(no_label) as u16;
        let gap = 4u16;
        let total_w = yes_w + gap + no_w;
        let bx = inner.x + inner.width.saturating_sub(total_w) / 2;
        let by = (top + text_h + 1).min(inner.y + inner.height.saturating_sub(1));
        let yes_hover = matches!(&self.hover, Some(HitId::ConfirmYes));
        let yes_bg = if yes_hover { theme::HOVER_DANGER_BG } else { theme::DANGER_BG };
        frame.render_widget(
            Paragraph::new(Line::from(vec![Span::styled(
                yes_label,
                Style::default()
                    .fg(theme::BRIGHT)
                    .bg(yes_bg)
                    .add_modifier(Modifier::BOLD),
            )])),
            Rect::new(bx, by, yes_w, 1),
        );
        self.hit_regions.push(HitRegion {
            rect: Rect::new(bx, by, yes_w, 1),
            id: HitId::ConfirmYes,
        });
        let no_hover = matches!(&self.hover, Some(HitId::ConfirmNo));
        let no_bg = if no_hover { theme::HOVER_BUTTON_BG } else { theme::BUTTON_BG };
        let nx = bx + yes_w + gap;
        frame.render_widget(
            Paragraph::new(Line::from(vec![Span::styled(
                no_label,
                Style::default().fg(theme::BRIGHT).bg(no_bg),
            )])),
            Rect::new(nx, by, no_w, 1),
        );
        self.hit_regions.push(HitRegion {
            rect: Rect::new(nx, by, no_w, 1),
            id: HitId::ConfirmNo,
        });
        let _ = inner_w;
    }


    fn draw_commit(&mut self, frame: &mut Frame, area: Rect) {
        let Some(modal) = self.commit_modal.clone() else { return };
        let box_w = ((area.width as usize * 84) / 100)
            .clamp(50, 110)
            .min(area.width.saturating_sub(2) as usize) as u16;
        let box_h = ((area.height as usize * 88) / 100)
            .clamp(14, 30)
            .min(area.height.saturating_sub(2) as usize) as u16;
        let left = area.x + (area.width.saturating_sub(box_w)) / 2;
        let top = area.y + (area.height.saturating_sub(box_h)) / 2;
        let box_rect = Rect::new(left, top, box_w, box_h);
        if let Some(m) = self.commit_modal.as_mut() {
            m.box_rect = box_rect;
        }
        frame.render_widget(Clear, box_rect);
        let title = format!("提交改动 · {}", modal.repo_path);
        let blk = block(
            &truncate(&title, box_w.saturating_sub(4) as usize),
            theme::ACCENT,
            theme::OVERLAY_BG,
            BorderType::Double,
        );
        let inner = blk.inner(box_rect);
        frame.render_widget(blk, box_rect);
        let inner_w = inner.width as usize;
        let inner_h = inner.height as usize;
        if inner_w < 10 || inner_h < 6 {
            return;
        }
        let selected_count = modal
            .files
            .iter()
            .filter(|f| self.is_commit_file_selected(&modal.repo_abs, &f.path))
            .count();
        let all_selected = selected_count == modal.files.len() && !modal.files.is_empty();

        // 布局：0 摘要，1 文件头，2..2+fh 文件，分隔，提交信息标签，消息区，状态，按钮
        let file_rows = modal
            .files
            .len()
            .min(5)
            .min(inner_h.saturating_sub(8).max(1));
        let msg_h = inner_h.saturating_sub(file_rows + 6).clamp(1, 8);
        let mut y = inner.y;
        let summary = format!(
            " 已选 {}/{} 个文件 · 点击复选框切换（默认全选）",
            selected_count,
            modal.files.len()
        );
        frame.render_widget(
            Paragraph::new(Line::from(vec![sp_bold(
                truncate(&summary, inner_w),
                theme::BRIGHT,
            )]))
            .style(Style::default().bg(theme::OVERLAY_BG)),
            Rect::new(inner.x, y, inner.width, 1),
        );
        y += 1;
        frame.render_widget(
            Paragraph::new(Line::from(vec![sp(
                format!(
                    " 文件 ({} 个{})",
                    modal.files.len(),
                    if modal.files.len() > file_rows {
                        format!("，显示前 {}", file_rows)
                    } else {
                        String::new()
                    }
                ),
                theme::MUTED,
            )]))
            .style(Style::default().bg(theme::OVERLAY_BG)),
            Rect::new(inner.x, y, inner.width, 1),
        );
        y += 1;
        let start_f = modal.file_scroll.min(modal.files.len().saturating_sub(file_rows));
        for vis in 0..file_rows {
            let idx = start_f + vis;
            let Some(file) = modal.files.get(idx) else { break };
            let checked = self.is_commit_file_selected(&modal.repo_abs, &file.path);
            let is_hover = matches!(&self.hover, Some(HitId::CommitCheck(i)) if *i == idx);
            let bg = if is_hover { theme::HOVER_BG } else { theme::OVERLAY_BG };
            let mark = if checked { "✓" } else { " " };
            let text = format!(
                " [{}] {} {}",
                mark,
                pad_right(&file.xy, 3),
                truncate(&file.path, inner_w.saturating_sub(8))
            );
            let line = Line::from(vec![Span::styled(
                fit(&text, inner_w),
                Style::default()
                    .fg(if is_hover { theme::BRIGHT } else { theme::TEXT })
                    .bg(bg),
            )]);
            frame.render_widget(
                Paragraph::new(line).style(Style::default().bg(bg)),
                Rect::new(inner.x, y, inner.width, 1),
            );
            if checked {
                let buf = frame.buffer_mut();
                if let Some(cell) = buf.cell_mut((inner.x + 2, y)) {
                    cell.set_fg(theme::GREEN);
                }
            }
            self.hit_regions.push(HitRegion {
                rect: Rect::new(inner.x, y, inner.width, 1),
                id: HitId::CommitCheck(idx),
            });
            y += 1;
        }
        // 分隔线
        frame.render_widget(
            Paragraph::new(Line::from(vec![sp(
                "─".repeat(inner_w),
                theme::BORDER,
            )]))
            .style(Style::default().bg(theme::OVERLAY_BG)),
            Rect::new(inner.x, y, inner.width, 1),
        );
        y += 1;
        // 提交信息标题 + AI 状态
        let mut title_spans = vec![sp_bold(" 提交信息", theme::BRIGHT)];
        if modal.generating {
            let elapsed = modal
                .gen_started
                .map(|t| t.elapsed().as_secs())
                .unwrap_or(0);
            title_spans.push(sp(
                format!("  · AI 生成中… {}s（Ctrl+G 取消）", elapsed),
                theme::YELLOW,
            ));
        } else {
            title_spans.push(sp("  · Ctrl+G AI 生成 · Ctrl+S 提交", theme::MUTED));
        }
        frame.render_widget(
            Paragraph::new(Line::from(title_spans))
                .style(Style::default().bg(theme::OVERLAY_BG)),
            Rect::new(inner.x, y, inner.width, 1),
        );
        y += 1;
        let msg_rect = Rect::new(inner.x, y, inner.width, msg_h as u16);
        if let Some(m) = self.commit_modal.as_mut() {
            m.msg_rect = msg_rect;
        }
        self.hit_regions.push(HitRegion {
            rect: msg_rect,
            id: HitId::CommitInput,
        });
        // 光标位置
        let mut cursor_line = 0usize;
        let mut cursor_col_chars = 0usize;
        let chars: Vec<char> = modal.message.chars().collect();
        let cur = modal.cursor.min(chars.len());
        for &ch in &chars[..cur] {
            if ch == '\n' {
                cursor_line += 1;
                cursor_col_chars = 0;
            } else {
                cursor_col_chars += 1;
            }
        }
        let msg_lines: Vec<&str> = modal.message.split('\n').collect();
        let line_offset = cursor_line.saturating_sub(msg_h.saturating_sub(1));
        let text_w = inner_w.saturating_sub(2).max(1);
        for vis in 0..msg_h {
            let idx = line_offset + vis;
            let ly = msg_rect.y + vis as u16;
            let content = if modal.message.is_empty() && idx == 0 {
                Line::from(vec![sp(
                    " 输入提交信息（支持多行，Enter 换行）",
                    theme::DIM,
                )])
            } else if let Some(line_text) = msg_lines.get(idx) {
                let lc: Vec<char> = line_text.chars().collect();
                let start_char = if idx == cursor_line && cursor_col_chars >= text_w {
                    cursor_col_chars + 1 - text_w
                } else {
                    0
                };
                let shown: String = lc.iter().skip(start_char).take(text_w).collect();
                Line::from(vec![sp(format!(" {}", shown), theme::BRIGHT)])
            } else {
                Line::from("")
            };
            frame.render_widget(
                Paragraph::new(content)
                    .style(Style::default().bg(theme::PANEL).fg(theme::BRIGHT)),
                Rect::new(inner.x, ly, inner.width, 1),
            );
        }
        if cursor_line >= line_offset && cursor_line < line_offset + msg_h {
            let before: String = chars[..cur]
                .iter()
                .rev()
                .take_while(|c| **c != '\n')
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect();
            let before_cols = display_width(&before);
            let visible_col = before_cols.saturating_sub(if before_cols >= text_w {
                before_cols + 1 - text_w
            } else {
                0
            });
            let cx = inner.x + 1 + visible_col.min(inner_w.saturating_sub(2)) as u16;
            let cy = msg_rect.y + (cursor_line - line_offset) as u16;
            self.input_cursor_pos = Some((cx, cy));
        }
        y += msg_h as u16;
        // 状态/错误行
        let status_line = if let Some(err) = &modal.error {
            Line::from(vec![sp(format!(" ✕ {}", truncate(err, inner_w.saturating_sub(3))), theme::RED)])
        } else if modal.submitting {
            Line::from(vec![sp(" 正在提交…", theme::YELLOW)])
        } else if modal.generating {
            Line::from(vec![sp(" 等待 AI 生成提交信息…（Esc 取消整个弹窗）", theme::YELLOW)])
        } else {
            Line::from(vec![sp(" 提示：先选择文件，再输入或生成提交信息后提交", theme::MUTED)])
        };
        frame.render_widget(
            Paragraph::new(status_line).style(Style::default().bg(theme::OVERLAY_BG)),
            Rect::new(inner.x, y, inner.width, 1),
        );
        y += 1;
        // 按钮行
        let btn_y = (y).min(inner.y + inner.height.saturating_sub(1));
        let buttons: Vec<(&str, &str, bool, bool)> = vec![
            ("all", " 全选 ", !all_selected && !modal.submitting, false),
            ("none", " 全不选 ", selected_count > 0 && !modal.submitting, false),
            ("ai", " AI 生成 ^G ", !modal.generating && !modal.submitting, false),
            ("submit", " 提交 ^S ", !modal.submitting && !modal.generating, false),
            ("cancel", " 取消 Esc ", true, true),
        ];
        let gap = 1u16;
        let widths: Vec<u16> = buttons
            .iter()
            .map(|(_, l, _, _)| (display_width(l) + 2) as u16)
            .collect();
        let total_w: u16 = widths.iter().sum::<u16>() + gap * (buttons.len() as u16 - 1);
        let mut bx = inner.x + inner.width.saturating_sub(total_w) / 2;
        for (i, (key, label, enabled, _)) in buttons.iter().enumerate() {
            let w = widths[i];
            let hovered = (*key == "all" && matches!(&self.hover, Some(HitId::CommitAll)))
                || (*key == "none" && matches!(&self.hover, Some(HitId::CommitNone)))
                || (*key == "ai" && matches!(&self.hover, Some(HitId::CommitAi)))
                || (*key == "submit" && matches!(&self.hover, Some(HitId::CommitSubmit)))
                || (*key == "cancel" && matches!(&self.hover, Some(HitId::CommitCancel)));
            let active = *enabled && (*key == "submit" || *key == "ai");
            let danger = *key == "cancel";
            if *enabled {
                self.draw_button(frame, bx, btn_y, w, label, active, danger, hovered);
            } else {
                frame.render_widget(
                    Paragraph::new(Line::from(vec![Span::styled(
                        fit(label, w as usize),
                        Style::default().fg(theme::DIM).bg(theme::OVERLAY_BG),
                    )])),
                    Rect::new(bx, btn_y, w, 1),
                );
            }
            let id = match *key {
                "all" => HitId::CommitAll,
                "none" => HitId::CommitNone,
                "ai" => HitId::CommitAi,
                "submit" => HitId::CommitSubmit,
                _ => HitId::CommitCancel,
            };
            if *enabled {
                self.hit_regions.push(HitRegion {
                    rect: Rect::new(bx, btn_y, w, 1),
                    id,
                });
            }
            bx += w + gap;
        }
    }

    fn draw_settings(&mut self, frame: &mut Frame, area: Rect) {
        let term_w = area.width.max(30);
        let term_h = area.height.max(10);
        let box_w = 28u16
            .max(((term_w as usize * 82) / 100).clamp(56, 104) as u16)
            .min(term_w.saturating_sub(2));
        let box_h = 12u16
            .max(((term_h as usize * 88) / 100).clamp(14, 24) as u16)
            .min(term_h.saturating_sub(2));
        let left = area.x + (term_w.saturating_sub(box_w)) / 2;
        let top = area.y + (term_h.saturating_sub(box_h)) / 2;
        let box_rect = Rect::new(left, top, box_w, box_h);
        self.settings.box_rect = box_rect;
        frame.render_widget(Clear, box_rect);
        let blk = block("设置 · repo-git-manager", theme::ACCENT, theme::OVERLAY_BG, BorderType::Double);
        let inner = blk.inner(box_rect);
        frame.render_widget(blk, box_rect);
        let inner_w = inner.width as usize;
        let inner_h = inner.height as usize;
        if inner_w < 12 || inner_h < 6 {
            return;
        }
        let config_path = crate::config::display_config_path();
        let summary = format!(" 配置：{} · 修改立即保存生效", config_path);
        frame.render_widget(
            Paragraph::new(Line::from(vec![sp_bold(
                truncate(&summary, inner_w),
                theme::BRIGHT,
            )]))
            .style(Style::default().bg(theme::OVERLAY_BG)),
            Rect::new(inner.x, inner.y, inner.width, 1),
        );
        let header = " 设置项（↑↓ 选择 · Enter 编辑/切换 · 模型列表通过 ACP 获取）";
        frame.render_widget(
            Paragraph::new(Line::from(vec![sp(truncate(header, inner_w), theme::MUTED)]))
                .style(Style::default().bg(theme::OVERLAY_BG)),
            Rect::new(inner.x, inner.y + 1, inner.width, 1),
        );
        let rows_y = inner.y + 2;
        let rows_h = inner_h.saturating_sub(5).max(1);
        self.settings.view_h = rows_h;
        let fields = SettingField::ALL;
        let max_scroll = fields.len().saturating_sub(rows_h);
        if self.settings.scroll > max_scroll {
            self.settings.scroll = max_scroll;
        }
        self.settings.max_scroll = max_scroll;
        let scroll = self.settings.scroll;
        let has_scrollbar = fields.len() > rows_h && inner.width > 4;
        let content_w = inner_w.saturating_sub(if has_scrollbar { 1 } else { 0 }).max(1);
        let label_w = 16usize.min(content_w.saturating_sub(6)).max(6);
        for vis in 0..rows_h {
            let idx = scroll + vis;
            let Some(&field) = fields.get(idx) else { break };
            let row_y = rows_y + vis as u16;
            let selected = idx == self.settings.selected;
            let hovered = matches!(&self.hover, Some(HitId::SettingsRow(i)) if *i == idx);
            let bg = if selected {
                theme::HOVER_BG
            } else if hovered {
                theme::PANEL
            } else {
                theme::OVERLAY_BG
            };
            let marker = if selected { "▸ " } else { "  " };
            let marker_color = if selected { theme::ACCENT } else { theme::DIM };
            let label = pad_right(field.label(), label_w);
            let value = self.setting_value(field);
            let hint = self.setting_hint(field);
            let mut spans: Vec<Span> = vec![
                sp_bg(marker, marker_color, bg),
                sp_bg(label, if selected { theme::BRIGHT } else { theme::TEXT }, bg),
                sp_bg("  ", theme::MUTED, bg),
            ];
            let used = 2 + label_w + 2;
            let avail = content_w.saturating_sub(used);
            let value_w = display_width(&value).min(avail.max(1));
            let value_text = fit(&truncate(&value, avail.max(1)), value_w.max(1));
            let value_color = match field {
                SettingField::DefaultDirtyOnly | SettingField::AutoRemote => {
                    if value == "开" { theme::GREEN } else { theme::MUTED }
                }
                _ => {
                    if selected { theme::ACCENT } else { theme::TEXT }
                }
            };
            spans.push(sp_bg(value_text, value_color, bg));
            let remaining = content_w.saturating_sub(used + value_w + 2);
            if remaining >= 6 {
                let htext = truncate(&hint, remaining);
                spans.push(sp_bg(format!("  {}", fit(&htext, remaining)), theme::MUTED, bg));
            }
            let line = Line::from(spans);
            frame.render_widget(
                Paragraph::new(line).style(Style::default().bg(bg)),
                Rect::new(inner.x, row_y, content_w as u16, 1),
            );
            self.hit_regions.push(HitRegion {
                rect: Rect::new(inner.x, row_y, inner.width, 1),
                id: HitId::SettingsRow(idx),
            });
        }
        if has_scrollbar {
            let track = Rect::new(
                inner.x + inner.width - 1,
                rows_y,
                1,
                rows_h as u16,
            );
            self.draw_scrollbar(
                frame,
                track,
                fields.len(),
                rows_h,
                scroll,
                ScrollArea::Settings,
                theme::OVERLAY_BG,
            );
        }
        // 底部提示行
        let hint_y = rows_y + rows_h as u16;
        let hint_text = if let Some(&field) = fields.get(self.settings.selected) {
            format!(
                " 当前项：{} · {}",
                field.label(),
                self.setting_hint(field)
            )
        } else {
            String::new()
        };
        frame.render_widget(
            Paragraph::new(Line::from(vec![sp(truncate(&hint_text, inner_w), theme::MUTED)]))
                .style(Style::default().bg(theme::OVERLAY_BG)),
            Rect::new(inner.x, hint_y.min(inner.y + inner.height - 1), inner.width, 1),
        );
        // 按钮行
        let btn_y = inner.y + inner.height.saturating_sub(1);
        let refresh_hover = matches!(&self.hover, Some(HitId::SettingsRefreshModels));
        let close_hover = matches!(&self.hover, Some(HitId::SettingsClose));
        let close_label = " 关闭 Esc ";
        let refresh_label = " 刷新模型 r ";
        let close_w = (display_width(close_label) + 2) as u16;
        let refresh_w = (display_width(refresh_label) + 2) as u16;
        let gap = 2u16;
        let total_w = refresh_w + gap + close_w;
        let mut bx = inner.x + inner.width.saturating_sub(total_w) / 2;
        if total_w <= inner.width {
            self.draw_button(frame, bx, btn_y, refresh_w, refresh_label, false, false, refresh_hover);
            self.hit_regions.push(HitRegion {
                rect: Rect::new(bx, btn_y, refresh_w, 1),
                id: HitId::SettingsRefreshModels,
            });
            bx += refresh_w + gap;
            self.draw_button(frame, bx, btn_y, close_w, close_label, false, true, close_hover);
            self.hit_regions.push(HitRegion {
                rect: Rect::new(bx, btn_y, close_w, 1),
                id: HitId::SettingsClose,
            });
        }
    }

    fn draw_picker(&mut self, frame: &mut Frame, area: Rect) {
        let Some(p) = self.picker.clone() else { return };
        let term_w = area.width.max(30);
        let term_h = area.height.max(10);
        let box_w = 28u16.max(96u16.min(term_w.saturating_sub(4)));
        let inner_w = box_w.saturating_sub(4) as usize;
        let visible_rows = p.items.len().clamp(1, 12);
        let box_h = 7u16.max(term_h.saturating_sub(2).min(visible_rows as u16 + 4));
        let left = (term_w.saturating_sub(box_w)) / 2;
        let top = (term_h.saturating_sub(box_h)) / 2;
        let box_rect = Rect::new(area.x + left, area.y + top, box_w, box_h);
        if let Some(pm) = self.picker.as_mut() {
            pm.box_rect = box_rect;
        }
        frame.render_widget(Clear, box_rect);
        let blk = block(&p.title, theme::ACCENT, theme::OVERLAY_BG, BorderType::Plain);
        let inner = blk.inner(box_rect);
        frame.render_widget(blk, box_rect);
        // 摘要
        let summary = fit(&format!(" {}", p.summary), inner.width as usize);
        frame.render_widget(
            Paragraph::new(Line::from(vec![Span::styled(
                summary,
                Style::default()
                    .fg(theme::ACCENT)
                    .bg(theme::PANEL_ALT)
                    .add_modifier(Modifier::BOLD),
            )]))
            .style(Style::default().bg(theme::PANEL_ALT)),
            Rect::new(inner.x, inner.y, inner.width, 1),
        );
        // 列表区域
        let list_y = inner.y + 1;
        let list_h = inner.height.saturating_sub(2) as usize;
        let list_rect = Rect::new(inner.x, list_y, inner.width, list_h as u16);
        let content_w = inner_w.saturating_sub(1);
        if p.items.is_empty() {
            let (text, color) = if p.loading {
                (" 正在加载…".to_string(), theme::YELLOW)
            } else {
                (format!(" {}", p.empty_text), theme::MUTED)
            };
            frame.render_widget(
                Paragraph::new(Line::from(vec![sp(truncate(&text, inner_w), color)]))
                    .style(Style::default().bg(theme::OVERLAY_BG)),
                Rect::new(list_rect.x, list_rect.y, inner.width, 1),
            );
        } else {
            let mut scroll = p.scroll;
            let h = list_h.max(1);
            if p.selected < scroll {
                scroll = p.selected;
            } else if p.selected >= scroll + h {
                scroll = p.selected + 1 - h;
            }
            let max_scroll = p.items.len().saturating_sub(h);
            if scroll > max_scroll {
                scroll = max_scroll;
            }
            if let Some(pm) = self.picker.as_mut() {
                pm.scroll = scroll;
                pm.list_height = h;
                pm.scroll_max = max_scroll;
            }
            let hover_idx = match &self.hover {
                Some(HitId::PickerItem(i)) => Some(*i),
                _ => None,
            };
            for vis in 0..h {
                let idx = scroll + vis;
                let Some(item) = p.items.get(idx) else { break };
                let is_sel = idx == p.selected;
                let is_hover = hover_idx == Some(idx);
                let bg = if is_sel && !item.disabled {
                    theme::CURSOR_BG
                } else if is_hover && !item.disabled {
                    theme::HOVER_BG
                } else {
                    theme::OVERLAY_BG
                };
                let marker = if is_sel && !item.disabled {
                    "▸ "
                } else if item.active {
                    "● "
                } else {
                    "  "
                };
                let marker_color = if is_sel && !item.disabled {
                    theme::BRIGHT
                } else if item.active {
                    theme::ACCENT
                } else {
                    theme::DIM
                };
                let hint_text = if item.disabled {
                    if item.reason.is_empty() { &item.hint } else { &item.reason }
                } else {
                    &item.hint
                };
                let hint_w = display_width(hint_text).min(content_w.saturating_sub(14).max(4));
                let label_w = content_w
                    .saturating_sub(2 + if hint_w > 0 { hint_w + 1 } else { 0 })
                    .max(4);
                let label = fit(&truncate(&item.label, label_w), label_w);
                let label_color = if item.disabled {
                    theme::DIM
                } else if is_sel {
                    theme::BRIGHT
                } else if item.active {
                    theme::ACCENT
                } else {
                    theme::TEXT
                };
                let mut spans: Vec<Span> = vec![
                    sp_bg(marker, marker_color, bg),
                    sp_bg(
                        label,
                        label_color,
                        bg,
                    ),
                ];
                if hint_w > 0 {
                    let htext = fit(&truncate(hint_text, hint_w), hint_w);
                    spans.push(sp_bg(" ", theme::MUTED, bg));
                    spans.push(sp_bg(htext, if item.disabled { theme::RED } else { theme::MUTED }, bg));
                }
                let line = Line::from(spans);
                let y = list_rect.y + vis as u16;
                frame.render_widget(
                    Paragraph::new(line).style(Style::default().bg(bg)),
                    Rect::new(list_rect.x, y, content_w as u16, 1),
                );
                self.hit_regions.push(HitRegion {
                    rect: Rect::new(list_rect.x, y, inner.width, 1),
                    id: HitId::PickerItem(idx),
                });
            }
            if inner.width > 0 {
                let track = Rect::new(inner.x + inner.width - 1, list_rect.y, 1, list_rect.height);
                self.draw_scrollbar(
                    frame,
                    track,
                    p.items.len(),
                    h,
                    scroll,
                    ScrollArea::Picker,
                    theme::OVERLAY_BG,
                );
            }
        }
        // 按钮栏
        let btn_y = inner.y + inner.height - 1;
        let mut bx = inner.x + 1;
        for btn in &p.buttons {
            let w = display_width(&btn.label) as u16 + 2;
            if bx + w > inner.x + inner.width {
                break;
            }
            let hovered = matches!(&self.hover, Some(HitId::PickerBtn(id)) if id == &btn.id);
            self.draw_button(frame, bx, btn_y, w, &btn.label, false, btn.danger, hovered);
            self.hit_regions.push(HitRegion {
                rect: Rect::new(bx, btn_y, w, 1),
                id: HitId::PickerBtn(btn.id.clone()),
            });
            bx += w + 1;
        }
    }

    fn draw_input(&mut self, frame: &mut Frame, rect: Rect) {
        let Some(input) = self.input.as_ref() else { return };
        let blk = block("输入", theme::ACCENT, theme::PANEL, BorderType::Plain);
        let inner = blk.inner(rect);
        frame.render_widget(blk, rect);
        let y = inner.y;
        let label = format!("{} ", input.label);
        let label_w = display_width(&label);
        let is_filter = matches!(input.purpose, crate::app::InputPurpose::Filter);
        let is_open_root = matches!(input.purpose, crate::app::InputPurpose::OpenRoot);
        let cancel_label = if is_filter { " 清除 Esc " } else { " 取消 Esc " };
        let confirm_label = if is_open_root { " 打开 Enter " } else { " 确认 Enter " };
        let confirm_w = display_width(confirm_label) + 1;
        let cancel_w = display_width(cancel_label) + 1;
        let btn_total = confirm_w + cancel_w;
        let value_x = inner.x + label_w as u16;
        let value_w = (inner.width as usize).saturating_sub(label_w + btn_total + 1);
        let show_text = if input.value.is_empty() {
            Span::styled(
                truncate(&input.placeholder, value_w),
                Style::default().fg(theme::DIM).bg(theme::PANEL),
            )
        } else {
            let chars: Vec<char> = input.value.chars().collect();
            let start = input.cursor.saturating_sub(value_w);
            let end = (start + value_w).min(chars.len());
            let slice: String = chars[start..end].iter().collect();
            Span::styled(slice, Style::default().fg(theme::BRIGHT).bg(theme::PANEL))
        };
        let line = Line::from(vec![
            Span::styled(
                label.clone(),
                Style::default().fg(theme::BRIGHT).bg(theme::PANEL),
            ),
            show_text,
        ]);
        frame.render_widget(
            Paragraph::new(line).style(Style::default().bg(theme::PANEL)),
            Rect::new(inner.x, y, value_x.saturating_sub(inner.x) + value_w as u16, 1),
        );
        // 光标位置
        let prefix_w: usize = if input.value.is_empty() {
            0
        } else {
            let chars: Vec<char> = input.value.chars().collect();
            let start = input.cursor.saturating_sub(value_w);
            let upto: String = chars[start..input.cursor.min(chars.len())].iter().collect();
            display_width(&upto)
        };
        let cx = (value_x + prefix_w as u16).min(value_x + value_w.saturating_sub(1) as u16);
        self.input_cursor_pos = Some((cx, y));
        // 按钮
        let confirm_x = inner.x + inner.width - btn_total as u16;
        let cancel_x = confirm_x + confirm_w as u16;
        let confirm_hover = matches!(&self.hover, Some(HitId::InputConfirm));
        let confirm_bg = if confirm_hover { theme::HOVER_ACCENT_BG } else { theme::ACCENT };
        let confirm_fg = if confirm_hover { theme::ACTIVE_TEXT } else { theme::BRIGHT };
        frame.render_widget(
            Paragraph::new(Line::from(vec![Span::styled(
                format!("{} ", confirm_label),
                Style::default()
                    .fg(confirm_fg)
                    .bg(confirm_bg)
                    .add_modifier(Modifier::BOLD),
            )])),
            Rect::new(confirm_x, y, confirm_w as u16, 1),
        );
        self.hit_regions.push(HitRegion {
            rect: Rect::new(confirm_x, y, confirm_w as u16, 1),
            id: HitId::InputConfirm,
        });
        let cancel_hover = matches!(&self.hover, Some(HitId::InputCancel));
        let cancel_bg = if cancel_hover { theme::HOVER_BUTTON_BG } else { theme::BUTTON_BG };
        frame.render_widget(
            Paragraph::new(Line::from(vec![Span::styled(
                format!("{} ", cancel_label),
                Style::default().fg(theme::BRIGHT).bg(cancel_bg),
            )])),
            Rect::new(cancel_x, y, cancel_w as u16, 1),
        );
        self.hit_regions.push(HitRegion {
            rect: Rect::new(cancel_x, y, cancel_w as u16, 1),
            id: HitId::InputCancel,
        });
    }

    fn draw_menu(&mut self, frame: &mut Frame, area: Rect) {
        let Some(menu) = self.menu.clone() else { return };
        let term_w = area.width.max(10);
        let term_h = area.height.max(8);
        let is_context = menu.kind == MenuKind::Context;
        let inner_w: usize;
        let box_w: u16;
        let box_h: u16;
        let mut lines: Vec<(Line<'static>, Option<(usize, bool)>, bool)> = Vec::new();
        // lines: (line, Some((entry_idx, selectable)), is_header_row)
        let max_label = menu
            .entries
            .iter()
            .filter(|e| matches!(e.kind, crate::app::EntryKind::Item))
            .map(|e| display_width(&e.label))
            .max()
            .unwrap_or(0)
            .max(8);
        let max_hint = menu
            .entries
            .iter()
            .filter(|e| matches!(e.kind, crate::app::EntryKind::Item))
            .map(|e| display_width(&e.hint))
            .max()
            .unwrap_or(0);
        if is_context {
            let summary_w = display_width(&menu.summary) + 2;
            let row_w = 2 + max_label + if max_hint > 0 { max_hint + 2 } else { 0 };
            let desired = 24usize.max(summary_w).max(row_w);
            let max_content = (term_w as usize).saturating_sub(6).max(20);
            let content = desired.min(max_content);
            inner_w = content;
            box_w = (content + 4) as u16;
        } else {
            let content_w = menu
                .entries
                .iter()
                .map(|e| {
                    2 + display_width(&e.label)
                        + if e.hint.is_empty() {
                            0
                        } else {
                            display_width(&e.hint) + 1
                        }
                })
                .max()
                .unwrap_or(16)
                .max(16);
            let max_content = (term_w as usize).saturating_sub(4).max(24);
            let width = 24usize
                .max((content_w + 4).min(max_content))
                .min(max_content.max(24));
            box_w = width as u16;
            inner_w = width.saturating_sub(4);
        }
        let row_count = if is_context {
            let display_rows = menu.entries.len().max(1);
            let visible = display_rows.min((term_h as usize).saturating_sub(5).max(1));
            box_h = (visible + 3) as u16;
            visible
        } else {
            let visible = menu.entries.len().max(1).min((term_h as usize).saturating_sub(3).max(1));
            box_h = (visible + 2) as u16;
            visible
        };
        let mut scroll = menu.scroll;
        if is_context {
            // 保证选中行可见
            let visible = row_count.max(1);
            if menu.selected < scroll {
                scroll = menu.selected;
            } else if menu.selected >= scroll + visible {
                scroll = menu.selected + 1 - visible;
            }
            let max_scroll = menu.entries.len().saturating_sub(visible);
            if scroll > max_scroll {
                scroll = max_scroll;
            }
        } else {
            let visible = row_count.max(1);
            if menu.selected < scroll {
                scroll = menu.selected;
            } else if menu.selected >= scroll + visible {
                scroll = menu.selected + 1 - visible;
            }
            let max_scroll = menu.entries.len().saturating_sub(visible);
            if scroll > max_scroll {
                scroll = max_scroll;
            }
        }
        let max_x = term_w.saturating_sub(box_w).saturating_sub(1).max(1);
        let max_y = term_h.saturating_sub(box_h).saturating_sub(1).max(1);
        let bx = menu.x.min(max_x).max(1);
        let by = menu.y.min(max_y).max(1);
        let box_rect = Rect::new(area.x + bx, area.y + by, box_w, box_h);
        if let Some(m) = self.menu.as_mut() {
            m.box_rect = box_rect;
            m.visible_rows = row_count;
            m.scroll = scroll;
        }
        frame.render_widget(Clear, box_rect);
        let blk = block(&menu.title, theme::ACCENT, theme::OVERLAY_BG, BorderType::Plain);
        let inner = blk.inner(box_rect);
        frame.render_widget(blk, box_rect);
        let mut y = inner.y;
        if is_context {
            let summary = fit(&format!(" {}", menu.summary), inner.width as usize);
            frame.render_widget(
                Paragraph::new(Line::from(vec![Span::styled(
                    summary,
                    Style::default()
                        .fg(theme::ACCENT)
                        .bg(theme::PANEL_ALT)
                        .add_modifier(Modifier::BOLD),
                )]))
                .style(Style::default().bg(theme::PANEL_ALT)),
                Rect::new(inner.x, y, inner.width, 1),
            );
            y += 1;
        }
        let visible = row_count;
        let content_w = inner.width.saturating_sub(1) as usize;
        let hover_idx = match &self.hover {
            Some(HitId::MenuItem(i)) => Some(*i),
            _ => None,
        };
        let mut drawn = 0usize;
        for (idx, entry) in menu.entries.iter().enumerate().skip(scroll) {
            if drawn >= visible {
                break;
            }
            let row_y = y + drawn as u16;
            match &entry.kind {
                crate::app::EntryKind::Header(label) => {
                    let prefix = format!(" ── {} ", label);
                    let fill = inner_w.saturating_sub(display_width(&prefix)).max(2);
                    let text = format!("{}{}", prefix, "─".repeat(fill));
                    frame.render_widget(
                        Paragraph::new(Line::from(vec![sp(truncate(&text, inner_w), theme::MUTED)]))
                            .style(Style::default().bg(theme::OVERLAY_BG)),
                        Rect::new(inner.x, row_y, inner.width, 1),
                    );
                }
                crate::app::EntryKind::Separator => {
                    frame.render_widget(
                        Paragraph::new(Line::from(vec![sp("─".repeat(inner_w), theme::BORDER)]))
                            .style(Style::default().bg(theme::OVERLAY_BG)),
                        Rect::new(inner.x, row_y, inner.width, 1),
                    );
                }
                crate::app::EntryKind::Item => {
                    let is_sel = idx == menu.selected && entry.enabled;
                    let is_hover = hover_idx == Some(idx) && entry.enabled;
                    let bg = if is_sel {
                        theme::CURSOR_BG
                    } else if is_hover {
                        theme::HOVER_BG
                    } else {
                        theme::OVERLAY_BG
                    };
                    let marker = if is_sel {
                        "▸ "
                    } else if entry.active {
                        "● "
                    } else {
                        "  "
                    };
                    let marker_color = if is_sel {
                        theme::BRIGHT
                    } else if entry.active {
                        theme::ACCENT
                    } else {
                        theme::DIM
                    };
                    let label_color = if !entry.enabled {
                        theme::DIM
                    } else if is_sel {
                        theme::BRIGHT
                    } else if entry.danger {
                        theme::RED
                    } else if entry.active {
                        theme::ACCENT
                    } else {
                        theme::TEXT
                    };
                    let hint_w = if max_hint > 0 {
                        max_hint.min(content_w.saturating_sub(10).max(4))
                    } else {
                        0
                    };
                    let label_w = content_w
                        .saturating_sub(2 + if hint_w > 0 { hint_w + 1 } else { 0 })
                        .max(4);
                    let label = fit(&truncate(&entry.label, label_w), label_w);
                    let mut spans: Vec<Span> = vec![
                        sp_bg(marker, marker_color, bg),
                        sp_bg(
                            label,
                            label_color,
                            bg,
                        ),
                    ];
                    if hint_w > 0 {
                        let htext = fit(&truncate(&entry.hint, hint_w), hint_w);
                        let hcolor = if entry.enabled {
                            theme::MUTED
                        } else {
                            theme::RED
                        };
                        spans.push(sp_bg(" ", theme::MUTED, bg));
                        spans.push(sp_bg(htext, hcolor, bg));
                    }
                    if is_sel {
                        for s in spans.iter_mut() {
                            s.style = s.style.add_modifier(Modifier::BOLD);
                        }
                    }
                    frame.render_widget(
                        Paragraph::new(Line::from(spans)).style(Style::default().bg(bg)),
                        Rect::new(inner.x, row_y, content_w as u16, 1),
                    );
                    self.hit_regions.push(HitRegion {
                        rect: Rect::new(inner.x, row_y, inner.width, 1),
                        id: HitId::MenuItem(idx),
                    });
                }
            }
            drawn += 1;
        }
        let _ = &mut lines;
        if menu.entries.len() > visible && inner.width > 0 {
            let track = Rect::new(
                inner.x + inner.width - 1,
                y,
                1,
                visible as u16,
            );
            self.draw_scrollbar(
                frame,
                track,
                menu.entries.len(),
                visible,
                scroll,
                ScrollArea::Menu,
                theme::OVERLAY_BG,
            );
        }
    }

    fn draw_toast(&mut self, frame: &mut Frame, area: Rect) {
        if self.input.is_some() { return; }
        let Some(toast) = self.toast.as_ref() else { return };
        let term_w = area.width.max(20);
        let term_h = area.height.max(8);
        let icon = if toast.color == theme::GREEN {
            "✓"
        } else if toast.color == theme::RED {
            "✕"
        } else if toast.color == theme::YELLOW {
            "!"
        } else {
            "•"
        };
        let max_text = (term_w as usize).saturating_sub(8).max(8);
        let msg = truncate(&toast.message, max_text);
        let box_w = (display_width(&msg) + 6).min(term_w as usize - 2).max(10) as u16;
        let box_h = 3u16;
        let x = term_w.saturating_sub(box_w).saturating_sub(1).max(1);
        let y = term_h.saturating_sub(2 + box_h + 1).max(1);
        let rect = Rect::new(area.x + x, area.y + y, box_w, box_h);
        let hovered = matches!(&self.hover, Some(HitId::Toast));
        let bg = if hovered { theme::HOVER_BG } else { theme::OVERLAY_BG };
        frame.render_widget(Clear, rect);
        let blk = Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(toast.color))
            .style(Style::default().bg(bg));
        let inner = blk.inner(rect);
        frame.render_widget(blk, rect);
        let text_w = box_w.saturating_sub(5) as usize;
        let line = Line::from(vec![
            sp(format!(" {}", icon), toast.color),
            sp(" ", theme::MUTED),
            sp_bold(fit(&truncate(&msg, text_w), text_w), theme::BRIGHT),
        ]);
        frame.render_widget(
            Paragraph::new(line).style(Style::default().bg(bg)),
            Rect::new(inner.x, inner.y, inner.width, 1),
        );
        self.hit_regions.push(HitRegion {
            rect,
            id: HitId::Toast,
        });
    }
}

fn sync_label(repo: &RepoInfo) -> String {
    let mut parts: Vec<String> = Vec::new();
    let changes = repo.change_total();
    if repo.dirty && changes > 0 {
        parts.push(format!("±{}", changes));
    }
    if repo.ahead > 0 {
        parts.push(format!("+{}", repo.ahead));
    }
    if repo.behind > 0 {
        parts.push(format!("-{}", repo.behind));
    }
    parts.join(" ")
}

fn action_availability_for(targets: &[RepoInfo], action: ActionId) -> (bool, String, String) {
    let mut applicable = 0usize;
    let mut reasons: Vec<String> = Vec::new();
    for repo in targets {
        match unavailable_reason(action, repo) {
            None => applicable += 1,
            Some(r) => {
                if !reasons.contains(&r) {
                    reasons.push(r);
                }
            }
        }
    }
    if applicable == 0 {
        let reason = if reasons.len() == 1 {
            reasons[0].clone()
        } else if reasons.len() > 1 {
            let first: Vec<String> = reasons.iter().take(2).cloned().collect();
            format!("无适用仓库（{}）", first.join("/"))
        } else {
            "不可用".to_string()
        };
        return (false, reason, String::new());
    }
    let hint = if applicable < targets.len() {
        format!("{}/{}", applicable, targets.len())
    } else {
        String::new()
    };
    (true, String::new(), hint)
}

fn diff_static_key(key: &str) -> &'static str {
    match key {
        "back" => "back",
        "prev" => "prev",
        "next" => "next",
        "pgup" => "pgup",
        "pgdn" => "pgdn",
        "top" => "top",
        "bottom" => "bottom",
        "more" => "more",
        _ => "back",
    }
}

fn help_static_key(key: &str) -> &'static str {
    match key {
        "close" => "close",
        "pgup" => "pgup",
        "pgdn" => "pgdn",
        "top" => "top",
        "bottom" => "bottom",
        "more" => "more",
        _ => "close",
    }
}

fn result_static_key(key: &str) -> &'static str {
    match key {
        "pgup" => "pgup",
        "pgdn" => "pgdn",
        "top" => "top",
        "bottom" => "bottom",
        "back" => "back",
        "more" => "more",
        _ => "back",
    }
}
