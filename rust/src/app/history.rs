use super::*;
use crate::history::{Operation, Plan};

#[derive(Clone, Copy, Debug)]
pub enum HistoryAction {
    View,
    Compare,
    Hash,
    Short,
    Subject,
    Write(Operation),
}

impl App {
    pub(super) fn history_menu(&mut self, mouse: Option<(usize, u16, u16)>) {
        use HistoryAction::*;
        use Operation::*;
        let Some(p) = self.picker.as_mut() else {
            return;
        };
        let PickerKind::History(index) = p.kind else {
            return;
        };
        if p.loading || p.loading_more || p.items.is_empty() {
            return;
        }
        let (x, y) = if let Some((slot, x, y)) = mouse {
            if p.scroll + slot >= p.items.len() {
                return;
            }
            p.selected = p.scroll + slot;
            (x, y)
        } else {
            p.reveal_selected();
            (
                p.box_rect.x + 4,
                p.box_rect.y + 2 + (p.selected - p.scroll) as u16,
            )
        };
        let item = &p.items[p.selected];
        let tip = p.selected == 0;
        let merge = p.merges.contains(&p.selected);
        let detached = p.targets[index].branch == "(detached)";
        let entry = |label: &str, hint: &str, action, reason: Option<&str>| {
            let danger = matches!(action, Write(op) if !op.needs_name());
            MenuEntry::item(
                label,
                reason.unwrap_or(hint),
                MenuAction::History(action),
                reason.is_none(),
                danger,
                false,
            )
        };
        let mut entries = vec![
            entry("查看提交 Diff", "Enter", View, None),
            entry(
                "与 HEAD 对比",
                "→ HEAD",
                Compare,
                tip.then_some("已是 HEAD"),
            ),
            MenuEntry::separator(),
            entry("复制完整哈希", "y", Hash, None),
            entry("复制短哈希", "", Short, None),
            entry("复制提交标题", "", Subject, None),
            MenuEntry::separator(),
        ];
        for (op, hint) in [
            (Branch, "不切换"),
            (Tag, "本地"),
            (Detach, "分离 HEAD"),
            (Revert, "Revert"),
            (CherryPick, "Cherry-pick"),
            (Soft, "保留暂存"),
            (Mixed, "保留文件"),
            (Hard, "覆盖文件"),
        ] {
            let reason = match op {
                Branch | Tag => None,
                _ if detached => Some("分离 HEAD"),
                Revert | CherryPick if merge => Some("合并提交"),
                Revert => None,
                _ if tip => Some("已是 HEAD"),
                _ => None,
            };
            if op == Soft {
                entries.push(MenuEntry::separator());
            }
            entries.push(entry(op.label(), hint, Write(op), reason));
        }
        self.toast = None;
        self.hover = None;
        self.menu = Some(MenuState {
            kind: MenuKind::Context,
            title: format!("提交操作 · {}", p.primary_path),
            summary: crate::text::truncate(&item.label, 56),
            selected: 0,
            scroll: 0,
            visible_rows: entries.len(),
            entries,
            x,
            y,
            box_rect: Rect::default(),
            ctx: None,
        });
    }

    pub(super) fn history_action(&mut self, action: HistoryAction) {
        use HistoryAction::*;
        let Some(p) = self.picker.as_ref() else {
            return;
        };
        let PickerKind::History(index) = p.kind else {
            return;
        };
        let Some(item) = p.items.get(p.selected).cloned() else {
            return;
        };
        let (short, subject) = item.label.split_once(' ').unwrap_or((&item.label, ""));
        match action {
            View => self.picker_confirm(),
            Compare => self.open_history_diff(index, item.value, Some(p.items[0].value.clone())),
            Hash => self.copy_with_toast(&item.value, "提交哈希"),
            Short => self.copy_with_toast(short, "短哈希"),
            Subject => self.copy_with_toast(subject, "提交标题"),
            Write(op) if op.needs_name() => {
                let label = format!("{} · {short} · {}", op.label(), p.primary_path);
                self.input = Some(InputState {
                    purpose: InputPurpose::HistoryName(op, Box::new(self.picker.take().unwrap())),
                    label,
                    placeholder: "请输入名称".into(),
                    value: String::new(),
                    cursor: 0,
                    error: None,
                    validate: None,
                });
            }
            Write(op) => self.confirm_history(op, String::new()),
        }
    }

    pub(super) fn submit_history_name(&mut self) {
        let Some(input) = self.input.as_ref() else {
            return;
        };
        let name = input.value.trim().to_owned();
        if let Some(error) = crate::actions::validate_branch_name(&name) {
            return self.set_input_error(&error.replace("分支名", "名称"));
        }
        let InputPurpose::HistoryName(op, picker) = self.input.take().unwrap().purpose else {
            return;
        };
        self.picker = Some(*picker);
        self.confirm_history(op, name);
    }

    fn confirm_history(&mut self, op: Operation, name: String) {
        let Some(p) = self.picker.take() else { return };
        let PickerKind::History(index) = p.kind else {
            return;
        };
        let plan = Plan {
            op,
            hash: p.items[p.selected].value.clone(),
            tip: p.items[0].value.clone(),
            name,
        };
        self.open_confirm(
            ActionId::HistoryWrite,
            String::new(),
            vec![p.targets[index].clone()],
            false,
        );
        self.confirm.as_mut().unwrap().history = Some(Box::new((p, plan)));
    }

    pub(super) fn execute_history(&mut self, plan: Plan, repo: RepoInfo) {
        self.begin_results(
            ActionId::HistoryWrite,
            format!("{} {}", plan.op.label(), &plan.hash[..8]),
            1,
        );
        self.set_status(&format!("正在执行 {}…", plan.op.label()), theme::YELLOW);
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let results = vec![plan.run(&repo)];
            let _ = tx.send(AppEvent::BatchDone { results });
        });
    }
}
