use super::*;
use new_win::start::paths::{Issue, Item};

impl Frame {
    pub(in crate::desktop) fn path_result(
        &mut self,
        menu: &Menu,
        found: Option<&Result<Item, Issue>>,
        pending: bool,
    ) {
        let uk = menu.settings.language == Language::Ukrainian;
        let tr = |en, ua| if uk { ua } else { en };
        self.empty.clear();
        self.hint.clear();
        let item = match found {
            None => {
                if pending {
                    self.empty = tr("Searching…", "Пошук…").into();
                }
                return;
            }
            Some(Err(issue)) => {
                self.empty = match issue {
                    Issue::Invalid => tr("Check the path", "Перевірте шлях"),
                    Issue::Unsupported => {
                        tr("Location not supported", "Місце недоступне для пошуку")
                    }
                    Issue::Missing => tr("File or folder not found", "Файл або папку не знайдено"),
                    Issue::Denied => tr("Access denied", "Немає доступу"),
                    Issue::Excluded => tr("Excluded from search", "Виключено з пошуку"),
                    Issue::Changed => tr("This item has changed", "Об’єкт змінився"),
                    Issue::Unavailable => {
                        tr("Cannot check this path", "Не вдалося перевірити шлях")
                    }
                }
                .into();
                self.hint = match issue {
                    Issue::Invalid | Issue::Unsupported => {
                        tr("Enter a full local path.", "Введіть повний локальний шлях.")
                    }
                    Issue::Excluded => tr("Shift+F10 · Search folders", "Shift+F10 · Папки пошуку"),
                    _ => tr("Press F5 to retry.", "Повторити перевірку — F5."),
                }
                .into();
                if let Some(clear) = self.controls.iter_mut().find(|c| c.id == CLEAR) {
                    clear.name = format!("{}. {} {}", self.empty, self.hint, clear.name);
                }
                return;
            }
            Some(Ok(item)) => item,
        };
        let path = item.path();
        let directory = item.is_directory();
        let title = path
            .file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy();
        let full = path.to_string_lossy();
        let category = if directory {
            tr("Folder", "Папка")
        } else {
            tr("File", "Файл")
        };
        let show = show_label(directory, uk);
        let g = menu.layout.results();
        let w = self.width;
        let bottom = self.height - self.appearance.footer();
        let mut caption = Control::new(0, (0, 0, 0, 0), &title);
        caption.kind = Kind::Path { directory };
        let mut view = results::Presentation {
            caption: None,
            divider: None,
            headings: Vec::new(),
            status: (16, bottom - 24, w - 32, 22),
        };
        let mut buttons = Vec::new();
        let (x, y, width) = if g.split {
            let (x, y, width, height) = g.bounds(0);
            let mut row = caption.clone();
            row.id = FIRST;
            row.bounds = (x, y, width, height);
            row.hint = true;
            row.name = format!("{category} · {full} · {show}");
            row.subtitle = path
                .parent()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_else(|| category.into());
            row.accent = true;
            buttons.push(row);
            view.divider = Some((g.right - 20, g.top + 17, bottom - g.top - 51));
            view.headings.push((
                (x + 8, g.top + 14, width - 8, 18),
                tr("Exact match", "Точний збіг").into(),
            ));
            (g.right, g.top + 112, 236)
        } else {
            (g.left, g.top + 26, w - 2 * g.left)
        };
        caption.bounds = (x, if g.split { y - 38 } else { g.top }, width, 22);
        view.caption = Some(caption);
        // Beside a list its row says the same with an icon and the folder.
        if self.status.is_empty() && !g.split {
            self.status = category.into();
        }
        actions(menu, item, (x, y, width, view.status.1), &mut buttons);
        let at = self
            .controls
            .iter()
            .position(|c| c.id == ALL)
            .unwrap_or(self.controls.len());
        self.controls.splice(at..at, buttons);
        self.result = Some(view);
    }
}

fn show_label(directory: bool, uk: bool) -> &'static str {
    match (directory, uk) {
        (true, true) => "Відкрити папку",
        (true, false) => "Open folder",
        (false, true) => "Показати в Провіднику",
        (false, false) => "Show in Files",
    }
}

pub(super) fn actions(
    menu: &Menu,
    item: &Item,
    (x, y, width, end): (i32, i32, i32, i32),
    buttons: &mut Vec<Control>,
) {
    let uk = menu.settings.language == Language::Ukrainian;
    let tr = |en, ua| if uk { ua } else { en };
    let split = menu.layout.results().split;
    let directory = item.is_directory();
    let full = item.path().to_string_lossy();
    let show = show_label(directory, uk);
    let copy = tr("Copy path", "Копіювати шлях");
    let has_alt = item.path().parent().is_some();
    let mut top = y + if split { 45 } else { 36 };
    let beside = has_alt && top + 104 > end;
    let primary_width = if beside {
        (width - size::FRAMES) / 2
    } else {
        width
    };
    let short = if beside && !directory {
        tr("Show in Files", "Показати файл")
    } else {
        show
    };
    let mut primary = Control::new(PRIMARY, (x, y, primary_width, 34), short);
    primary.kind = Kind::Primary;
    primary.hint = true;
    primary.name = format!("{show} · {full}");
    buttons.push(primary);
    if has_alt {
        let bounds = if beside {
            (x + width - primary_width, y, primary_width, 34)
        } else {
            let row = (x, top, width, 32);
            top += 36;
            row
        };
        let title = if directory {
            tr("Show in parent folder", "Показати в батьківській папці")
        } else {
            tr("Open file…", "Відкрити файл…")
        };
        let label = if beside && directory {
            tr("Parent folder", "До батьківської")
        } else {
            title
        };
        let mut alternate = Control::new(PATH_ALT, bounds, label);
        alternate.name = format!("{title} · {full}");
        alternate.kind = match beside {
            true => Kind::Frame,
            false => Kind::Action(if directory { "\u{e8b7}" } else { "\u{e8a7}" }),
        };
        alternate.hint = true;
        buttons.push(alternate);
    }
    let inline = !split && top + 68 > end;
    let col = if inline { (width - 6) / 2 } else { width };
    let mut secondary = Control::new(SECONDARY, (x, top, col, 32), copy);
    secondary.name = format!("{copy} · {full}");
    secondary.kind = Kind::Action("\u{e8c8}");
    secondary.hint = true;
    buttons.push(secondary);
    let (id, label, help) = if directory {
        (
            MORE_ACTIONS,
            tr("More actions…", "Інші дії…"),
            tr("Pin, search here", "Закріпити, шукати тут"),
        )
    } else {
        (
            RELATED,
            tr("Find processes", "Знайти процеси"),
            tr("Read-only check", "Лише діагностика"),
        )
    };
    let bounds = if inline {
        (x + width - col, top, col, 32)
    } else {
        (x, top + 36, col, 32)
    };
    let mut extra = Control::new(id, bounds, label);
    extra.name = format!("{label} · {help} · {full}");
    extra.kind = Kind::Action(if directory { "\u{e8b7}" } else { "\u{e9d9}" });
    extra.hint = true;
    buttons.push(extra);
}
