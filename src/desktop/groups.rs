//! One owned overlay. A name or multi-selection remains a draft until Apply.
use super::*;
use crate::theme::size;
use new_win::start::{
    groups::{Group, Panel},
    menu::Layout,
    search::Match,
};

#[derive(PartialEq, Eq)]
enum Mode {
    Browse,
    Rename,
    Add,
}

pub(super) struct GroupPanel {
    pub(super) source: u16,
    group: Group,
    creating: bool,
    large: bool,
    mode: Mode,
    page: usize,
    input: String,
    error: bool,
    matches: Vec<Match>,
    chosen: Vec<App>,
}

impl GroupPanel {
    fn new(source: u16, group: Group, large: bool) -> Self {
        Self {
            source,
            large,
            group,
            creating: false,
            mode: Mode::Browse,
            page: 0,
            input: String::new(),
            error: false,
            matches: Vec::new(),
            chosen: Vec::new(),
        }
    }

    fn panel(&self, layout: Layout) -> Panel {
        let count = self.group.members.len();
        let mut panel = Panel::for_icons(count, layout.width, self.large);
        if panel.height > layout.max_height && panel.columns >= 2 {
            // Keep the Add cell and page controls reachable on a short desktop.
            panel.per_page = panel.columns - 1;
            panel.pages = count.div_ceil(panel.per_page);
            panel.height = 64 + if self.large { 100 } else { 80 } + 36;
        }
        panel
    }
    fn capacity(&self, layout: Layout) -> usize {
        if self.mode == Mode::Add {
            ((layout.max_height - 128) / 36).clamp(1, 6) as usize
        } else {
            self.panel(layout).per_page
        }
    }
    fn pages(&self, layout: Layout) -> usize {
        if self.mode == Mode::Add {
            self.matches.len().div_ceil(self.capacity(layout)).max(1)
        } else {
            self.panel(layout).pages
        }
    }

    fn turn_page(&mut self, layout: Layout, delta: isize) -> bool {
        if self.mode == Mode::Rename || delta == 0 {
            return false;
        }
        let last = self.pages(layout).saturating_sub(1);
        let next = self.page.saturating_add_signed(delta).min(last);
        if next == self.page {
            return false;
        }
        self.page = next;
        true
    }

    pub fn visible<'a>(&'a self, menu: &'a Menu) -> Vec<&'a App> {
        let n = self.capacity(menu.layout);
        let start = n * self.page;
        if self.mode == Mode::Add {
            self.matches
                .iter()
                .skip(start)
                .take(n)
                .filter_map(|m| menu.catalog().get(m.index))
                .collect()
        } else {
            self.group.members.iter().skip(start).take(n).collect()
        }
    }

    pub fn render(&self, frame: &mut Frame, menu: &Menu, icons: &HashMap<String, Rc<Icon>>) {
        let uk = menu.settings.language == Language::Ukrainian;
        let tr = |en, ua| if uk { ua } else { en };
        let Some(source) = frame.controls.iter_mut().find(|c| c.id == self.source) else {
            return;
        };
        source.accent = true;
        let width = menu.layout.width;
        let panel = self.panel(menu.layout);
        let adding = self.mode == Mode::Add;
        let editing = self.mode == Mode::Rename;
        let w = if adding {
            376.min(width - 24)
        } else {
            panel.width
        };
        let h = if adding {
            128 + self.capacity(menu.layout) as i32 * 36
        } else {
            panel.height
        };
        let tile = source.bounds;
        let (x, y) = Panel {
            width: w,
            height: h,
            ..panel
        }
        .offset(width, tile);
        let pages = self.pages(menu.layout);
        let title = if !adding && !editing {
            self.group.name.clone()
        } else {
            String::new()
        };
        let footer = if pages > 1 {
            format!("{} / {pages}", self.page + 1)
        } else {
            String::new()
        };
        frame.overlay = Some(Overlay {
            rect: (x, y, w, h),
            title,
            footer,
            low: if adding { 41 } else { 0 },
            divider: 44,
            ..Default::default()
        });
        if self.error {
            frame.status = tr(
                "Choose a unique name, 1–64 characters.",
                "Унікальна назва має містити 1–64 символи.",
            )
            .into();
        }
        if adding || editing {
            let mut field = Control::new(
                INPUT,
                (20, 14, if adding { w - 40 } else { w - 112 }, 20),
                &self.input,
            );
            field.name = if adding {
                tr("Find apps", "Пошук програм")
            } else {
                tr("Group name", "Назва групи")
            }
            .into();
            frame.controls.push(field);
        }
        if adding {
            let accept = format!("{} ({})", tr("Add", "Додати"), self.chosen.len());
            let half = (w - 20 - size::FRAMES) / 2;
            let mut accept = Control::new(APPLY, (w - 10 - half, h - 43, half, 34), &accept);
            accept.accent = !self.chosen.is_empty();
            accept.kind = if accept.accent {
                Kind::Toggle
            } else {
                Kind::Frame
            };
            frame.controls.push(accept);
            let place = (10, h - 43, w - 20 - size::FRAMES - half, 34);
            let mut cancel = Control::new(DISMISS, place, tr("Cancel", "Скасувати"));
            cancel.kind = Kind::Frame;
            frame.controls.push(cancel);
        } else {
            let mut edit =
                Control::new(APPLY, (w - 72, 9, 30, 30), if editing { "✓" } else { "✎" });
            edit.name = if editing {
                tr("Apply", "Застосувати")
            } else {
                tr("Rename group", "Перейменувати групу")
            }
            .into();
            frame.controls.push(edit);
            let mut close = Control::new(DISMISS, (w - 38, 9, 30, 30), "×");
            close.name = if editing {
                tr("Cancel", "Скасувати")
            } else {
                tr("Close group", "Закрити групу")
            }
            .into();
            frame.controls.push(close);
        }
        let visible = self.visible(menu);
        let (cw, ch) = if self.large { (104, 100) } else { (88, 80) };
        let bounds = |n: usize| {
            (
                12 + cw * (n % panel.columns) as i32,
                52 + ch * (n / panel.columns) as i32,
                cw,
                ch,
            )
        };
        for (i, app) in visible.iter().enumerate() {
            let id = ITEM + i as u16;
            let mut c = Control::pin(id, bounds(i), app, menu.settings.language, icons);
            if adding {
                c.bounds = (10, 48 + i as i32 * 36, w - 20, 36);
                let member = self.group.members.iter().any(|m| m.id == app.id);
                let chosen = self.chosen.iter().any(|m| m.id == app.id);
                let from = menu
                    .settings
                    .pin_index(app)
                    .and_then(|n| menu.settings.pins.get(n));
                let extra = if member {
                    tr("in group", "у групі").to_owned()
                } else if let Some(pin) = from {
                    format!(
                        "{} {}",
                        tr("move from", "перенести з"),
                        pin.group()
                            .map_or(tr("Start", "«Пуску»"), |g| g.name.as_str())
                    )
                } else {
                    String::new()
                };
                c.accent = member || chosen;
                c.kind = Kind::Action(if c.accent { "\u{e73e}" } else { "\u{e710}" });
                c.text = format!("{}  {extra}", app.name);
                c.name = format!("{}{}", if c.accent { "✓  " } else { "" }, c.text);
            } else {
                c.kind = Kind::Tile;
                if !menu.catalog().available(app) {
                    c.text = format!("!  {}", app.name);
                    c.name = format!("{}, {}", app.name, tr("Unavailable", "Недоступно"));
                }
            }
            frame.controls.push(c);
        }
        if !adding && !editing {
            let mut add = Control::new(ADD, bounds(visible.len()), tr("Add", "Додати"));
            add.kind = Kind::Add;
            frame.controls.push(add);
        }
        if pages > 1 && !editing {
            let y = if adding { h - 77 } else { h - 38 };
            if self.page > 0 {
                frame
                    .controls
                    .push(Control::new(BACKWARD, (12, y, 32, 30), "‹"));
            }
            if self.page + 1 < pages {
                frame
                    .controls
                    .push(Control::new(FORWARD, (w - 44, y, 32, 30), "›"));
            }
        }
        if adding && visible.is_empty() {
            frame.status = tr("No matching apps", "Немає збігів").into();
        }
    }
}

impl Ui {
    pub(super) fn group_for(&self, id: u16) -> Option<&Group> {
        if !(FIRST..SORT).contains(&id) {
            return None;
        }
        match self.menu.slot((id - FIRST) as usize)? {
            Slot::Group(g) => Some(g),
            _ => None,
        }
    }

    pub(super) fn close_group(&mut self) {
        if let Some(panel) = self.group.take() {
            self.next_focus = Some(panel.source);
        }
    }

    pub(super) fn open_group(&mut self, id: u16) {
        // The panel owns a copy of the group's members. Opening it during
        // a refresh or save could leave obsolete rows after the reply.
        if self.busy() {
            return;
        }
        let Some(group) = self.group_for(id).cloned() else {
            return;
        };
        self.group = Some(GroupPanel::new(
            id,
            group,
            self.menu.settings.appearance.large,
        ));
        self.next_focus = Some(ITEM);
    }

    pub(super) fn group_input(&mut self) {
        let Some(panel) = &mut self.group else {
            return;
        };
        let text = self.window.text(INPUT);
        if text == panel.input {
            return;
        }
        panel.input = text;
        panel.error = false;
        if panel.mode == Mode::Add {
            panel.page = 0;
            panel.matches = self.menu.catalog().search(&panel.input);
        }
    }

    fn rename_group(&mut self) {
        let Some(panel) = &mut self.group else {
            return;
        };
        panel.mode = Mode::Rename;
        panel.input = panel.group.name.clone();
        self.next_focus = Some(INPUT);
    }

    pub(super) fn new_group(&mut self, id: u16, app: &App) {
        let settings = &self.menu.settings;
        let base = if settings.language == Language::Ukrainian {
            "Нова група"
        } else {
            "New group"
        };
        let name = settings.next_name(base);
        if let Some((draft, key)) = settings.create_group(app, &name)
            && let Some(group) = draft.group(key)
        {
            let mut panel = GroupPanel::new(id, group.clone(), settings.appearance.large);
            panel.creating = true;
            self.group = Some(panel);
            self.rename_group();
        }
    }

    fn add_members(&mut self) {
        let Some(panel) = &mut self.group else {
            return;
        };
        panel.input.clear();
        panel.mode = Mode::Add;
        panel.page = 0;
        panel.matches = self.menu.catalog().search("");
        panel.chosen.clear();
        self.next_focus = Some(INPUT);
    }

    fn apply_group(&mut self) {
        let Some(panel) = &mut self.group else {
            return;
        };
        let settings = &self.menu.settings;
        let next = match panel.mode {
            Mode::Browse => {
                self.rename_group();
                return;
            }
            Mode::Rename if panel.creating => settings
                .create_group(&panel.group.members[0], &panel.input)
                .map(|(s, _)| s),
            Mode::Rename => settings.renamed(panel.group.id, &panel.input),
            Mode::Add if panel.chosen.is_empty() => {
                self.group_back();
                return;
            }
            Mode::Add => settings.add_to(panel.group.id, &panel.chosen),
        };
        if let Some(data) = next {
            let key = panel.group.id;
            let status = if panel.creating {
                Notice::GroupCreated
            } else {
                Notice::GroupChanged
            };
            self.close_group();
            self.reopen_group = Some(key);
            self.save(data, status);
            if !self.saving {
                self.reopen_group = None;
            }
        } else {
            panel.error = true;
            self.next_focus = Some(INPUT);
        }
    }

    pub(super) fn group_back(&mut self) {
        let Some(panel) = &mut self.group else {
            return;
        };
        if panel.creating || panel.mode == Mode::Browse {
            self.close_group();
            return;
        }
        self.next_focus = Some(if panel.mode == Mode::Add {
            panel.page = 0;
            ADD
        } else {
            APPLY
        });
        panel.mode = Mode::Browse;
        panel.error = false;
        panel.chosen.clear();
    }

    pub(super) fn scroll_group(&mut self, delta: isize) {
        if self.busy() {
            return;
        }
        let Some(panel) = &mut self.group else {
            return;
        };
        if panel.turn_page(self.menu.layout, delta) {
            // A wheel turn reuses items and can hide the focused page button.
            let focus = self.next_focus.unwrap_or_else(|| self.window.focus_id());
            if (ITEM..LIMIT).contains(&focus)
                || (focus == BACKWARD && panel.page == 0)
                || (focus == FORWARD && panel.page + 1 == panel.pages(self.menu.layout))
            {
                self.next_focus = Some(PANEL);
            }
        }
    }

    pub(super) fn group_action(&mut self, id: u16) {
        if self.busy() {
            return;
        }
        let Some(panel) = &mut self.group else {
            return;
        };
        match id {
            DISMISS => self.group_back(),
            APPLY => self.apply_group(),
            ADD if panel.mode == Mode::Browse => self.add_members(),
            BACKWARD | FORWARD => {
                let delta = if id == FORWARD { 1 } else { -1 };
                if panel.turn_page(self.menu.layout, delta) {
                    self.next_focus = Some(if panel.mode == Mode::Add { INPUT } else { ITEM });
                }
            }
            ITEM..LIMIT => {
                let Some(&app) = panel.visible(&self.menu).get(usize::from(id - ITEM)) else {
                    return;
                };
                let app = app.clone();
                match panel.mode {
                    Mode::Browse if self.menu.catalog().available(&app) => self.launch(app),
                    Mode::Browse => self.notice = Notice::Unavailable,
                    Mode::Rename => {}
                    Mode::Add if !panel.group.members.iter().any(|m| m.id == app.id) => {
                        if let Some(i) = panel.chosen.iter().position(|m| m.id == app.id) {
                            panel.chosen.remove(i);
                        } else {
                            panel.chosen.push(app);
                        }
                    }
                    Mode::Add => {}
                }
            }
            _ => {}
        }
    }

    pub(super) fn group_context(&mut self, id: u16) -> Result<()> {
        let uk = self.menu.settings.language == Language::Ukrainian;
        let tr = |en, ua| if uk { ua } else { en };
        let state = &self.menu.settings;
        if let Some(group) = self.group_for(id) {
            let key = group.id;
            let Some(index) = state.group_index(key) else {
                return Ok(());
            };
            let name = Row {
                title: true,
                enabled: false,
                ..Row::command(0, &group.name, "")
            };
            let mut rows = vec![
                name,
                Row::line(),
                Row::command(1, tr("Open", "Відкрити"), "\u{e838}"),
                Row::command(2, tr("Rename", "Перейменувати"), "\u{e8ac}"),
                Row::command(3, tr("Add apps", "Додати програми"), "\u{e710}"),
                Row::line(),
                Row::command(7, tr("Move…", "Перемістити…"), "\u{e7c2}"),
            ];
            if index > 0 {
                let label = tr("Move earlier", "Перемістити раніше");
                rows.push(Row::command(4, label, "\u{e72b}"));
            }
            if index + 1 < state.pins.len() {
                let label = tr("Move later", "Перемістити далі");
                rows.push(Row::command(5, label, "\u{e72a}"));
            }
            rows.push(Row::command(6, tr("Ungroup", "Розгрупувати"), "\u{f007}"));
            let choice = self.tile_menu(id, rows)?;
            let state = &self.menu.settings;
            match choice {
                1 => self.open_group(id),
                2 => {
                    self.open_group(id);
                    self.rename_group();
                }
                3 => {
                    self.open_group(id);
                    self.add_members();
                }
                7 => {
                    self.close_group();
                    self.begin_move(id);
                }
                choice @ (4 | 5) => {
                    if let Some(next) =
                        state.move_pin(index, if choice == 4 { index - 1 } else { index + 1 })
                    {
                        self.close_group();
                        self.save(next, Notice::Moved);
                    }
                }
                6 => {
                    if let Some(next) = state.ungroup(key) {
                        self.close_group();
                        self.save(next, Notice::Ungrouped);
                    }
                }
                _ => {}
            }
        } else if let Some(panel) = &self.group
            && panel.mode == Mode::Browse
            && (ITEM..LIMIT).contains(&id)
        {
            let key = panel.group.id;
            let pos = panel.page * panel.capacity(self.menu.layout) + usize::from(id - ITEM);
            let Some(app) = &panel.group.members.get(pos).cloned() else {
                return Ok(());
            };
            let source = shell::source(app);
            let taskbar = self.taskbar_command(app);
            let mut rows = self.menu_head(app);
            rows.extend(self.source_rows(source.as_ref()));
            rows.push(Row::line());
            let label = tr("Take out of group", "Винести з групи");
            rows.push(Row::command(1, label, "\u{f007}"));
            if pos > 0 {
                let label = tr("Move earlier", "Перемістити раніше");
                rows.push(Row::command(3, label, "\u{e72b}"));
            }
            if pos + 1 < panel.group.members.len() {
                let label = tr("Move later", "Перемістити далі");
                rows.push(Row::command(4, label, "\u{e72a}"));
            }
            rows.extend(taskbar.map(|(add, label)| {
                let mark = if add { "\u{e718}" } else { "\u{e77a}" };
                Row::command(5, label, mark)
            }));
            let label = tr("Unpin from Start", "Відкріпити від меню «Пуск»");
            rows.push(Row::command(2, label, "\u{e77a}"));
            let removal = source::removal(app, source.as_ref());
            rows.extend(self.removal_rows(removal.as_ref()));
            let choice = self.tile_menu(id, rows)?;
            if let Some(removal) = removal.filter(|_| choice as u16 == source::REMOVAL) {
                self.remove_program(removal);
                return Ok(());
            }
            let state = &self.menu.settings;
            if let Some((add, _)) = taskbar.filter(|_| choice == 5) {
                self.change_taskbar(app.clone(), add);
                return Ok(());
            }
            if matches!(choice as u16, source::ELEVATED | source::LOCATION) {
                self.source_command(choice as u16, app, source);
                return Ok(());
            }
            let next = match choice {
                1 => state.extract(key, pos),
                2 => Some(state.toggled(app)),
                3 => state.move_member(key, pos, -1),
                4 => state.move_member(key, pos, 1),
                _ => None,
            };
            if let Some(next) = next {
                self.close_group();
                if next.group(key).is_some() {
                    self.reopen_group = Some(key);
                }
                self.save(
                    next,
                    if choice == 2 {
                        Notice::Unpinned
                    } else {
                        Notice::Moved
                    },
                );
                if !self.saving {
                    self.reopen_group = None;
                }
            }
        }
        Ok(())
    }

    pub(super) fn group_key(&mut self, key: VIRTUAL_KEY, id: u16, shift: bool) -> Result<bool> {
        let Some(panel) = &self.group else {
            return Ok(false);
        };
        match key {
            VK_ESCAPE => self.group_back(),
            VK_TAB => self.window.tab(shift),
            VK_RETURN if id == INPUT => self.apply_group(),
            VK_RETURN | VK_SPACE if id != INPUT => self.group_action(id),
            VK_PRIOR | VK_NEXT => {
                self.group_action(if key == VK_PRIOR { BACKWARD } else { FORWARD })
            }
            VK_APPS | VK_F10 if key == VK_APPS || shift => self.group_context(id)?,
            VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN if id != INPUT || key == VK_DOWN => {
                let step = if panel.mode == Mode::Add {
                    1
                } else {
                    panel.panel(self.menu.layout).columns
                };
                let order: Vec<_> = self
                    .window
                    .order
                    .iter()
                    .copied()
                    .filter(|&c| c >= ITEM || c == ADD)
                    .collect();
                if !order.is_empty() {
                    let pos = order.iter().position(|&n| n == id);
                    let offset = match key {
                        VK_LEFT => -1,
                        VK_RIGHT => 1,
                        VK_UP => -(step as isize),
                        _ => step as isize,
                    };
                    let next =
                        pos.map_or(0, |p| p.saturating_add_signed(offset).min(order.len() - 1));
                    self.window.focus(order[next]);
                }
            }
            _ => return Ok(false),
        }
        self.redraw()?;
        Ok(true)
    }
}

#[cfg(test)]
#[test]
fn pending_group_change_does_not_leave_an_older_member_at_the_same_position() -> Result<()> {
    use new_win::start::groups::Pin;
    let first = App {
        id: "a".into(),
        name: "Alpha".into(),
    };
    let second = App {
        id: "b".into(),
        name: "Beta".into(),
    };
    let mut ui = Ui::new()?;
    ui.icon_request = true;
    ui.menu
        .replace_catalog(Index::new(vec![first.clone(), second.clone()]));
    ui.menu.settings.pins = vec![Pin::Group(Group {
        id: 1,
        name: "Tools".into(),
        members: vec![first.clone(), second.clone()],
    })];
    ui.snapshot.settings = ui.menu.settings.clone();
    ui.redraw()?;
    let saved = Snapshot {
        settings: ui.menu.settings.toggled(&first),
        ..Snapshot::default()
    };
    // The first item is being unpinned. The old tile can still receive input.
    ui.loading = true;
    ui.act(FIRST);
    assert!(ui.group.is_none());
    ui.loading = false;
    ui.saving = true;
    ui.act(FIRST);
    ui.receive(Reply::Saved(Ok(saved), Notice::Unpinned));
    if let Some(panel) = &ui.group {
        assert_eq!(Some(&panel.group), ui.menu.settings.group(1));
    } else {
        ui.act(FIRST);
    }
    assert_eq!(ui.group.as_ref().unwrap().visible(&ui.menu), vec![&second]);
    assert!(!ui.launching && !ui.saving);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use new_win::start::groups::Pin;

    fn paged_group() -> Result<Ui> {
        let mut ui = Ui::new()?;
        ui.icon_request = true;
        ui.menu.resize(Layout::fit(664, 448));
        ui.menu.settings.pins = vec![Pin::Group(Group {
            id: 1,
            name: "Tools".into(),
            members: (0..17)
                .map(|i| App {
                    id: i.to_string(),
                    name: format!("Tool {i:02}"),
                })
                .collect(),
        })];
        ui.open_group(FIRST);
        Ok(ui)
    }

    #[test]
    fn group_paging_preserves_focus_at_edges_and_while_renaming() -> Result<()> {
        let mut ui = paged_group()?;
        ui.next_focus = Some(ITEM + 1);
        ui.scroll_group(-1);
        ui.group_action(BACKWARD);
        assert_eq!(ui.next_focus, Some(ITEM + 1));
        ui.scroll_group(2);
        assert_eq!(ui.group.as_ref().unwrap().page, 2);
        assert_eq!(ui.next_focus, Some(PANEL));
        ui.next_focus = Some(ITEM + 1);
        ui.scroll_group(1);
        ui.group_action(FORWARD);
        assert_eq!(ui.next_focus, Some(ITEM + 1));
        ui.group_action(BACKWARD);
        assert_eq!(ui.group.as_ref().unwrap().page, 1);
        assert_eq!(ui.next_focus, Some(ITEM));

        ui.next_focus = Some(FORWARD);
        ui.scroll_group(1);
        assert_eq!(ui.next_focus, Some(PANEL));
        ui.next_focus = Some(BACKWARD);
        ui.scroll_group(-2);
        assert_eq!(ui.next_focus, Some(PANEL));
        ui.group_action(FORWARD);
        ui.rename_group();
        ui.scroll_group(-1);
        ui.group_action(FORWARD);
        assert_eq!(ui.group.as_ref().unwrap().page, 1);
        assert_eq!(ui.next_focus, Some(INPUT));
        let first = ui.group.as_ref().unwrap().visible(&ui.menu)[0].id.clone();
        ui.group_action(DISMISS);
        let panel = ui.group.as_ref().unwrap();
        assert!(panel.mode == Mode::Browse);
        assert_eq!(panel.page, 1);
        assert_eq!(panel.visible(&ui.menu)[0].id, first);
        assert_eq!(ui.next_focus, Some(APPLY));
        Ok(())
    }

    #[test]
    fn picker_wheel_clears_reused_rows_but_keeps_input_and_selection() -> Result<()> {
        let mut ui = paged_group()?;
        ui.menu.replace_catalog(Index::new(
            (0..14)
                .map(|i| App {
                    id: format!("new-{i}"),
                    name: format!("New {i:02}"),
                })
                .collect(),
        ));
        ui.group_action(ADD);
        ui.scroll_group(1);
        assert_eq!(ui.group.as_ref().unwrap().page, 1);
        assert_eq!(ui.next_focus, Some(INPUT));
        ui.next_focus = Some(ITEM);
        ui.group_action(ITEM);
        let chosen = ui.group.as_ref().unwrap().chosen.clone();
        assert_eq!(chosen.len(), 1);
        ui.scroll_group(1);
        assert_eq!(ui.group.as_ref().unwrap().page, 2);
        assert_eq!(ui.next_focus, Some(PANEL));
        assert_eq!(ui.group.as_ref().unwrap().chosen, chosen);
        ui.group_action(BACKWARD);
        assert_eq!(ui.next_focus, Some(INPUT));
        ui.group_action(DISMISS);
        let panel = ui.group.as_ref().unwrap();
        assert_eq!(panel.page, 0);
        assert!(panel.chosen.is_empty());
        assert_eq!(ui.next_focus, Some(ADD));
        Ok(())
    }

    #[test]
    #[ignore = "native Start focus and wheel messages on a separate test desktop"]
    fn live_search_group_wheel_waits_for_an_explicit_member_choice() -> Result<()> {
        let mut ui = paged_group()?;
        ui.redraw()?;
        ui.window.show();
        ui.window.focus(ITEM + 1);
        assert_eq!(ui.window.focus_id(), ITEM + 1);
        let wheel = |ui: &mut Ui, delta: i16| {
            ui.dispatch(&MSG {
                hwnd: ui.window.child(ui.window.focus_id()),
                message: WM_MOUSEWHEEL,
                wParam: WPARAM((delta as u16 as usize) << 16),
                ..Default::default()
            })
        };
        let key = |ui: &mut Ui, key: VIRTUAL_KEY| {
            let _keys = crate::test_input::Keys::plain()?;
            ui.dispatch(&MSG {
                hwnd: ui.window.child(ui.window.focus_id()),
                message: WM_KEYDOWN,
                wParam: WPARAM(key.0 as usize),
                ..Default::default()
            })
        };
        wheel(&mut ui, 120)?;
        assert_eq!(ui.window.focus_id(), ITEM + 1);
        wheel(&mut ui, -120)?;
        assert_eq!(ui.group.as_ref().unwrap().page, 1);
        assert!(ui.window.order.contains(&(ITEM + 1)));
        // The test has no launchable apps, even if focus regresses.
        assert!(ui.menu.catalog().get(0).is_none());
        for action in [VK_RETURN, VK_SPACE] {
            assert_eq!(ui.window.focus_id(), PANEL);
            key(&mut ui, action)?;
            assert_eq!(ui.window.focus_id(), PANEL);
            assert_eq!(ui.group.as_ref().unwrap().page, 1);
            assert!(!ui.launching);
            assert_ne!(ui.notice, Notice::Unavailable);
        }
        key(&mut ui, VK_DOWN)?;
        assert_eq!(ui.window.focus_id(), ITEM);
        ui.window.focus(APPLY);
        key(&mut ui, VK_RETURN)?;
        assert_eq!(ui.window.focus_id(), INPUT);
        key(&mut ui, VK_ESCAPE)?;
        assert_eq!(ui.group.as_ref().unwrap().page, 1);
        assert_eq!(ui.window.focus_id(), APPLY);
        assert!(!ui.launching && !ui.saving);
        key(&mut ui, VK_DOWN)?;
        assert_eq!(ui.window.focus_id(), ITEM);
        key(&mut ui, VK_PRIOR)?;
        assert_eq!(ui.group.as_ref().unwrap().page, 0);
        assert_eq!(ui.window.focus_id(), ITEM);
        for (arrow, delta, end) in [(FORWARD, -240, 2), (BACKWARD, 240, 0)] {
            ui.window.focus(arrow);
            assert_eq!(ui.window.focus_id(), arrow);
            wheel(&mut ui, delta)?;
            assert_eq!(ui.group.as_ref().unwrap().page, end);
            assert!(!ui.window.order.contains(&arrow));
            assert_eq!(ui.window.focus_id(), PANEL);
        }
        key(&mut ui, VK_TAB)?;
        assert_eq!(ui.window.focus_id(), APPLY);
        ui.window.focus(PANEL);
        ui.window.tab(true);
        assert_eq!(ui.window.focus_id(), FORWARD);
        Ok(())
    }

    #[test]
    fn group_and_picker_fit_short_work_areas_without_losing_members() {
        let members: Vec<_> = (0..17)
            .map(|i| App {
                id: i.to_string(),
                name: format!("App {i:02}"),
            })
            .collect();
        let group = Group {
            id: 1,
            name: "Test".into(),
            members: members.clone(),
        };
        for (width, height) in [
            (280, 248),
            (320, 248),
            (496, 259),
            (640, 260),
            (640, 299),
            (640, 424),
        ] {
            for large in [false, true] {
                let mut settings = Settings::default();
                settings.appearance.large = large;
                settings.pins.push(Pin::Group(group.clone()));
                let mut menu = Menu::new(Layout::fit(width + 24, height + 24), settings);
                menu.replace_catalog(Index::new(members.clone()));
                for mode in [Mode::Browse, Mode::Add] {
                    let mut panel = GroupPanel::new(FIRST, group.clone(), large);
                    panel.mode = mode;
                    panel.matches = menu.catalog().search("");
                    let mut seen = Vec::new();
                    for page in 0..panel.pages(menu.layout) {
                        panel.page = page;
                        let mut frame = Frame::build(&menu, 96, Notice::Idle, &Default::default());
                        panel.render(&mut frame, &menu, &Default::default());
                        let (x, _, w, h) = frame.overlay.unwrap().rect;
                        assert!(
                            x >= 0 && x + w <= width && h <= height,
                            "{width}x{height}, {w}x{h}"
                        );
                        for c in frame.controls.iter().filter(|c| c.id > PANEL) {
                            let (left, top, cw, ch) = c.bounds;
                            assert!(left >= 0 && top >= 0 && left + cw <= w && top + ch <= h);
                        }
                        seen.extend(panel.visible(&menu).into_iter().cloned());
                    }
                    assert_eq!(seen, members);
                }
            }
        }
    }
}
