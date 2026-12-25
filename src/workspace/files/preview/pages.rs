//! Documents in the preview: the first page, or why there is none.
use super::*;
use crate::workspace::controls::picture::{Fact, Facts, Version};
use local::pdf::{self, Page};

pub(in crate::workspace::files) struct Document {
    item: Item,
    version: Version,
    page: io::Result<Page>,
}

impl Document {
    /// Fails only when the file itself is out of reach.
    pub(super) fn read(item: Item, cancelled: impl Fn() -> bool) -> io::Result<Self> {
        let changed = |_| io::Error::from(io::ErrorKind::InvalidData);
        let meta = item.metadata().map_err(changed)?;
        let page = pdf::page(&item, 0, cancelled);
        Ok(Self {
            item,
            version: (meta.len(), meta.modified().ok()),
            page,
        })
    }
}

/// The usual names of paper, whichever way it is turned.
fn paper((width, height): (f32, f32)) -> Fact {
    const SIZES: [(&str, f32, f32); 5] = [
        ("A3", 297., 420.),
        ("A4", 210., 297.),
        ("A5", 148., 210.),
        ("Letter", 215.9, 279.4),
        ("Legal", 215.9, 355.6),
    ];
    let (short, long) = (width.min(height), width.max(height));
    let near = |a: f32, b: f32| (a - b).abs() < 1.5;
    let known = SIZES.iter().find(|s| near(s.1, short) && near(s.2, long));
    let value = match known {
        Some((name, ..)) => [(*name).to_owned(), (*name).to_owned()],
        None => ["mm", "мм"].map(|unit| format!("{width:.0} × {height:.0} {unit}")),
    };
    Fact(("Page size", "Розмір сторінки"), value)
}

pub(super) fn facts(page: Option<&Page>) -> Facts {
    const PAGES: (&str, &str) = ("Pages", "Сторінок");
    let mut facts = Facts {
        brief: Fact::plain(PAGES, String::new()),
        rows: Vec::new(),
        text: false,
    };
    if let Some(page) = page {
        facts.brief = Fact::plain(PAGES, page.count.to_string());
        facts.rows = vec![
            Fact::plain(PAGES, page.count.to_string()),
            paper(page.paper),
        ];
        if let Some(version) = &page.version {
            let value = format!("PDF {version}");
            facts.rows.push(Fact::plain(("Version", "Версія"), value));
        }
    }
    facts
}

impl Files {
    pub(in crate::workspace::files) fn show_document(
        &mut self,
        win: &Window,
        token: Token,
        data: io::Result<Document>,
    ) {
        if !self.finish_preview_job(win, &token) {
            return;
        }
        let Some(document) = data
            .ok()
            .filter(|d| self.preview_item().as_ref() == Some(&d.item))
        else {
            let why = (
                "Document unavailable. If the file changed, refresh the list with F5.",
                "Документ недоступний. Якщо файл змінився, оновіть список клавішею F5.",
            );
            return self.refuse(win, why);
        };
        let Document {
            item,
            version,
            page,
        } = document;
        match page {
            Ok(page) => {
                let facts = facts(Some(&page));
                let at = Some((page.index, page.count));
                self.open_card(win, item, Some(page.picture), facts, version, at);
            }
            Err(error) => {
                self.open_card(win, item, None, facts(None), version, None);
                if let Some(Preview::Picture(s)) = &self.preview {
                    s.canvas.notice.set(Some(if pdf::locked(&error) {
                        (
                            "The document is protected with a password.",
                            "Документ захищено паролем.",
                        )
                    } else {
                        (
                            "Windows could not read this document.",
                            "Windows не вдалося прочитати цей документ.",
                        )
                    }));
                }
                self.layout(win);
            }
        }
    }
}
