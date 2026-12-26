//! The pages that were open before, for the way back and forward.
use super::{Manager, request::Request, sections::Section};
use crate::workspace::window::Window;

/// As many as Files keeps for a folder.
const LIMIT: usize = 128;

#[derive(Clone, Debug, PartialEq)]
enum Place {
    Processes,
    File(Option<Request>),
    Section(Section),
}

#[derive(Default)]
pub(super) struct Trail {
    /// None before the first page.
    now: Option<Place>,
    back: Vec<Place>,
    forward: Vec<Place>,
}

impl Manager {
    /// The properties of a process are a sheet over the page they came from.
    fn place(&self) -> Place {
        let below = self.properties.as_ref().and_then(|p| p.section);
        match self.sections.shown.or(below) {
            Some(section) => Place::Section(section),
            None if self.file_page => Place::File(self.file.clone()),
            None => Place::Processes,
        }
    }

    /// Many ways lead to a page, so the page itself is looked at before the
    /// next event or key.
    pub(super) fn note_place(&mut self) {
        let (now, trail) = (self.place(), &mut self.trail);
        if trail.now.as_ref() == Some(&now) {
            return;
        }
        if let Some(old) = trail.now.replace(now) {
            trail.forward.clear();
            trail.back.push(old);
            if trail.back.len() > LIMIT {
                trail.back.remove(0);
            }
        }
    }

    pub(super) fn travel(&mut self, win: &Window, back: bool) {
        self.note_place();
        if self.properties.is_some() {
            if back {
                self.close_properties(win);
            }
            return;
        }
        let trail = &mut self.trail;
        let (from, to) = match back {
            true => (&mut trail.back, &mut trail.forward),
            false => (&mut trail.forward, &mut trail.back),
        };
        let Some(next) = from.pop() else { return };
        to.extend(trail.now.replace(next.clone()));
        match next {
            Place::Processes => self.switch(win, false),
            Place::File(file) => self.inspect(win, file),
            Place::Section(section) => self.open_section(win, section),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::window::{Event, Modifiers, Screen};
    use new_win::native::tasks::Surface;
    use windows::{Win32::UI::Input::KeyboardAndMouse::*, core::Result};

    #[test]
    fn the_way_back_leads_over_the_pages_that_were_open() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        win.resize_hidden(1584, 960)?;
        let mut m = Manager::new(&mut win)?;
        m.reading = true;
        m.open_section(&win, Section::Services);
        let go = |m: &mut Manager, back| m.event(&win, Event::Travel(back, None));
        // Nothing was open before the first page.
        go(&mut m, true)?;
        assert_eq!(m.place(), Place::Section(Section::Services));
        m.switch(&win, false);
        m.event(&win, Event::Dismiss(win.handle))?;
        let file = Some(Request::Path("file.txt".into()));
        m.inspect(&win, file.clone());
        m.event(&win, Event::Dismiss(win.handle))?;
        // The same page once more is no step.
        m.open_section(&win, Section::System);
        m.event(&win, Event::Dismiss(win.handle))?;
        m.open_section(&win, Section::System);

        let all = [
            Place::Section(Section::Services),
            Place::Processes,
            Place::File(file),
            Place::Section(Section::System),
        ];
        for place in all[..3].iter().rev().chain(&all[..1]) {
            go(&mut m, true)?;
            assert_eq!(&m.place(), place);
        }
        let alt = Modifiers {
            alt: true,
            ..Default::default()
        };
        for place in all[1..].iter().chain(&all[3..]) {
            assert!(m.key_with_modifiers(&win, VK_RIGHT, 0, alt));
            assert_eq!(&m.place(), place);
        }
        // A new page ends the way forward.
        go(&mut m, true)?;
        m.open_section(&win, Section::Users);
        go(&mut m, false)?;
        assert_eq!(m.place(), Place::Section(Section::Users));
        Ok(())
    }
}
