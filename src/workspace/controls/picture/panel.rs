//! What the side of the card says about the file, and where. The window puts
//! its buttons on the same places.
use super::*;
use crate::theme::size;

/// From both edges of the side to its words.
pub(super) const EDGE: i32 = 20;
pub(super) const ROW: i32 = 18;
/// A colour of the picture, and from one to the next.
pub(super) const SWATCH: i32 = 22;
const SWATCHES: i32 = SWATCH + size::FRAMES;
/// The step of the commands. Their plates are two pixels apart in a column
/// and four in a line.
const COMMAND: i32 = 34;
const BESIDE: i32 = 4;
/// The bars with the light of an image, under their name.
pub(super) const BARS: i32 = 44;

#[derive(Default)]
pub(super) struct Panel {
    pub rows: Vec<(i32, &'static str, String)>,
    pub lines: Vec<i32>,
    pub label: Option<i32>,
    pub colors: Option<i32>,
    pub light: Option<i32>,
}

impl Layout {
    /// How many commands have room along the bottom, and in how many columns.
    fn commands(self) -> (i32, i32) {
        if !self.image_visible() {
            (4, 2)
        } else if self.height < 460 {
            (2, 1)
        } else if self.height < 560 {
            (4, 1)
        } else {
            (5, 1)
        }
    }

    fn commands_top(self) -> i32 {
        let (count, columns) = self.commands();
        self.height - 10 - count / columns * COMMAND
    }

    /// The place of a command in units of the card, the most needed first.
    pub fn command(self, n: i32) -> Option<[i32; 4]> {
        let (count, columns) = self.commands();
        if self.side == 0 || n >= count {
            return None;
        }
        // The mark of a command stands under the first letters of the facts.
        let inset = EDGE - 11;
        let width = (self.side - 2 * inset - BESIDE * (columns - 1)) / columns;
        Some([
            self.stage_width() + inset + n % columns * (width + BESIDE),
            self.commands_top() + n / columns * COMMAND + 1,
            width,
            COMMAND - 2,
        ])
    }
}

impl Canvas {
    /// The strongest colours of an image, as they are written on the web.
    pub fn colors(&self) -> Vec<u32> {
        let picture = self.picture.borrow();
        let image = picture.as_ref().filter(|_| self.page.get().is_none());
        image.map_or(Vec::new(), |image| image.colors.clone())
    }

    /// The places of the colours in units of the card.
    pub fn swatches(&self) -> Vec<([i32; 4], u32)> {
        let l = self.layout.get();
        let Some(y) = self.panel().colors.filter(|_| l.side > 0) else {
            return Vec::new();
        };
        let colors = self.colors();
        let start = l.width - EDGE - SWATCHES * colors.len() as i32 + SWATCHES - SWATCH;
        let place = |n: usize| [start + n as i32 * SWATCHES, y, SWATCH, SWATCH];
        let all = colors.into_iter().enumerate();
        all.map(|(n, color)| (place(n), color)).collect()
    }

    pub(super) fn panel(&self) -> Panel {
        let l = self.layout.get();
        let own = usize::from(self.uk.get());
        let tr = |(en, uk): Caption| if own == 1 { uk } else { en };
        let mut panel = Panel::default();
        let bottom = l.commands_top() - 10;
        panel.lines.push(bottom);
        let floor = bottom - 8;
        let mut y = TOP + 19;
        if !l.image_visible() && self.notice.get().is_some() {
            y += 14;
        }
        let date = |at: Option<std::time::SystemTime>| {
            at.and_then(|at| new_win::native::local::short_date(at, own == 1))
        };
        let program = match &*self.program.borrow() {
            None => Some(String::new()),
            Some(name) => name.clone(),
        };
        let facts = self.facts.borrow();
        let brief = facts.as_ref().map(|facts| &facts.brief);
        // Nothing for what is not known. A lower window has fewer lines, and
        // only the most important one of the kind.
        const CREATED: Caption = ("Created", "Створено");
        const PROGRAM: Caption = ("Opens in", "Програма");
        let lines = |expanded: bool| {
            let brief = brief.filter(|fact| !expanded && !fact.1[own].is_empty());
            let mut rows = vec![
                (("Type", "Тип"), Some(self.known.kind[own].clone())),
                (("Size", "Розмір"), Some(self.known.size[own].clone())),
                (
                    brief.map_or(("", ""), |fact| fact.0),
                    brief.map(|fact| fact.1[own].clone()),
                ),
                (CREATED, date(self.known.created)),
                (("Modified", "Змінено"), date(self.version.1)),
                (
                    ("Location", "Розташування"),
                    Some(self.known.place[own].clone()),
                ),
                (PROGRAM, program.clone()),
            ];
            rows.retain(|(name, _)| expanded || ![CREATED, PROGRAM].contains(name));
            let known = rows.into_iter().filter_map(|(name, value)| {
                let value = value.filter(|value| !value.is_empty() || name == PROGRAM)?;
                Some((tr(name), value))
            });
            known.collect::<Vec<_>>()
        };
        let more = facts.as_ref().map_or(&[][..], |facts| &facts.rows);
        let labelled = usize::from(self.known.label.is_some());
        let count = (lines(true).len() + more.len() + labelled) as i32;
        let all = |step, count| y + count * step + 26 - (step - ROW) <= floor;
        // Closer lines leave room for the colours too.
        let tinted = count + i32::from(!self.colors().is_empty());
        let step = if all(31, tinted) || all(31, count) && !all(27, tinted) {
            31
        } else {
            27
        };
        let expanded = all(step, count);
        for (name, value) in lines(expanded) {
            if y + ROW <= floor {
                panel.rows.push((y, name, value));
                y += step;
            }
        }
        if self.known.label.is_some() && y + ROW <= floor {
            panel.label = Some(y);
            y += step;
        }
        if expanded && !more.is_empty() {
            // In the middle between both groups.
            panel.lines.push(y + 14 - (step - ROW));
            y += 26 - (step - ROW) + 3;
            for Fact(name, value) in more {
                panel.rows.push((y, tr(*name), value[own].clone()));
                y += step;
            }
        }
        if y + SWATCH <= floor && !self.colors().is_empty() {
            panel.colors = Some(y - (SWATCH - ROW) / 2);
            y += step;
            if y + ROW + 6 + BARS <= floor {
                panel.light = Some(y);
            }
        }
        panel
    }
}
