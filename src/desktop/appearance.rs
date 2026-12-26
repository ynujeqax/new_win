//! Settings are a draft. Preview shares the catalog but not the live page selection.
use super::*;
use crate::theme::{size, track, track_width};
use new_win::start::appearance::Appearance;

const NORMAL: u16 = FIRST;
const LARGE: u16 = FIRST + 1;
const COMPACT: u16 = FIRST + 2;
const LABELS: u16 = FIRST + 3;
const COLOR: u16 = FIRST + 4;
const AFTER_COLORS: u16 = COLOR + 6;
const UKRAINIAN: u16 = LANGUAGE;
const ENGLISH: u16 = AFTER_COLORS;
const SLIDER: u16 = PIN;
const RESET: u16 = PIN + 1;
pub(super) const SEARCH: u16 = PIN + 2;
const PREVIEW: u16 = PIN + 3;
const SAVE: u16 = PIN + 4;
const MORE: u16 = PIN + 5;
const GLASS: u16 = PIN + 6;

/// Where the slider begins, after the switch of the glass.
fn slider(w: i32) -> i32 {
    if w < 496 { w / 3 + 20 } else { w - 311 }
}

/// The places of the way back, of the preview and of the main answer. The same
/// while the preview is open, so nothing jumps from one to the other.
fn answers((w, h): (i32, i32), [back, preview, save]: [i32; 3]) -> [Bounds; 3] {
    let (gap, y) = (size::FRAMES, h - 45);
    if w < 496 {
        let third = (w - 26 - 2 * gap) / 3;
        let middle = w - 26 - 2 * (third + gap);
        return [
            (13, y, third, 34),
            (13 + third + gap, y, middle, 34),
            (w - 13 - third, y, third, 34),
        ];
    }
    let right = w - 26 - save;
    [
        (26, y, back, 34),
        (right - gap - preview, y, preview, 34),
        (right, y, save, 34),
    ]
}

pub(super) struct Editor {
    draft: Appearance,
    language: Language,
    pub preview: Option<Menu>,
    page: usize,
    dragging: bool,
}

impl Editor {
    pub(super) fn new(menu: &Menu) -> Self {
        Self {
            draft: menu.settings.appearance,
            language: menu.settings.language,
            preview: None,
            page: 0,
            dragging: false,
        }
    }
    fn changed(&self, menu: &Menu) -> bool {
        self.draft != menu.settings.appearance || self.language != menu.settings.language
    }
    fn draft_state(&self, menu: &Menu) -> Settings {
        Settings {
            language: self.language,
            appearance: self.draft,
            ..menu.settings.clone()
        }
    }
    /// One size for small and large icons, so nothing moves while they are tried.
    fn size(menu: &Menu) -> (i32, i32) {
        let [small, large] = [false, true].map(|large| menu.layout.for_size(large));
        (small.width, large.max_height)
    }
    fn pages(height: i32) -> usize {
        match height {
            500.. => 1,
            332.. => 2,
            300.. => 3,
            _ => 4,
        }
    }

    pub fn render(
        &self,
        frame: &mut Frame,
        menu: &Menu,
        search: &str,
        notice: Notice,
        busy: bool,
        allow_alpha: bool,
    ) {
        let uk = self.language == Language::Ukrainian;
        let tr = |en, ua| if uk { ua } else { en };
        let effect = self.draft;
        let mut apply = Control::new(SAVE, (0, 0, 0, 34), tr("Apply", "Застосувати"));
        apply.disabled = busy || !self.changed(menu);
        apply.accent = !apply.disabled;
        apply.kind = if apply.accent {
            Kind::Toggle
        } else {
            Kind::Frame
        };
        let framed = |id, bounds, text| {
            let mut button = Control::new(id, bounds, text);
            button.kind = Kind::Frame;
            button
        };
        // As wide as the words with 16 on both sides.
        let [cancel, preview, save, back] = if uk {
            [98, 116, 114, 140]
        } else {
            [96, 96, 96, 136]
        };
        if self.preview.is_some() {
            let w = frame.width;
            let small = w < 496;
            frame
                .controls
                .retain(|c| (FIRST..PIN).contains(&c.id) || matches!(c.id, NEXT | PREV));
            if small {
                frame.controls.retain(|c| !matches!(c.id, PREV | NEXT));
            }
            let words = if small {
                tr("Edit", "Змінити")
            } else {
                tr("Back to editing", "До редагування")
            };
            let places = answers((w, frame.height), [back, preview, save]);
            for arrow in &mut frame.controls {
                if matches!(arrow.id, PREV | NEXT) {
                    arrow.bounds.1 = places[0].1 + 1;
                }
            }
            frame.controls.push(framed(ALL, places[0], words));
            apply.bounds = places[2];
            frame.controls.push(apply);
            frame.status = tr(
                "Preview · App launching is disabled",
                "Перегляд · Запуск програм вимкнено",
            )
            .into();
            return;
        }
        let (w, h) = Self::size(menu);
        let base = h - 56;
        frame.width = w;
        frame.height = h;
        frame.hide_search = true;
        frame.appearance = Appearance {
            large: false,
            ..effect
        };
        frame.controls.clear();
        frame.empty.clear();
        frame.hint.clear();
        frame.status.clear();
        frame.page.clear();
        frame.card = None;
        frame.result = None;
        frame.labels.clear();

        let pages = Self::pages(h);
        let page = self.page.min(pages - 1);
        let short = w < 496;
        let title = if short {
            tr("Start", "Пуск")
        } else {
            tr("Start settings", "Параметри «Пуску»")
        };
        frame.title = if pages > 1 {
            format!("{title}   {} / {pages}", page + 1)
        } else {
            title.into()
        };
        if matches!(
            notice,
            Notice::SaveFailed | Notice::Conflict | Notice::NoAccess
        ) {
            frame.title = tr("Couldn’t save changes", "Зміни не збережено").into();
        } else if notice == Notice::HistoryError {
            frame.title = tr("History unavailable", "Історія недоступна").into();
        }
        let controls = &mut frame.controls;
        if pages > 1 {
            let mut next = Control::new(MORE, (w - 117, 17, 30, 30), "›");
            next.name = tr("More settings", "Інші параметри").into();
            controls.push(next);
        }
        for (id, x, icon, name) in [
            (
                RESET,
                w - 83,
                "\u{e712}",
                tr(
                    "Default appearance and transfer…",
                    "Стандартний вигляд і перенесення…",
                ),
            ),
            (
                CLOSE,
                w - 49,
                "\u{e711}",
                tr("Close without saving", "Закрити без збереження"),
            ),
        ] {
            let mut c = Control::new(id, (x, 17, 30, 30), icon);
            c.kind = Kind::Symbol;
            c.name = name.into();
            controls.push(c);
        }

        let (first, last) = match (pages, page) {
            (1, _) => (0, 7),
            (2 | 3, 0) => (0, 3),
            (2, _) => (3, 7),
            (3, 1) | (4, 2) => (3, 5),
            (4, 0) => (0, 2),
            (4, 1) => (2, 3),
            _ => (5, 7),
        };
        if pages == 1 {
            let shift = (512 - h) / 2;
            frame.lines = [120, 236, 342].map(|y| (26, y - shift, w - 52, 1)).into();
        }
        // The values of a setting stand side by side and end where the
        // switches do.
        type Choice<'a> = (u16, i32, &'a str, String, bool);
        let tracks = &mut frame.tracks;
        tracks.clear();
        let mut choice = |controls: &mut Vec<Control>, y, title: &str, values: &[Choice]| {
            let widths: Vec<_> = values.iter().map(|value| value.1).collect();
            let wide = track_width(&widths);
            let left = w - 26 - wide;
            tracks.push((left, y, wide, size::FIELD));
            let places = track([left, y], &widths);
            for ((id, _, text, name, chosen), [x, y, w, h]) in values.iter().zip(places) {
                let mut c = Control::new(*id, (x, y, w, h), text);
                c.kind = Kind::Value;
                c.accent = *chosen;
                c.name = format!("{title} · {name}");
                if *chosen {
                    c.name = format!("{} · {}", c.name, tr("Selected", "Вибрано"));
                }
                controls.push(c);
            }
        };
        let has = |n| (first..last).contains(&n);
        let y = |n: usize| {
            if pages == 1 {
                [66, 126, 180, 242, 290, 350, 398][n] - (512 - h) / 2
            } else {
                66 + (n - first) as i32 * ((base - 68) / (last - first) as i32).min(58)
            }
        };
        if has(0) {
            // Beside the middle of the values, or above the note.
            let top = if short { 16 } else { 6 };
            frame.labels.push((
                (26, y(0) + top, w - 144, 20),
                tr("Icon size, px", "Розмір іконок, px").into(),
                Tone::Name,
            ));
            if !short {
                frame.labels.push((
                    (26, y(0) + 26, w - 226, 18),
                    tr(
                        "Adjust icons and spacing together",
                        "Розмір іконок і відступи змінюються разом",
                    )
                    .into(),
                    Tone::Note,
                ));
            }
            let sizes = [(NORMAL, "32", 32), (LARGE, "48", 48)].map(|(id, text, side)| {
                let name = format!("{side}\u{a0}px");
                (id, 37, text, name, effect.icon() == side)
            });
            let title = tr("Icon size", "Розмір іконок");
            choice(controls, y(0) + 10, title, &sizes);
        }
        for (n, id, state, title, desc) in [
            (
                1,
                COMPACT,
                effect.compact,
                tr("Fit height to pinned rows", "Висота за кількістю рядів"),
                tr(
                    "Expand when you start typing",
                    "Меню розгортається, коли ви починаєте вводити запит",
                ),
            ),
            (
                2,
                LABELS,
                effect.labels,
                tr("Show app labels", "Показувати назви програм"),
                tr(
                    "Keep app names below each icon",
                    "Назви з’являються під іконками",
                ),
            ),
        ] {
            if has(n) {
                // The switch ends 26 from the edge, the ring of the focus
                // goes around it.
                let mut toggle = Control::new(id, (26, y(n), w - 44, 52), title);
                toggle.name = format!(
                    "{} · {}",
                    title,
                    if state {
                        tr("On", "Увімкнено")
                    } else {
                        tr("Off", "Вимкнено")
                    }
                );
                toggle.kind = Kind::Switch(state);
                toggle.subtitle = desc.into();
                controls.push(toggle);
            }
        }
        if has(3) {
            frame.labels.push((
                (26, y(3) + 9, w - 280, 20),
                tr("Accent color", "Колір акценту").into(),
                Tone::Name,
            ));
            let names = if uk {
                [
                    "Бузковий",
                    "Блакитний",
                    "М’ятний",
                    "Абрикосовий",
                    "Рожевий",
                    "Світлий",
                ]
            } else {
                ["Lilac", "Sky", "Mint", "Apricot", "Rose", "Light"]
            };
            for (i, name) in names.into_iter().enumerate() {
                let mut swatch = Control::new(
                    COLOR + i as u16,
                    (w - 235 + i as i32 * 36, y(3) + 1, 36, 36),
                    name,
                );
                swatch.kind = Kind::Swatch(i as u8);
                swatch.accent = i as u8 == effect.accent;
                if swatch.accent {
                    swatch.name = format!("{} · {}", name, tr("Selected", "Вибрано"))
                }
                controls.push(swatch);
            }
        }
        if has(4) {
            let start = slider(w);
            let title = tr("Glass", "Скло");
            let mut glass = Control::new(GLASS, (26, y(4), start - 30, 44), title);
            glass.name = format!(
                "{title} · {}",
                if effect.glass {
                    tr("On", "Увімкнено")
                } else {
                    tr("Off", "Вимкнено")
                }
            );
            glass.kind = Kind::Switch(effect.glass);
            glass.subtitle = if allow_alpha {
                tr("Background opacity", "Непрозорість тла")
            } else {
                tr("Off in a contrast theme", "Вимкнено в контрастній темі")
            }
            .into();
            glass.disabled = !allow_alpha;
            controls.push(glass);
            let mut slider = Control::new(
                SLIDER,
                (start, y(4) + 9, w - start - 67, 32),
                &format!("{}{}", effect.opacity, tr("%", "\u{a0}%")),
            );
            slider.name = format!("{} {}", tr("Opacity", "Непрозорість"), slider.text);
            slider.kind = Kind::Slider(effect.opacity);
            slider.disabled = !allow_alpha || !effect.glass;
            frame.labels.push((
                (w - 67, y(4) + 16, 41, 18),
                slider.text.clone(),
                Tone::Value,
            ));
            controls.push(slider);
        }
        if has(5) {
            frame.labels.push((
                (26, y(5) + 10, w - 256, 20),
                tr("Language", "Мова").into(),
                Tone::Name,
            ));
            let languages = [
                (UKRAINIAN, 88, "Українська", Language::Ukrainian),
                (ENGLISH, 65, "English", Language::English),
            ]
            .map(|(id, width, text, language)| {
                (id, width, text, text.to_owned(), self.language == language)
            });
            choice(controls, y(5) + 4, tr("Language", "Мова"), &languages);
        }
        if has(6) {
            let title = tr("Search", "Пошук");
            let mut row = Control::new(SEARCH, (14, y(6), w - 28, 46), title);
            row.kind = Kind::More;
            row.name = format!("{title} · {search}");
            row.subtitle = search.into();
            controls.push(row);
        }
        let places = answers((w, h), [cancel, preview, save]);
        controls.push(framed(ALL, places[0], tr("Cancel", "Скасувати")));
        controls.push(framed(PREVIEW, places[1], tr("Preview", "Переглянути")));
        apply.bounds = places[2];
        controls.push(apply);
    }
}

impl Ui {
    pub(super) fn editor_language(&self) -> Language {
        self.editor
            .as_ref()
            .map_or(self.menu.settings.language, |editor| editor.language)
    }

    /// What the search of files and its history are set to, or what went wrong
    /// with a folder just now.
    pub(super) fn search_words(&self) -> String {
        let uk = self.editor_language() == Language::Ukrainian;
        let tr = |en, ua| if uk { ua } else { en };
        if matches!(
            self.notice,
            Notice::LocationsFailed
                | Notice::LocationsFull
                | Notice::LocationDuplicate
                | Notice::LocationDenied
        ) {
            // F5 does nothing on this page, so only the first sentence is said.
            let words = self.notice.message(uk);
            let first = words.split(". ").next().unwrap_or(words);
            return first.trim_end_matches('.').into();
        }
        let files = match self.scope.as_ref().map(|scope| scope.roots().count()) {
            None if self.busy() => "…".into(),
            None => tr("unavailable", "недоступні").into(),
            Some(0) => tr("off", "вимкнено").into(),
            Some(1) => tr("1 folder", "1 папка").into(),
            Some(n) if !uk => format!("{n} folders"),
            Some(n) => match (n % 10, n % 100) {
                (_, 11..=14) => format!("{n} папок"),
                (1, _) => format!("{n} папка"),
                (2..=4, _) => format!("{n} папки"),
                _ => format!("{n} папок"),
            },
        };
        let history = match self.log.data.as_ref().map(|log| log.enabled()) {
            None => tr("unavailable", "недоступна"),
            Some(true) => tr("on", "увімкнено"),
            Some(false) => tr("off", "вимкнено"),
        };
        if uk {
            format!("Файли: {files} · Історія: {history}")
        } else {
            format!("Files: {files} · History: {history}")
        }
    }

    pub(super) fn open_editor(&mut self) {
        if self.busy() {
            return;
        }
        let editor = self
            .paused_editor
            .take()
            .unwrap_or_else(|| Editor::new(&self.menu));
        let large = editor.draft.large;
        self.editor = Some(editor);
        self.next_focus = Some(if large { LARGE } else { NORMAL });
        self.reset_notice();
    }

    pub(super) fn editor_action(&mut self, id: u16) {
        if self.busy() {
            return;
        }
        let Some(e) = &mut self.editor else { return };
        if id == SAVE {
            if e.changed(&self.menu) && e.draft.valid() {
                let data = e.draft_state(&self.menu);
                self.save(data, Notice::AppearanceSaved);
            }
            return;
        }
        if let Some(preview) = &mut e.preview {
            match id {
                ALL => {
                    e.preview = None;
                    self.next_focus = Some(PREVIEW);
                }
                PREV | NEXT => {
                    preview.turn(if id == NEXT { 1 } else { -1 });
                }
                _ => {}
            }
            return;
        }
        match id {
            CLOSE | ALL => {
                self.editor = None;
                self.next_focus = Some(APPEARANCE);
                self.reset_notice();
            }
            NORMAL | LARGE => e.draft.large = id == LARGE,
            COMPACT => e.draft.compact = !e.draft.compact,
            LABELS => e.draft.labels = !e.draft.labels,
            GLASS => e.draft.glass = !e.draft.glass,
            COLOR..AFTER_COLORS => e.draft.accent = (id - COLOR) as u8,
            UKRAINIAN => e.language = Language::Ukrainian,
            ENGLISH => e.language = Language::English,
            RESET => {
                let uk = e.language == Language::Ukrainian;
                let title = if uk {
                    "Стандартний вигляд"
                } else {
                    "Default appearance"
                };
                let mut choices = vec![(1, title)];
                choices.extend(transfer::options(uk));
                match self.window.popup(RESET, &choices) {
                    Ok(1) => e.draft = Appearance::default(),
                    Ok(action) => self.transfer(action),
                    Err(_) => self.notice = Notice::LoadFailed,
                }
            }
            SEARCH => {
                let uk = e.language == Language::Ukrainian;
                let choices = if uk {
                    [(1, "Папки пошуку…"), (2, "Історія пошуку…")]
                } else {
                    [(1, "Search folders…"), (2, "Search history…")]
                };
                self.reset_notice();
                match self.window.popup(SEARCH, &choices) {
                    Ok(1) => self.locations_menu(None),
                    Ok(2) => self.open_history(),
                    _ => {}
                }
            }
            MORE => {
                e.page = (e.page + 1) % Editor::pages(Editor::size(&self.menu).1);
                self.next_focus = Some(MORE);
            }
            PREVIEW => {
                let mut menu = self.menu.preview(e.draft);
                menu.settings.language = e.language;
                e.preview = Some(menu);
                self.next_focus = Some(ALL);
                self.renew_icons();
            }
            _ => {}
        }
    }

    pub(super) fn editor_key(&mut self, key: VIRTUAL_KEY, id: u16, shift: bool) -> Result<bool> {
        let Some(e) = &mut self.editor else {
            return Ok(false);
        };
        match key {
            VK_ESCAPE => self.editor_action(ALL),
            VK_TAB => self.window.tab(shift),
            VK_SPACE | VK_RETURN => self.editor_action(id),
            VK_NEXT | VK_PRIOR | VK_LEFT | VK_RIGHT if e.preview.is_some() => {
                self.editor_action(if matches!(key, VK_NEXT | VK_RIGHT) {
                    NEXT
                } else {
                    PREV
                });
            }
            _ if e.preview.is_some() => {}
            _ if id == SLIDER && self.window.effects && e.draft.glass => {
                if self.saving {
                    return Ok(true);
                }
                let opacity = e.draft.opacity;
                e.draft.opacity = match key {
                    VK_HOME => 40,
                    VK_END => 100,
                    VK_LEFT | VK_DOWN => opacity.saturating_sub(1).max(40),
                    VK_RIGHT | VK_UP => opacity.saturating_add(1).min(100),
                    VK_NEXT => opacity.saturating_sub(5).max(40),
                    VK_PRIOR => opacity.saturating_add(5).min(100),
                    _ => opacity,
                };
            }
            VK_LEFT | VK_RIGHT if id == NORMAL || id == LARGE => {
                let target = if key == VK_LEFT { NORMAL } else { LARGE };
                self.editor_action(target);
                self.next_focus = Some(target);
            }
            VK_LEFT | VK_RIGHT if id == UKRAINIAN || id == ENGLISH => {
                let target = if key == VK_LEFT { UKRAINIAN } else { ENGLISH };
                self.editor_action(target);
                self.next_focus = Some(target);
            }
            VK_LEFT | VK_RIGHT if (COLOR..AFTER_COLORS).contains(&id) => {
                let target = if key == VK_LEFT {
                    (id - 1).max(COLOR)
                } else {
                    (id + 1).min(AFTER_COLORS - 1)
                };
                self.editor_action(target);
                self.next_focus = Some(target);
            }
            VK_NEXT | VK_PRIOR => self.editor_action(MORE),
            VK_UP | VK_DOWN | VK_LEFT | VK_RIGHT => self.window.tab(matches!(key, VK_UP | VK_LEFT)),
            _ => {}
        }
        self.redraw()?;
        Ok(true)
    }

    pub(super) fn slide(&mut self, id: u16, msg: &MSG) -> Result<()> {
        let Some(e) = &mut self.editor else {
            return Ok(());
        };
        let fixed = !self.window.effects || !e.draft.glass;
        if e.preview.is_some() || self.saving || fixed || self.log.open {
            return Ok(());
        }
        if msg.message == WM_LBUTTONDOWN {
            e.dragging = id == SLIDER
        }
        if msg.message == WM_LBUTTONUP || msg.message == WM_MOUSEMOVE && msg.wParam.0 & 1 == 0 {
            e.dragging = false
        }
        if !e.dragging || id != SLIDER {
            return Ok(());
        }
        let w = Editor::size(&self.menu).0;
        let width = w - slider(w) - 67;
        let x = i32::from(msg.lParam.0 as i16) * 96 / self.window.dpi as i32;
        let value = Appearance::slider_value(x, 16, width - 32);
        if e.draft.opacity != value {
            e.draft.opacity = value;
            self.redraw()?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use new_win::start::menu::Layout;

    #[test]
    fn a_pending_save_keeps_the_displayed_opacity_equal_to_the_submitted_draft() -> Result<()> {
        let mut ui = Ui::new()?;
        ui.open_editor();
        ui.window.effects = true;
        ui.saving = true;
        let draft = ui.editor.as_ref().unwrap().draft;
        ui.editor_key(VK_END, SLIDER, false)?;
        assert_eq!(ui.editor.as_ref().unwrap().draft, draft);
        ui.saving = false;
        ui.window.effects = true;
        ui.editor_key(VK_END, SLIDER, false)?;
        assert_eq!(ui.editor.as_ref().unwrap().draft.opacity, 100);
        Ok(())
    }

    #[test]
    fn editor_has_no_overlapping_buttons_and_exposes_each_option() {
        for w in [320, 432, 495, 496, 639, 640] {
            for h in [248, 299, 300, 331, 332, 424, 499, 500, 511, 512] {
                let menu = Menu::new(Layout::fit(w + 24, h + 24), Settings::default());
                let mut editor = Editor::new(&menu);
                let mut ids = HashSet::new();
                for page in 0..Editor::pages(h) {
                    editor.page = page;
                    let mut f = Frame::build(&menu, 96, Notice::Idle, &HashMap::new());
                    editor.render(&mut f, &menu, "", Notice::Idle, false, false);
                    assert_eq!((f.width, f.height), (w, h));
                    for (i, c) in f.controls.iter().enumerate() {
                        ids.insert(c.id);
                        if [SAVE, SLIDER, GLASS].contains(&c.id) {
                            assert!(c.disabled)
                        }
                        let (x, y, cw, ch) = c.bounds;
                        let footer = [ALL, PREVIEW, SAVE].contains(&c.id);
                        assert!(footer || y + ch <= h - 56, "{} {w} × {h}", c.id);
                        assert!(
                            x >= 0 && y >= 0 && cw > 0 && ch > 0 && x + cw <= w && y + ch <= h,
                            "{} {w} × {h}",
                            c.id
                        );
                        for p in &f.controls[..i] {
                            let (px, py, pw, ph) = p.bounds;
                            assert!(
                                x + cw <= px || px + pw <= x || y + ch <= py || py + ph <= y,
                                "{} overlaps {} {w} × {h}",
                                p.id,
                                c.id
                            );
                        }
                    }
                }
                for id in [
                    NORMAL,
                    LARGE,
                    COMPACT,
                    LABELS,
                    COLOR,
                    AFTER_COLORS - 1,
                    SLIDER,
                    GLASS,
                    RESET,
                    UKRAINIAN,
                    ENGLISH,
                    SEARCH,
                    SAVE,
                    PREVIEW,
                ] {
                    assert!(ids.contains(&id));
                }
                assert!(!ids.contains(&POWER));
            }
        }
    }
    #[test]
    fn the_page_keeps_its_size_and_says_each_setting_in_words() -> Result<()> {
        let mut ui = Ui::new()?;
        ui.menu.settings.language = Language::Ukrainian;
        ui.menu.resize(Layout::fit(1920, 1032));
        ui.log.data = Some(Default::default());
        ui.replace_scope(Some(Default::default()));
        ui.open_editor();
        ui.notice = Notice::Idle;
        let page = |ui: &Ui| {
            let mut f = Frame::build(&ui.menu, 96, ui.notice, &HashMap::new());
            let editor = ui.editor.as_ref().unwrap();
            let words = ui.search_words();
            editor.render(&mut f, &ui.menu, &words, ui.notice, false, true);
            f
        };
        let places = |f: &Frame| -> Vec<_> { f.controls.iter().map(|c| c.bounds).collect() };
        let small = page(&ui);
        assert_eq!((small.width, small.height), (640, 512));
        assert_eq!(small.title, "Параметри «Пуску»");
        ui.editor_action(LARGE);
        ui.menu.settings.appearance.large = true;
        ui.menu.resize(Layout::fit(1920, 1032));
        let large = page(&ui);
        assert_eq!((large.width, large.height), (640, 512));
        assert_eq!(places(&large), places(&small));

        // Both languages stand there and the present one is marked.
        let marked = |f: &Frame| {
            [UKRAINIAN, ENGLISH].map(|id| f.controls.iter().find(|c| c.id == id).unwrap().accent)
        };
        assert_eq!(marked(&small), [true, false]);
        ui.editor_key(VK_RIGHT, UKRAINIAN, false)?;
        assert_eq!(ui.editor_language(), Language::English);
        assert_eq!(marked(&page(&ui)), [false, true]);
        assert_eq!(page(&ui).title, "Start settings");
        ui.editor_action(UKRAINIAN);

        let row = |ui: &Ui| {
            let f = page(ui);
            let row = f.controls.iter().find(|c| c.id == SEARCH).unwrap();
            assert!(row.name.ends_with(&row.subtitle));
            row.subtitle.clone()
        };
        assert_eq!(row(&ui), "Файли: вимкнено · Історія: вимкнено");
        // A folder that was refused is named where it was chosen.
        ui.notice = Notice::LocationsFull;
        assert_eq!(row(&ui), "Спершу приберіть папку зі списку (межа 32)");
        ui.notice = Notice::LocationsFailed;
        assert_eq!(row(&ui), "Папки пошуку недоступні");
        // No label ends like a paragraph.
        ui.notice = Notice::Idle;
        let f = page(&ui);
        assert!(
            f.labels
                .iter()
                .any(|(_, text, _)| text.ends_with("\u{a0}%"))
        );
        let notes = f.labels.iter().map(|(_, text, _)| text);
        for text in notes.chain(f.controls.iter().map(|c| &c.subtitle)) {
            assert!(!text.ends_with('.') && !text.contains('\''), "{text}");
        }
        Ok(())
    }

    #[test]
    fn no_words_of_the_page_are_cut_in_a_narrow_menu() {
        for (width, height) in [(320, 248), (320, 332), (432, 300), (496, 424), (640, 512)] {
            for language in [Language::Ukrainian, Language::English] {
                let mut menu = Menu::new(Layout::fit(width + 24, height + 24), Settings::default());
                menu.settings.language = language;
                // The longest state and a folder that was refused.
                let search = match language {
                    Language::Ukrainian => [
                        "Файли: недоступні · Історія: недоступна",
                        "Папку виключено або вона недоступна",
                    ],
                    Language::English => [
                        "Files: unavailable · History: unavailable",
                        "Folder excluded or unavailable",
                    ],
                };
                let mut editor = Editor::new(&menu);
                for page in 0..Editor::pages(height) {
                    editor.page = page;
                    for search in search {
                        let mut f = Frame::build(&menu, 96, Notice::Idle, &HashMap::new());
                        editor.render(&mut f, &menu, search, Notice::Idle, false, true);
                        paint::install(f);
                        let cut = paint::cut_commands();
                        assert!(cut.is_empty(), "{width} × {height}: {cut:?}");
                    }
                }
            }
        }
        paint::clear();
    }

    /// From the page to its preview and back the main answer stays where it is.
    #[test]
    fn the_answers_do_not_move_when_the_preview_opens() {
        for (width, height) in [(320, 248), (432, 300), (496, 424), (640, 512)] {
            for language in [Language::Ukrainian, Language::English] {
                let made = || {
                    let layout = Layout::fit(width + 24, height + 24);
                    let mut menu = Menu::new(layout, Settings::default());
                    menu.settings.language = language;
                    menu
                };
                let menu = made();
                let mut editor = Editor::new(&menu);
                // From the left and the bottom edge of the window.
                let mut places = |preview: Option<Menu>| {
                    editor.preview = preview;
                    let shown = editor.preview.as_ref().unwrap_or(&menu);
                    let mut f = Frame::build(shown, 96, Notice::Idle, &HashMap::new());
                    editor.render(&mut f, &menu, "", Notice::Idle, false, false);
                    let place = |id| {
                        let found = f.controls.iter().find(|c| c.id == id);
                        let (x, y, w, h) = found.unwrap().bounds;
                        (x, f.height - y, w, h)
                    };
                    (place(SAVE), place(ALL))
                };
                let (save, cancel) = places(None);
                let (same, back) = places(Some(made()));
                assert_eq!(save, same, "{width} × {height}");
                assert_eq!((cancel.0, cancel.1), (back.0, back.1));
                assert_eq!(cancel.0, width - save.0 - save.2);
            }
        }
    }

    #[test]
    fn a_history_that_cannot_be_changed_is_named_in_the_editor() {
        let mut ui = Ui::new().unwrap();
        ui.open_editor();
        ui.log.open = true;
        let title = |ui: &Ui| {
            let mut f = Frame::build(&ui.menu, 96, ui.notice, &HashMap::new());
            let editor = ui.editor.as_ref().unwrap();
            editor.render(&mut f, &ui.menu, "", ui.notice, false, false);
            f.title
        };
        let before = title(&ui);
        ui.log_saved(Err(std::io::ErrorKind::PermissionDenied.into()), SAVE);
        assert!(!ui.log.open);
        assert_ne!(title(&ui), before);
    }

    #[test]
    fn settings_preview_and_cancel_do_not_commit_or_dispatch() {
        let mut ui = Ui::new().unwrap();
        let original = ui.menu.settings.clone();
        ui.open_editor();
        for id in [LARGE, LABELS, COMPACT, COLOR + 3, PREVIEW] {
            ui.editor_action(id)
        }
        let active = ui.editor.as_ref().unwrap().preview.as_ref().unwrap();
        assert!(active.settings.appearance.large);
        assert!(!active.settings.appearance.labels);
        assert_eq!(active.settings.appearance.accent, 3);
        assert!(!active.settings.appearance.compact);
        ui.editor_action(POWER);
        ui.editor_action(FIRST);
        assert!(!ui.power.open());
        assert!(!ui.busy());
        ui.editor_action(ALL);
        assert!(ui.editor.as_ref().unwrap().preview.is_none());
        ui.editor_action(ALL);
        assert!(ui.editor.is_none());
        assert_eq!(ui.menu.settings, original);
    }
}
