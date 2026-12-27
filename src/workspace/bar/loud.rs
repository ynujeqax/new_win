//! The volume for a moment above the bar, after its keys or the wheel over the
//! speaker. It takes neither the keyboard nor the mouse from anybody.
use super::{
    flyout::{self, Item, Panel, Style},
    *,
};
use new_win::taskbar::audio::Snapshot;

pub(super) const LEAVE: usize = 22;
const STAY: u32 = 1600;
const WIDTH: i32 = 292;

pub(super) struct View {
    pub panel: Panel,
}

fn items(win: &Window, sound: &Snapshot) -> Option<Vec<Item>> {
    let now = sound.output.master.as_ref()?;
    let level = now.level;
    let mark = super::sound::speaker(level);
    let words = match level.muted {
        true => win.tr("Muted", "Без звуку").to_owned(),
        false => win.percent(level.percent),
    };
    let shown = if level.muted { 0 } else { level.percent };
    Some(vec![
        Item::label([10, 12, 40, 40], Style::Glyph(20), mark),
        Item::label([56, 11, 136, 20], Style::Hint(false), &now.name),
        Item::label([192, 11, 84, 20], Style::Value, words),
        Item::label([56, 38, 220, 8], Style::Bar(shown), ""),
    ])
}

impl Bar {
    /// Nothing while a panel is open: that one shows the volume itself, or
    /// somebody works in it. The card of a screenshot has its own place.
    pub(super) fn show_volume(&mut self, win: &Window, sound: &Snapshot) {
        if self.busy() || self.turn.is_some() {
            return;
        }
        let Some(items) = items(win, sound) else {
            return;
        };
        if self.loud.is_none() {
            let title = win.tr("Volume", "Гучність");
            let Ok(mut panel) = Panel::new(win, flyout::LOW, title) else {
                return;
            };
            panel.passive = true;
            self.dismiss(win);
            self.loud = Some(View { panel });
        }
        let Some(view) = &mut self.loud else {
            return;
        };
        if view
            .panel
            .update(win, (WIDTH, 64), items, 0, false)
            .is_err()
        {
            self.loud = None;
            return;
        }
        win.timer(LEAVE, STAY);
    }

    pub(super) fn volume_leaves(&mut self, win: &Window) {
        win.stop_timer(LEAVE);
        self.loud = None;
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use new_win::taskbar::audio::{Control, Level, Target};

    pub fn speakers(percent: u8, muted: bool) -> Snapshot {
        let mut sound = Snapshot::default();
        sound.output.master = Some(Control {
            target: Target::Output("speakers".into()),
            name: "Динаміки (Realtek)".into(),
            image: None,
            level: Level { percent, muted },
            silent: false,
        });
        sound
    }
}
