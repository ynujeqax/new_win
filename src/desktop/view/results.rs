use super::*;
use crate::desktop::icon_id;
use new_win::{
    native::tasks::AppKey,
    start::{App, commands::Command, search::retyped, timer},
};

pub(crate) struct Presentation {
    pub caption: Option<Control>,
    pub divider: Option<(i32, i32, i32)>,
    pub headings: Vec<(Bounds, String)>,
    pub status: Bounds,
}

/// Our own programs have the marks that `Painter::pin_icon` turns into their icons.
pub(super) fn glyph(cmd: Command) -> &'static str {
    match cmd {
        Command::Processes => "\u{e9d9}",
        Command::Files => "\u{e8b7}",
        Command::Winver => "\u{e756}",
        Command::Display => "\u{e7f4}",
        Command::AdvancedDisplay => "\u{f009}",
        Command::NightLight => "\u{e708}",
        Command::WirelessDisplay => "\u{ebc6}",
        Command::Sound => "\u{e767}",
        Command::AudioDevices => "\u{e7f5}",
        Command::MicrophonePrivacy => "\u{e720}",
        Command::Network => "\u{e774}",
        Command::Devices | Command::SystemInformation => "\u{eea1}",
        Command::Credentials => "\u{e8d7}",
        Command::Languages => "\u{f2b7}",
        Command::DateTime => "\u{ec92}",
        Command::Personalization => "\u{eb9f}",
        Command::Multitasking => "\u{e89f}",
        Command::Notifications => "\u{ea8f}",
        Command::Taskbar => "\u{e8a9}",
        Command::About => "\u{e946}",
        Command::Wifi => "\u{e701}",
        Command::Bluetooth => "\u{e702}",
        Command::Vpn => "\u{e83d}",
        Command::Proxy => "\u{e968}",
        Command::Location => "\u{e707}",
        Command::Printers => "\u{e749}",
        Command::Mouse => "\u{e962}",
        Command::Update => "\u{e777}",
        Command::InstalledApps => "\u{ecaa}",
        Command::DefaultApps => "\u{e8e5}",
        Command::StartupApps => "\u{e945}",
        Command::Storage => "\u{eda2}",
        Command::Clipboard => "\u{e77f}",
        Command::Security => "\u{ea18}",
        Command::SignIn => "\u{e77b}",
        Command::Colors => "\u{e790}",
        Command::Fonts => "\u{e8d2}",
        Command::LockScreen => "\u{e72e}",
        Command::Lock => "\u{e1f6}",
        Command::Sleep => "\u{e708}",
        Command::SignOut => "\u{f3b1}",
        Command::ShutDown | Command::PowerOptions => "\u{e7e8}",
        Command::Restart => "\u{e72c}",
        _ => "\u{e713}",
    }
}

fn setting(slot: Slot<'_>) -> bool {
    matches!(slot, Slot::Command(cmd, _) if cmd.settings_uri().is_some())
}

/// What the rows below the best match have in common.
fn others(menu: &Menu) -> (&'static str, &'static str) {
    let rest = |of: fn(Slot<'_>) -> bool| (1..menu.visible()).filter_map(|i| menu.slot(i)).all(of);
    if rest(setting) {
        if menu.slot(0).is_some_and(setting) {
            ("Related settings", "Пов’язані параметри")
        } else {
            ("Settings", "Параметри")
        }
    } else if rest(|slot| matches!(slot, Slot::Command(..))) {
        ("System tools", "Системні засоби")
    } else if rest(|slot| matches!(slot, Slot::Name(_))) {
        ("Files and folders", "Файли й папки")
    } else if rest(|slot| matches!(slot, Slot::Window(..))) {
        ("Open windows", "Відкриті вікна")
    } else {
        ("More matches", "Інші збіги")
    }
}

fn item(
    menu: &Menu,
    slot: Slot<'_>,
    icons: &HashMap<String, Rc<Icon>>,
    single_line: bool,
) -> Option<(Control, Reason)> {
    let lang = menu.settings.language;
    let uk = lang == Language::Ukrainian;
    let tr = |en, ua| if uk { ua } else { en };
    let mut c = Control::new(0, (0, 0, 0, 0), "");
    let reason = match slot {
        Slot::Group(_) => return None,
        Slot::Name(target) => {
            let path = target.item().path();
            let directory = target.item().is_directory();
            let category = if directory {
                tr("Folder", "Папка")
            } else {
                tr("File", "Файл")
            };
            c.kind = Kind::Path { directory };
            let name = path.file_name()?.to_string_lossy();
            let location = match menu.names() {
                Names::Ready(index) => index.location(target),
                _ => None,
            };
            c.subtitle = if let Some(label) = location {
                format!("{label} · {category}")
            } else {
                let parent = path.parent()?;
                let folder = parent
                    .file_name()
                    .unwrap_or(parent.as_os_str())
                    .to_string_lossy();
                format!("{folder} · {category}")
            };
            // A one-line row is clipped at the right. Put the distinction first.
            c.text = match (single_line, location) {
                (false, _) => name.into_owned(),
                (true, Some(label)) => format!("{label} · {name} · {category}"),
                (true, None) => format!("{name} · {}", c.subtitle),
            };
            c.name = match location {
                Some(label) => format!("{label} · {category} · {}", path.display()),
                None => format!("{category} · {}", path.display()),
            };
            c.hint = true;
            return Some((c, Reason::Literal));
        }
        Slot::Window(task, reason) => {
            c.text = task.label().into();
            c.icon = icon_id(task).and_then(|id| icons.get(&id).cloned());
            c.mark = match task.app {
                AppKey::Manager => glyph(Command::Processes),
                AppKey::Files => glyph(Command::Files),
                _ => glyph(Command::Multitasking),
            };
            c.subtitle = tr("Open window", "Відкрите вікно").into();
            // Only the title tells one window from another.
            c.hint = true;
            reason
        }
        Slot::Site(site) => {
            c.text = site.typed().into();
            c.mark = glyph(Command::Network);
            c.subtitle = tr("Website", "Сайт").into();
            c.hint = true;
            Reason::Literal
        }
        Slot::Timer(Later::Reminder(one)) => {
            let now = reminders::Moment::now().unwrap_or(one.at);
            c.text = match one.text.is_empty() {
                true => tr("Reminder", "Нагадування").into(),
                false => one.text.clone(),
            };
            c.mark = "\u{ea8f}";
            let when = one.written(now, uk);
            c.subtitle = match one.text.is_empty() {
                true => when,
                false => format!("{} · {when}", tr("Reminder", "Нагадування")),
            };
            Reason::Literal
        }
        Slot::Timer(Later::Timer(asked)) => {
            c.text = match asked.length {
                timer::Length::For(seconds) => {
                    let time = timer::written(seconds, uk);
                    format!("{} {time}", tr("Timer for", "Таймер на"))
                }
                timer::Length::Until(at) => {
                    let until = tr("Timer until", "Таймер до");
                    format!("{until} {}", new_win::native::clock::at(at as u16))
                }
            };
            if !asked.name.is_empty() {
                c.text += &format!(" · {}", asked.name);
            }
            c.mark = "\u{e916}";
            c.subtitle = tr("Counts down on the taskbar", "Відлік буде на панелі").into();
            Reason::Literal
        }
        Slot::App { app, reason, .. } => {
            c.text = app.name.clone();
            c.icon = icons.get(&app.id).cloned();
            c.hint = menu.has_duplicate_name(&app.name) || app.folder().is_some();
            c.subtitle = if let Some(folder) = app.folder() {
                format!("{} · {}", tr("Folder", "Папка"), folder.display())
            } else if c.hint {
                app.id.clone()
            } else {
                tr("App", "Програма").into()
            };
            reason
        }
        Slot::Command(cmd, reason) => {
            c.text = cmd.name(lang).into();
            c.mark = glyph(cmd);
            c.subtitle = match cmd {
                Command::Winver => tr("Windows command", "Команда Windows"),
                // Windows has programs with the same names.
                Command::Processes | Command::Files => {
                    tr("System tool · new_win", "Системний засіб · new_win")
                }
                Command::Lock
                | Command::Sleep
                | Command::SignOut
                | Command::ShutDown
                | Command::Restart => tr("Power", "Живлення"),
                _ if setting(slot) => tr("System settings", "Параметри системи"),
                _ => tr("System tool", "Системний засіб"),
            }
            .into();
            reason
        }
    };
    c.name = format!("{} · {}", c.text, c.subtitle);
    Some((c, reason))
}

pub fn render(
    menu: &Menu,
    controls: &mut Vec<Control>,
    icons: &HashMap<String, Rc<Icon>>,
    status: &mut String,
) -> Presentation {
    let g = menu.layout.results();
    let w = menu.layout.width;
    let uk = menu.settings.language == Language::Ukrainian;
    let tr = |en, ua| if uk { ua } else { en };
    let free = menu.height() - menu.settings.appearance.footer();
    let mut view = Presentation {
        caption: None,
        divider: None,
        headings: Vec::new(),
        status: (16, free - 24, w - 32, 22),
    };
    if g.split {
        view.divider = Some((g.right - 20, g.top + 17, free - g.top - 51));
        view.headings.push((
            (g.left + 8, g.top + 14, g.right - g.left - 44, 18),
            if menu.page() == 0 {
                tr("Best match", "Найкращий збіг")
            } else {
                tr("More matches", "Інші збіги")
            }
            .into(),
        ));
        if menu.visible() > 1 {
            let (en, ua) = if menu.page() == 0 {
                others(menu)
            } else {
                ("More matches", "Інші збіги")
            };
            let (_, y, ..) = menu.bounds(1);
            let gap = if menu.settings.appearance.large {
                22
            } else {
                26
            };
            let area = (g.left + 8, y - gap, g.right - g.left - 42, 18);
            view.headings.push((area, tr(en, ua).into()));
        }
    }
    let retyped = retyped(menu.query());
    let layout = match &retyped {
        Some((_, true)) => tr("Ukrainian layout", "Українська розкладка"),
        _ => tr("English layout", "Англійська розкладка"),
    };
    let origin = |reason| match reason {
        Reason::Layout => layout,
        Reason::Transliteration => tr("Transliteration", "Транслітерація"),
        _ => tr("Similar name", "Схожа назва"),
    };
    if !menu.details() {
        for i in 0..menu.visible() {
            let (x, y, width, h) = menu.bounds(i);
            let Some((mut row, reason)) = menu.slot(i).and_then(|s| item(menu, s, icons, h == 32))
            else {
                continue;
            };
            row.id = FIRST + i as u16;
            row.bounds = (x, y, width - 32, h);
            if !matches!(row.kind, Kind::Path { .. }) {
                row.kind = if h == 32 { Kind::Catalog } else { Kind::Row };
            }
            if row.kind == Kind::Catalog && row.hint {
                row.text = row.name.clone();
            }
            if !g.split && reason != Reason::Literal {
                row.subtitle = format!("{} · {}", origin(reason), row.subtitle);
            }
            row.accent = menu.selected_slot() == Some(i);
            let mut arrow = Control::new(PIN + i as u16, (x + width - 32, y, 32, h), "›");
            arrow.accent = row.accent;
            arrow.name = format!("{} · {}", tr("Actions for", "Дії для"), row.name);
            controls.extend([row, arrow]);
        }
    }
    // Where the best match came from stands in the place of its heading, so that
    // the rows never move while a query is typed.
    if g.split
        && menu.page() == 0
        && let Some((best, reason)) = menu.slot(0).and_then(|s| item(menu, s, icons, false))
        && reason != Reason::Literal
    {
        let explanation = match reason {
            Reason::Typo => tr("Did you mean", "Можливо, ви мали на увазі"),
            _ => origin(reason),
        };
        let candidate = match &retyped {
            Some((text, _)) if reason == Reason::Layout => Some(text),
            _ if menu.ambiguous() => None,
            _ => Some(&best.text),
        };
        if let Some(candidate) = candidate {
            view.headings.remove(0);
            let place = (g.left + 4, g.top + 9, g.right - g.left - 38, 28);
            let prompt = format!("{explanation} · {candidate}");
            let mut suggestion = Control::new(ALTERNATIVE, place, &prompt);
            suggestion.text = explanation.into();
            suggestion.subtitle = candidate.clone();
            suggestion.kind = Kind::Action(if reason == Reason::Typo {
                "\u{f003}"
            } else {
                "\u{f2b7}"
            });
            controls.push(suggestion);
        } else {
            view.headings[0].1 = explanation.into();
        }
    }
    if menu.lost_selection() {
        *status = tr(
            "Result removed. Choose another.",
            "Результат зник. Виберіть інший.",
        )
        .into();
        return view;
    }
    let Some(slot) = menu.selected() else {
        return view;
    };
    let Some((mut caption, reason)) = item(menu, slot, icons, false) else {
        return view;
    };
    caption.accent = true;
    if let Slot::Name(target) = slot
        && status.is_empty()
    {
        let path = target.item().path().to_string_lossy();
        let count = path.chars().count();
        let limit = (w / 9).max(20) as usize;
        *status = if count > limit {
            let suffix: String = path.chars().skip(count - limit + 4).collect();
            let tail = suffix.find('\\').map_or(suffix.as_str(), |i| &suffix[i..]);
            format!("{}…{tail}", &path[..3])
        } else {
            path.into_owned()
        };
    }
    // The heading speaks of the best match only, any other row says it below.
    let best = menu.page() == 0 && menu.selected_slot() == Some(0);
    if g.split && !best && reason != Reason::Literal && status.is_empty() {
        *status = origin(reason).into();
    }
    if !g.split && !menu.details() {
        return view;
    }
    let (x, y, width) = if g.split {
        (g.right, g.top + 112, 236)
    } else {
        (g.left, g.top + 22, w - 2 * g.left)
    };
    caption.bounds = (x, y - if g.split { 38 } else { 24 }, width, 22);
    if g.split && matches!(slot, Slot::Command(Command::ShutDown | Command::Restart, _)) {
        // The button says it. The icon goes down to the button.
        caption.text.clear();
        caption.bounds.1 = y - 3;
    }
    if let Slot::Name(target) = slot {
        // The action header has no subtitle. Keep the distinguishing location
        // visible even when the row is off-page or a notice replaces the path.
        if let Names::Ready(index) = menu.names()
            && let Some(label) = index.location(target)
        {
            caption.text = format!("{label} · {}", caption.text);
        }
        paths::actions(menu, target.item(), (x, y, width, view.status.1), controls);
        view.caption = Some(caption);
        return view;
    }
    let command = if let Slot::Command(cmd, _) = slot {
        Some(cmd)
    } else {
        None
    };
    let action = match command {
        Some(Command::Winver) => tr("Run", "Виконати"),
        Some(cmd @ (Command::Lock | Command::Sleep)) => cmd.name(menu.settings.language),
        Some(Command::SignOut) => tr("Sign out…", "Вийти…"),
        Some(Command::ShutDown) => tr("Shut down…", "Завершити роботу…"),
        Some(Command::Restart) => tr("Restart…", "Перезавантажити…"),
        _ if matches!(slot, Slot::Window(..)) => tr("Go to window", "Перейти до вікна"),
        _ if matches!(slot, Slot::Site(_)) => tr("Open in browser", "Відкрити в браузері"),
        _ if matches!(slot, Slot::Timer(Later::Timer(_))) => tr("Start timer", "Запустити таймер"),
        _ if matches!(slot, Slot::Timer(_)) => tr("Remind me", "Нагадати"),
        _ => tr("Open", "Відкрити"),
    };
    let mut primary = Control::new(PRIMARY, (x, y, width, 34), action);
    primary.name = format!("{action} · {}", caption.name);
    primary.kind = Kind::Primary;
    primary.hint = caption.hint;
    controls.push(primary);
    let mut next = y + if g.split { 45 } else { 37 };
    // Wide enough for "Запустити від імені адміністратора", up to the edge of the field.
    let wide = if g.split { 252 } else { width + 2 };
    let mut extra = |id: u16, icon: &'static str, title: &str| {
        if next + 32 <= view.status.1 {
            let mut c = Control::new(id, (x - 1, next, wide, 32), title);
            c.kind = Kind::Action(icon);
            c.name = format!("{title} · {}", caption.text);
            controls.push(c);
            next += 32;
        }
    };
    let app = match slot {
        Slot::Command(cmd, _) => App::for_command(cmd),
        _ => slot.app().cloned(),
    };
    if let Some(app) = &app {
        let (icon, label) = if menu.settings.pin_index(app).is_some() {
            (
                "\u{e77a}",
                tr("Unpin from Start", "Відкріпити від меню «Пуск»"),
            )
        } else {
            ("\u{e718}", tr("Pin to Start", "Закріпити в меню «Пуск»"))
        };
        extra(SECONDARY, icon, label);
    }
    if let Slot::App { .. } = slot {
        extra(MORE_ACTIONS, "\u{e712}", tr("More actions…", "Інші дії…"));
    }
    view.caption = Some(caption);
    view
}
