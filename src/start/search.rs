//! The index contains only the current local application catalog. Queries are never stored.
use super::{App, often::Often, settings::Language};
use std::{
    cmp::Reverse,
    collections::{HashMap, HashSet},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Reason {
    Literal,
    Layout,
    Transliteration,
    Typo,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Match {
    pub index: usize,
    pub reason: Reason,
    pub(super) score: u8,
}

impl Match {
    pub fn tied(&self, other: &Self) -> bool {
        (self.reason, self.score) == (other.reason, other.score)
    }
}

/// The programs of Windows in English and in Ukrainian, then other words for
/// them. They only help to find a program, which keeps the name it has.
const NAMES: &[&[&str]] = &[
    &["calculator", "калькулятор"],
    &["character map", "таблиця символів"],
    &["command prompt", "командний рядок", "cmd"],
    &["computer management", "керування комп’ютером"],
    &["control panel", "панель керування"],
    &["disk cleanup", "очищення диска"],
    &["event viewer", "перегляд подій"],
    &["magnifier", "екранна лупа"],
    &["narrator", "екранний диктор"],
    &["notepad", "блокнот"],
    &["on-screen keyboard", "екранна клавіатура"],
    &["paint", "paint", "малювання", "пейнт"],
    &["registry editor", "редактор реєстру", "regedit"],
    &["resource monitor", "монітор ресурсів"],
    &["services", "служби"],
    &["snipping tool", "ножиці", "screenshot", "скриншот"],
    &["system configuration", "конфігурація системи", "msconfig"],
    &["system information", "відомості про систему", "msinfo32"],
    &["task scheduler", "планувальник завдань"],
];

/// A program that was opened so often is found by any word of its name as well
/// as by the first one.
const HABIT: u32 = 3;

#[derive(Debug)]
struct Entry {
    app: App,
    folded: String,
    latin: String,
    names: &'static [&'static str],
}

#[derive(Default, Debug)]
pub struct Index {
    entries: Vec<Entry>,
    positions: HashMap<String, usize>,
    repeated: HashSet<String>,
    english: Vec<usize>,
    ukrainian: Vec<usize>,
    /// Only the order of what was found depends on it.
    pub often: Often,
}

// Called once in the catalog worker. Sorting and page changes never re-query Windows.
fn catalog_order(entries: &[Entry], names: &[Vec<u16>], lang: Language) -> Vec<usize> {
    use windows::{Win32::Globalization::*, core::w};
    let locale = match lang {
        Language::English => w!("en-US"),
        Language::Ukrainian => w!("uk-UA"),
    };
    let mut order: Vec<_> = (0..entries.len()).collect();
    order.sort_unstable_by(|&i, &j| {
        let number = |n: usize| {
            entries[n]
                .app
                .name
                .trim_start()
                .starts_with(|c: char| c.is_ascii_digit())
        };
        let by_name = || {
            let cmp = unsafe {
                CompareStringEx(
                    locale,
                    NORM_IGNORECASE | SORT_DIGITSASNUMBERS,
                    &names[i],
                    &names[j],
                    None,
                    None,
                    None,
                )
            };
            match cmp {
                CSTR_LESS_THAN => std::cmp::Ordering::Less,
                CSTR_GREATER_THAN => std::cmp::Ordering::Greater,
                CSTR_EQUAL => std::cmp::Ordering::Equal,
                _ => entries[i].folded.cmp(&entries[j].folded),
            }
        };
        number(j)
            .cmp(&number(i))
            .then_with(by_name)
            .then_with(|| entries[i].app.id.cmp(&entries[j].app.id))
    });
    order
}

impl Index {
    pub fn new(apps: Vec<App>) -> Self {
        let mut seen = std::collections::HashSet::new();
        let mut entries: Vec<_> = apps
            .into_iter()
            .filter(|app| app.valid() && seen.insert(app.id.clone()))
            .map(|app| {
                let folded = fold(&app.name);
                let latin = romanize(&folded);
                // Either apostrophe can be in a name.
                let plain = folded.replace('\'', "’");
                let known = NAMES.iter().find(|n| n[..2].contains(&plain.as_str()));
                Entry {
                    app,
                    folded,
                    latin,
                    names: known.copied().unwrap_or_default(),
                }
            })
            .collect();
        entries.sort_by(|a, b| (&a.folded, &a.app.id).cmp(&(&b.folded, &b.app.id)));
        drop(seen);
        let mut positions = HashMap::new();
        let mut seen_names = HashSet::new();
        let mut repeated = HashSet::new();
        let mut names = Vec::with_capacity(entries.len());
        for (i, entry) in entries.iter().enumerate() {
            positions.insert(entry.app.id.clone(), i);
            if !seen_names.insert(&entry.app.name) {
                repeated.insert(entry.app.name.clone());
            }
            names.push(entry.app.name.encode_utf16().collect());
        }
        let english = catalog_order(&entries, &names, Language::English);
        let ukrainian = catalog_order(&entries, &names, Language::Ukrainian);
        Self {
            entries,
            positions,
            repeated,
            english,
            ukrainian,
            often: Often::default(),
        }
    }

    /// Whether both have the same programs.
    pub fn same(&self, other: &Self) -> bool {
        self.entries.len() == other.entries.len()
            && self
                .entries
                .iter()
                .all(|e| other.position(&e.app).is_some())
    }

    pub fn get(&self, index: usize) -> Option<&App> {
        self.entries.get(index).map(|e| &e.app)
    }

    pub fn position(&self, app: &App) -> Option<usize> {
        let i = *self.positions.get(&app.id)?;
        (self.entries[i].app == *app).then_some(i)
    }

    /// Folders are looked for only when the user opens them.
    pub fn available(&self, app: &App) -> bool {
        app.folder().is_some() || app.command().is_some() || self.position(app).is_some()
    }

    pub fn repeated(&self, name: &str) -> bool {
        self.repeated.contains(name)
    }

    pub fn ordered(&self, language: Language, descending: bool) -> Vec<Match> {
        let items = match language {
            Language::English => &self.english,
            Language::Ukrainian => &self.ukrainian,
        };
        let mut order: Vec<_> = items
            .iter()
            .map(|&index| Match {
                index,
                reason: Reason::Literal,
                score: 0,
            })
            .collect();
        if descending {
            order.reverse()
        }
        order
    }

    pub fn search(&self, text: &str) -> Vec<Match> {
        let q = fold(text);
        let literal = Reason::Literal;
        if q.is_empty() {
            return (0..self.entries.len())
                .map(|index| Match {
                    index,
                    reason: literal,
                    score: 0,
                })
                .collect();
        }
        let layout = other_layout(&q);
        let latin = romanize(&q);
        let typo = Typo::new(&q);
        let mut results: Vec<_> = self
            .entries
            .iter()
            .enumerate()
            .filter_map(|(index, entry)| {
                let own = if let Some(score) = direct(&entry.folded, &q) {
                    Some((literal, score))
                } else if let Some(score) =
                    layout.as_ref().and_then(|alt| direct(&entry.folded, alt))
                {
                    Some((Reason::Layout, score))
                } else if let Some(score) = direct(&entry.latin, &latin) {
                    Some((Reason::Transliteration, score))
                } else {
                    let cost = typo.as_ref().and_then(|typo| typo.cost(&entry.folded));
                    cost.map(|cost| (Reason::Typo, cost))
                };
                let other = alias_match(&q, entry.names.iter().copied());
                let (reason, score) = own.into_iter().chain(other).min()?;
                let used = self.often.count(&entry.app);
                let score = if score == 2 && used >= HABIT {
                    1
                } else {
                    score
                };
                let found = Match {
                    index,
                    reason,
                    score,
                };
                Some((found, Reverse(used)))
            })
            .collect();
        results.sort_unstable_by_key(|(m, used)| (m.reason, m.score, *used, m.index));
        results.into_iter().map(|(found, _)| found).collect()
    }
}

/// How well the text finds one of these names, if it does.
pub fn alias_match<'a>(text: &str, names: impl Iterator<Item = &'a str>) -> Option<(Reason, u8)> {
    let q = fold(text);
    if q.is_empty() || q.len() > 128 {
        return None;
    }
    let alt = other_layout(&q);
    let latin = romanize(&q);
    let typo = Typo::new(&q);
    names
        .filter_map(|name| {
            let name = fold(name);
            direct(&name, &q)
                .map(|s| (Reason::Literal, s))
                .or_else(|| {
                    alt.as_ref()
                        .and_then(|v| direct(&name, v))
                        .map(|s| (Reason::Layout, s))
                })
                .or_else(|| direct(&romanize(&name), &latin).map(|s| (Reason::Transliteration, s)))
                .or_else(|| typo.as_ref()?.cost(&name).map(|s| (Reason::Typo, s)))
        })
        .min()
}

/// One word that may be misspelt, and how many letters of it may be wrong.
struct Typo(Vec<char>, u8);

impl Typo {
    fn new(q: &str) -> Option<Self> {
        let query: Vec<char> = q.chars().collect();
        let fits = (3..=48).contains(&query.len()) && query.iter().all(|c| c.is_alphabetic());
        let limit = if query.len() < 6 { 1 } else { 2 };
        fits.then_some(Self(query, limit))
    }

    fn cost(&self, name: &str) -> Option<u8> {
        name.split(|c: char| !c.is_alphabetic())
            .filter_map(|word| distance(&self.0, word, self.1))
            .min()
    }
}

pub(super) fn fold(s: &str) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

pub(super) fn direct(value: &str, q: &str) -> Option<u8> {
    if q.is_empty() {
        return None;
    }
    if value == q {
        return Some(0);
    }
    if value.starts_with(q) {
        return Some(1);
    }
    if value.split_whitespace().any(|word| word.starts_with(q)) {
        return Some(2);
    }
    if q.contains(' ') && q.split_whitespace().all(|t| value.contains(t)) {
        return Some(3);
    }
    value.contains(q).then_some(4)
}

/// What the same keys give in the other layout, and whether it is Ukrainian.
pub fn retyped(text: &str) -> Option<(String, bool)> {
    let text = other_layout(&fold(text))?;
    let ukrainian = !text.chars().any(|c| c.is_ascii_alphabetic());
    Some((text, ukrainian))
}

fn other_layout(s: &str) -> Option<String> {
    const EN: &str = "qwertyuiop[]asdfghjkl;'zxcvbnm,./";
    const UK: &str = "йцукенгшщзхїфівапролджєячсмитьбю.";
    let mut latin = false;
    let mut cyrillic = false;
    for c in s.chars().filter(|c| c.is_alphabetic()) {
        if EN.contains(c) {
            latin = true;
        } else if UK.contains(c) {
            cyrillic = true;
        } else {
            return None;
        }
    }
    if latin == cyrillic {
        return None;
    }
    let (from, to) = if latin { (EN, UK) } else { (UK, EN) };
    Some(
        s.chars()
            .map(|ch| {
                from.chars()
                    .zip(to.chars())
                    .find_map(|(a, b)| (ch == a).then_some(b))
                    .unwrap_or(ch)
            })
            .collect(),
    )
}

/// Use a common Latin search key in both directions. Display names are unchanged.
fn romanize(s: &str) -> String {
    let mut value = String::with_capacity(s.len());
    for ch in s.chars() {
        value.push_str(match ch {
            'а' => "a",
            'б' => "b",
            'в' => "v",
            'г' => "h",
            'ґ' => "g",
            'д' => "d",
            'е' => "e",
            'є' => "ye",
            'ж' => "zh",
            'з' => "z",
            'и' => "y",
            'і' => "i",
            'ї' => "yi",
            'й' => "y",
            'к' => "k",
            'л' => "l",
            'м' => "m",
            'н' => "n",
            'о' => "o",
            'п' => "p",
            'р' => "r",
            'с' => "s",
            'т' => "t",
            'у' => "u",
            'ф' => "f",
            'х' => "kh",
            'ц' => "ts",
            'ч' => "ch",
            'ш' => "sh",
            'щ' => "shch",
            'ь' | '’' | '\'' | 'ʼ' => "",
            'ю' => "yu",
            'я' => "ya",
            _ => {
                value.push(ch);
                continue;
            }
        });
    }
    value
}

/// Bounded optimal-string-alignment distance. Count adjacent swaps as one edit.
fn distance(query: &[char], word: &str, limit: u8) -> Option<u8> {
    let len = query.len();
    if len.abs_diff(word.chars().count()) > usize::from(limit) {
        return None;
    }
    let mut two_back = [0u8; 49];
    let mut prev = std::array::from_fn::<_, 49, _>(|i| i as u8);
    let mut row = [0u8; 49];
    let mut last = None;
    for (i, ch) in word.chars().enumerate() {
        row[0] = i as u8 + 1;
        for j in 1..=len {
            row[j] = (prev[j] + 1)
                .min(row[j - 1] + 1)
                .min(prev[j - 1] + u8::from(query[j - 1] != ch));
            if j >= 2 && last == Some(query[j - 1]) && query[j - 2] == ch {
                row[j] = row[j].min(two_back[j - 2] + 1);
            }
        }
        two_back = prev;
        prev = row;
        last = Some(ch);
    }
    (prev[len] <= limit).then_some(prev[len])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_keys_are_named_with_their_layout() {
        assert_eq!(retyped("Цфкз"), Some(("warp".into(), false)));
        assert_eq!(retyped("lbcgtnxth"), Some(("диспетчер".into(), true)));
        assert_eq!(retyped("25"), None);
    }

    fn fixture() -> Index {
        let names = [
            "Windows Terminal",
            "Terminal Preview",
            "Blender",
            "Warp",
            "Диспетчер завдань",
            "Blender Manual",
            "MS Paint",
        ];
        Index::new(
            names
                .iter()
                .enumerate()
                .map(|(i, s)| App {
                    id: i.to_string(),
                    name: s.to_string(),
                })
                .collect(),
        )
    }

    #[test]
    fn matches_spec_examples_in_both_languages() {
        let idx = fixture();
        for (input, name, reason) in [
            ("  WaRP ", "Warp", Reason::Literal),
            ("ЦФКЗ", "Warp", Reason::Layout),
            ("dyspetcher", "Диспетчер завдань", Reason::Transliteration),
            ("блендер", "Blender", Reason::Transliteration),
            ("lbcgtnxth", "Диспетчер завдань", Reason::Layout),
            ("blenfer", "Blender", Reason::Typo),
            ("warp", "Warp", Reason::Literal),
            ("wapr", "Warp", Reason::Typo),
            ("blndre", "Blender", Reason::Typo),
            ("paint  MS", "MS Paint", Reason::Literal),
        ] {
            let m = idx.search(input)[0];
            assert_eq!(&idx.get(m.index).unwrap().name, name, "{input}");
            assert_eq!(m.reason, reason, "{input}");
        }
    }

    #[test]
    fn a_program_of_windows_is_found_by_its_name_in_the_other_language() {
        for (name, words) in [
            ("Calculator", &["калькулятор", "Кальк", "calc"][..]),
            ("Калькулятор", &["calculator", "калькулятор"]),
            ("Notepad", &["блокнот", "note"]),
            ("Блокнот", &["Notepad"]),
            ("Snipping Tool", &["ножиці", "скриншот", "screenshot"]),
            ("Command Prompt", &["cmd", "командний рядок"]),
            ("Командний рядок", &["cmd", "command prompt"]),
            ("Registry Editor", &["regedit", "реєстр"]),
            ("Event Viewer", &["перегляд подій"]),
            ("Magnifier", &["екранна лупа", "лупа"]),
            ("Екранна лупа", &["magnifier"]),
            ("Керування комп'ютером", &["computer management"]),
            ("Керування комп’ютером", &["computer management"]),
        ] {
            let idx = Index::new(vec![
                App {
                    id: "other".into(),
                    name: "Calculator Plus".into(),
                },
                App {
                    id: "windows".into(),
                    name: name.into(),
                },
            ]);
            for word in words {
                let found = idx.search(word)[0];
                let app = idx.get(found.index).unwrap();
                assert_eq!((&*app.id, &*app.name), ("windows", name), "{word}");
                assert_eq!(found.reason, Reason::Literal, "{word}");
            }
        }
        // Only the programs themselves have second names.
        let idx = Index::new(vec![App {
            id: "other".into(),
            name: "Calculator Plus".into(),
        }]);
        assert!(idx.search("калькулятор").is_empty());
    }

    #[test]
    fn exact_precedes_suggestions_and_ids_remain_distinct() {
        let idx = Index::new(
            ["Blender", "Blenfer", "Blenfer", "X Blenfer"]
                .into_iter()
                .enumerate()
                .map(|(i, s)| App {
                    name: s.into(),
                    id: i.to_string(),
                })
                .collect(),
        );
        let results = idx.search("blenfer");
        assert_eq!(results.len(), 4);
        assert!(results[0].tied(&results[1]));
        assert_eq!(idx.get(results[0].index).unwrap().id, "1");
        assert_eq!(idx.get(results[1].index).unwrap().id, "2");
        assert_eq!(results[3].reason, Reason::Typo);
    }

    #[test]
    fn what_is_opened_more_often_stands_before_its_equals() {
        let app = |name: &str| App {
            id: name.into(),
            name: name.into(),
        };
        let names = [
            "Code",
            "Code Writer",
            "Codex",
            "Visual Studio Code",
            "Decoder",
        ];
        let mut idx = Index::new(names.map(app).into());
        let found = |idx: &Index| {
            let found = idx.search("code").into_iter();
            let names = found.map(|m| idx.get(m.index).unwrap().name.clone());
            names.collect::<Vec<_>>()
        };
        assert_eq!(found(&idx), names);
        let mut open = |name, times| {
            (0..times).for_each(|_| idx.often.add(&app(name)));
            found(&idx)
        };
        // A few times change the order only among equals.
        assert_eq!(open("Visual Studio Code", 2), names);
        assert_eq!(open("Codex", 1)[..3], ["Code", "Codex", "Code Writer"]);
        let habit = [
            "Code",
            "Visual Studio Code",
            "Codex",
            "Code Writer",
            "Decoder",
        ];
        assert_eq!(open("Visual Studio Code", 1), habit);
        // The whole name is still the best, and a part of a word the last.
        assert_eq!(open("Decoder", 9), habit);
    }

    #[test]
    fn no_arbitrary_short_edits_or_execution_syntax() {
        for text in [
            "zz",
            "blender --run",
            "cmd & exit",
            r"C:\warp.exe",
            &"z".repeat(1000),
        ] {
            assert!(fixture().search(text).is_empty(), "{text}");
        }
        assert_eq!(fixture().search(" \u{2003}").len(), 7);
    }
}
