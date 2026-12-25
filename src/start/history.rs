//! Optional search history is independent of pins, exports and usage counts.
//! A ticket is issued at activation and consumed only after a successful launch.
use super::App;
use std::{
    collections::HashSet,
    io::{self, ErrorKind},
};

const MAX_RECORDS: usize = 50;
const RETENTION: u64 = 30 * 86400;

#[derive(Clone, Default, PartialEq, Eq)]
pub struct History {
    enabled: bool,
    epoch: u64,
    items: Vec<Entry>,
}

#[derive(Clone, PartialEq, Eq)]
struct Entry {
    time: u64,
    text: String,
}

pub struct Ticket {
    epoch: u64,
    text: String,
}

pub enum Edit {
    Enable(bool),
    Remove(usize),
    Clear,
}

fn valid_query(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 256
        && s.trim() == s
        && s.chars().all(|c| c.is_alphanumeric() || " -'’".contains(c))
        && s.chars().any(char::is_alphabetic)
}

impl History {
    pub fn enabled(&self) -> bool {
        self.enabled
    }
    pub fn entries(&self) -> impl ExactSizeIterator<Item = &str> {
        self.items.iter().map(|e| e.text.as_str())
    }
    pub fn ticket(&self, query: &str, app: &App, typed: bool) -> Option<Ticket> {
        let q = query.trim();
        if !self.enabled
            || !typed
            || !valid_query(q)
            || !app.name.to_lowercase().contains(&q.to_lowercase())
        {
            return None;
        }
        Some(Ticket {
            epoch: self.epoch,
            text: q.to_owned(),
        })
    }

    fn apply(&mut self, action: Edit) -> io::Result<()> {
        match action {
            Edit::Enable(enabled) => self.enabled = enabled,
            Edit::Clear => self.items.clear(),
            Edit::Remove(i) if i < self.items.len() => {
                self.items.remove(i);
            }
            _ => return Err(ErrorKind::InvalidInput.into()),
        }
        self.epoch = self.epoch.checked_add(1).ok_or(ErrorKind::InvalidData)?;
        Ok(())
    }

    fn expire(&mut self, now: u64) {
        self.items
            .retain(|entry| entry.time <= now && now - entry.time < RETENTION);
    }

    fn record(&mut self, ticket: Ticket, now: u64) -> bool {
        if !self.enabled || self.epoch != ticket.epoch {
            return false;
        }
        self.expire(now);
        let key = ticket.text.to_lowercase();
        self.items.retain(|entry| entry.text.to_lowercase() != key);
        self.items.insert(
            0,
            Entry {
                time: now,
                text: ticket.text,
            },
        );
        self.items.truncate(MAX_RECORDS);
        true
    }

    fn encode(&self) -> String {
        let mut text = format!(
            "new_win.search\t1\t{}\t{}\t{}\n",
            u8::from(self.enabled),
            self.epoch,
            self.items.len()
        );
        for item in &self.items {
            text.push_str(&format!("{}\t{}\n", item.time, item.text));
        }
        text
    }

    fn decode(s: &str) -> io::Result<Self> {
        let invalid = ErrorKind::InvalidData;
        let mut lines = s.strip_suffix('\n').ok_or(invalid)?.split('\n');
        let mut header = lines.next().ok_or(invalid)?.split('\t');
        if header.next() != Some("new_win.search") || header.next() != Some("1") {
            return Err(invalid.into());
        }
        let enabled = match header.next() {
            Some("1") => true,
            Some("0") => false,
            _ => return Err(invalid.into()),
        };
        let epoch = header.next().and_then(|n| n.parse().ok()).ok_or(invalid)?;
        let count = header
            .next()
            .and_then(|n| n.parse::<usize>().ok())
            .ok_or(invalid)?;
        if count > MAX_RECORDS || header.next().is_some() {
            return Err(invalid.into());
        }
        let mut unique = HashSet::new();
        let mut items = Vec::new();
        for line in lines {
            let (time, text) = line.split_once('\t').ok_or(invalid)?;
            if items.len() >= count || !valid_query(text) || !unique.insert(text.to_lowercase()) {
                return Err(invalid.into());
            }
            items.push(Entry {
                time: time.parse().map_err(|_| invalid)?,
                text: text.into(),
            });
        }
        if items.len() != count {
            return Err(invalid.into());
        }
        Ok(Self {
            enabled,
            epoch,
            items,
        })
    }
}

#[cfg(windows)]
mod journal;
#[cfg(windows)]
pub use journal::Journal;

#[cfg(test)]
mod tests {
    use super::*;
    fn app(name: &str) -> App {
        App {
            id: "demo".into(),
            name: name.into(),
        }
    }
    fn enabled() -> History {
        let mut h = History::default();
        h.apply(Edit::Enable(true)).unwrap();
        h
    }
    #[test]
    fn consent_literal_match_and_trusted_input_are_all_required() {
        let calc = app("Calculator");
        assert!(History::default().ticket("calc", &calc, true).is_none());
        let h = enabled();
        assert!(h.ticket("calc", &calc, false).is_none());
        for q in [
            "",
            "secret",
            "Calculator -debug",
            "//server",
            r"C:\private",
            "1/7",
        ] {
            assert!(h.ticket(q, &calc, true).is_none());
        }
        assert!(h.ticket("CalC", &calc, true).is_some());
        // A catalog title that happens to include a path must not authorize logging it.
        for path in [
            r"C:\private\file.txt",
            r#""C:\Приватне\тека""#,
            r"\\server\folder",
        ] {
            assert!(h.ticket(path, &app(path), true).is_none());
        }
    }
    #[test]
    fn late_writes_cannot_repopulate_after_disable_or_clear() {
        let mut h = enabled();
        let app = app("Демо");
        for action in [Edit::Clear, Edit::Enable(false)] {
            let ticket = h.ticket("дем", &app, true).unwrap();
            h.apply(action).unwrap();
            h.apply(Edit::Enable(true)).unwrap();
            assert!(!h.record(ticket, 100));
            assert_eq!(h.entries().count(), 0);
        }
    }
    #[test]
    fn limits_dedup_removal_and_expiry_survive_a_restart() {
        let mut h = enabled();
        for i in 1..=57 {
            let q = format!("App {i}");
            assert!(h.record(h.ticket(&q, &app(&q), true).unwrap(), 100));
        }
        assert_eq!(h.entries().len(), 50);
        assert_eq!(h.entries().last(), Some("App 8"));
        let mut h = History::decode(&h.encode()).unwrap();
        assert!(h.record(h.ticket("APP 10", &app("App 10"), true).unwrap(), 101));
        assert_eq!(h.entries().next(), Some("APP 10"));
        assert_eq!(h.entries().last(), Some("App 8"));
        h.apply(Edit::Remove(1)).unwrap();
        assert_eq!(h.entries().len(), 49);
        h.apply(Edit::Enable(false)).unwrap();
        h.expire(100 + RETENTION);
        assert_eq!(h.entries().collect::<Vec<_>>(), ["APP 10"]);
        h.expire(101 + RETENTION);
        assert_eq!(h.entries().len(), 0);
    }
    #[test]
    fn malformed_history_never_enables_logging() {
        for h in [
            "",
            "new_win.search\t2\t1\t9\t0\n",
            "new_win.search\t1\t1\t1\t1\n",
            "new_win.search\t1\t1\t1\t1\n0\tC:\\private\n",
            "new_win.search\t1\t1\t1\t2\n1\tApp\n2\tapp\n",
        ] {
            assert!(History::decode(h).is_err());
        }
    }
}
