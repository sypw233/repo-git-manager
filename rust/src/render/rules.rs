use super::*;
use crate::app::{InputPurpose, RuleInput};

impl App {
    pub(super) fn draw_rule_editor(&mut self, frame: &mut Frame, area: Rect) {
        let Some(input) = &self.input else { return };
        let InputPurpose::RepoRule(editor) = &input.purpose else {
            return;
        };
        let rect = centered(area, 76, 9);
        clear_popup(frame, rect);
        let border = block(
            &input.label,
            theme::ACCENT,
            theme::OVERLAY_BG,
            BorderType::Rounded,
        );
        let inner = border.inner(rect);
        frame.render_widget(border, rect);
        let x = inner.x + 1;
        let width = inner.width - 2;
        let templates = &self.config.repo_rules;
        let mode = match editor {
            RuleInput::Template(index) => &templates[*index].name,
            _ => "自定义",
        };
        if !templates.is_empty() {
            let button = Rect::new(x, inner.y, width, 1);
            let label = format!("F2 切换 · {mode}");
            self.draw_button(
                frame,
                button,
                &label,
                false,
                false,
                self.hover == Some(HitId::RuleTemplate),
            );
            self.hit_regions.push(HitRegion {
                rect: button,
                id: HitId::RuleTemplate,
            });
        } else {
            frame.render_widget(
                Line::from(sp("* 任意长度  ? 单个字符", theme::MUTED)),
                inner,
            );
        }

        let (fields, hint) = match editor {
            RuleInput::Manual {
                other,
                keep_focused,
            } => {
                let (pattern, keep) = if *keep_focused {
                    (other, &input.value)
                } else {
                    (&input.value, other)
                };
                let fields = vec![
                    ("匹配", pattern, !keep_focused, HitId::RuleMatch),
                    ("保留", keep, *keep_focused, HitId::RuleKeep),
                ];
                (
                    fields,
                    "Tab 切换输入框 · 匹配范围外的仓库照常显示".to_owned(),
                )
            }
            RuleInput::Template(index) => {
                let template = &templates[*index];
                let preview = format!("匹配 {}   保留 {}", template.pattern, template.keep);
                let hint = if input.value.trim().is_empty() {
                    preview
                } else {
                    preview.replace("{value}", input.value.trim())
                };
                (vec![("参数", &input.value, true, HitId::RuleKeep)], hint)
            }
        };
        for (i, (label, value, focused, id)) in fields.iter().enumerate() {
            let y = inner.y + 1 + i as u16;
            let color = if *focused {
                theme::ACCENT
            } else {
                theme::MUTED
            };
            frame.render_widget(Line::from(sp(*label, color)), Rect::new(x, y, 4, 1));
            let field = Rect::new(x + 5, y, width - 5, 1);
            let text = if *focused {
                let (slice, col) = input_window(value, input.cursor, field.width as usize);
                self.input_cursor_pos = Some((field.x + col as u16, y));
                slice
            } else {
                value.as_str()
            };
            frame.render_widget(
                Paragraph::new(text).style(Style::default().bg(theme::PANEL).fg(theme::BRIGHT)),
                field,
            );
            self.hit_regions.push(HitRegion {
                rect: Rect::new(x, y, width, 1),
                id: id.clone(),
            });
        }
        let hint_y = inner.y + 1 + fields.len() as u16;
        let color = if input.error.is_some() {
            theme::RED
        } else {
            theme::MUTED
        };
        let hint = input.error.as_ref().unwrap_or(&hint);
        for (i, line) in wrap_text(hint, width as usize)
            .into_iter()
            .take(2)
            .enumerate()
        {
            frame.render_widget(
                Line::from(sp(line, color)),
                Rect::new(x, hint_y + i as u16, width, 1),
            );
        }
        let mut bx = x;
        for (id, label, short) in [
            (HitId::InputConfirm, "确认 Enter", "确认"),
            (HitId::RuleClear, "清除 Ctrl+R", "清除"),
            (HitId::InputCancel, "取消 Esc", "取消"),
        ] {
            let label = if width < 40 { short } else { label };
            let button = Rect::new(bx, inner.bottom() - 1, display_width(label) as u16 + 2, 1);
            self.draw_button(
                frame,
                button,
                label,
                id == HitId::InputConfirm,
                false,
                self.hover.as_ref() == Some(&id),
            );
            self.hit_regions.push(HitRegion { rect: button, id });
            bx += button.width + 1;
        }
    }
}
