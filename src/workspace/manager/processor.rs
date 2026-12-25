//! How the details of the processor are divided: one chart for all of it, one
//! for each core or one for each logical processor.
use super::{performance::Resource, *};
use crate::workspace::window::Menu;
use new_win::native::hardware;

const NOTE: &str = "manager-processor.txt";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum View {
    Overall,
    Cores,
    #[default]
    Threads,
}

impl View {
    const ALL: [Self; 3] = [Self::Overall, Self::Cores, Self::Threads];

    fn word(self) -> &'static str {
        match self {
            Self::Overall => "overall",
            Self::Cores => "cores",
            Self::Threads => "threads",
        }
    }

    /// Short, for the button. The charts use the same words.
    pub(super) fn label(self, win: &Window) -> &'static str {
        match self {
            Self::Overall => win.tr("Overall", "Загалом"),
            Self::Cores => win.tr("Cores", "Ядра"),
            Self::Threads => win.tr("Threads", "Потоки"),
        }
    }

    fn title(self, win: &Window) -> &'static str {
        match self {
            Self::Threads => win.tr("Logical processors", "Логічні процесори"),
            _ => self.label(win),
        }
    }
}

/// The places of the threads of every core among `count` processors. None when
/// Windows describes other processors than it measures.
pub(super) fn cores(count: usize) -> Option<Vec<Vec<usize>>> {
    places(&hardware::topology(), count)
}

fn places(cores: &[Vec<(u16, u32)>], count: usize) -> Option<Vec<Vec<usize>>> {
    let mut all: Vec<_> = cores.iter().flatten().collect();
    all.sort();
    let place = |id| all.binary_search(&id).ok();
    (count > 0 && all.len() == count).then(|| {
        cores
            .iter()
            .map(|core| core.iter().map(place).collect())
            .collect()
    })?
}

/// A core is as busy as its threads on average. A missing thread hides it.
pub(super) fn load(threads: &[usize], loads: &[Option<f64>]) -> Option<f64> {
    let sum = threads
        .iter()
        .map(|&n| *loads.get(n)?)
        .sum::<Option<f64>>()?;
    Some(sum / threads.len() as f64)
}

impl Manager {
    pub(super) fn start_view(&mut self) {
        let text = fields::note(NOTE).and_then(|path| std::fs::read_to_string(path).ok());
        let saved = |view: &View| text.as_deref().map(str::trim) == Some(view.word());
        self.performance.view = View::ALL.into_iter().find(saved).unwrap_or_default();
    }

    /// The choice belongs to the last minute of the processor. The records of
    /// longer periods hold only the whole.
    pub(super) fn view_offered(&self) -> bool {
        self.performance.detail == Some(Resource::Processor) && self.timeline.period.is_none()
    }

    pub(super) fn choose_view(&mut self, win: &Window, button: u16) -> Result<()> {
        let now = self.performance.view;
        let known = cores(self.performance.threads()).is_some();
        let mut menu = Menu::default();
        for (n, view) in (1..).zip(View::ALL) {
            let possible = known || view != View::Cores;
            menu.option(n, view.title(win), view == now, possible);
        }
        let chosen = usize::from(menu.show(win, button)?);
        let Some(&view) = chosen.checked_sub(1).and_then(|n| View::ALL.get(n)) else {
            return Ok(());
        };
        self.show_view(win, view);
        fields::keep(win, NOTE, view.word());
        Ok(())
    }

    fn show_view(&mut self, win: &Window, view: View) {
        self.performance.view = view;
        self.show_resource(win, Some(Resource::Processor));
    }
}

#[cfg(test)]
mod tests {
    use super::{super::sections::ACTION, *};

    #[test]
    fn threads_find_their_core_in_the_order_of_the_counters() {
        // The second group counts its processors from zero again.
        let cores = [vec![(0, 0), (0, 2)], vec![(0, 1), (0, 10)], vec![(1, 0)]];
        let found = places(&cores, 5).unwrap();
        assert_eq!(found, [vec![0, 2], vec![1, 3], vec![4]]);
        assert_eq!(places(&cores, 4), None);
        assert_eq!(places(&[], 0), None);
        let loads = [Some(10.0), Some(50.0), Some(30.0), None];
        assert_eq!(load(&found[0], &loads), Some(20.0));
        assert_eq!(load(&found[1], &loads), None);
        assert_eq!(load(&found[2], &loads), None);
    }

    #[test]
    fn the_choice_is_offered_only_for_the_last_minute_of_the_processor() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        win.resize_hidden(1584, 960)?;
        m.open_section(&win, Section::Performance);
        assert!(!m.view_offered());
        m.show_resource(&win, Some(Resource::Processor));
        assert!(m.view_offered());
        for view in View::ALL {
            m.show_view(&win, view);
            assert!(m.view_offered());
            assert_eq!(win.value(ACTION + 1), view.label(&win));
        }
        m.show_period(&win, new_win::load::Period::ALL.into_iter().next());
        assert!(!m.view_offered());
        m.show_period(&win, None);
        m.show_resource(&win, Some(Resource::Memory));
        assert!(!m.view_offered() && win.placed(ACTION + 1).is_none());
        Ok(())
    }
}
