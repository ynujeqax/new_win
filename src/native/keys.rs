//! The keys that open the Windows shell open new_win while its bar runs. A
//! keyboard hook lives in the process of the bar. It changes nothing in
//! Windows, so the keys are ordinary again once the bar ends, crashes or hangs.
//! No key is stored or passed on, only the command it stands for.
//! shortcut: Windows shows no keys to the hook while a program of an
//! administrator is in front. There the keys keep their usual meaning.
use std::{
    cell::RefCell,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{Sender, channel},
    },
};
use windows::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    System::{
        LibraryLoader::GetModuleHandleW,
        Threading::{
            GetCurrentThread, GetCurrentThreadId, SetThreadPriority, THREAD_PRIORITY_HIGHEST,
        },
    },
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Start,
    /// The search field of Start.
    Search,
    Files,
    Processes,
    /// A program of the bar, counted from 0.
    Program(u8),
    /// The same with Shift, with Ctrl and Shift, with Ctrl and with Alt.
    Another(u8),
    Elevated(u8),
    Next(u8),
    Menu(u8),
    /// The keyboard goes to the programs or to the status of the bar.
    Programs,
    Status,
    Quick,
    /// The menu of the Start button.
    System,
}

/// Modifier keys that are down before the current event.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Held {
    win: bool,
    ctrl: bool,
    shift: bool,
    alt: bool,
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Answer {
    /// Neither Windows nor the program in front sees the key.
    take: bool,
    /// Windows must not take the Windows key for a single press.
    mask: bool,
    /// What the command started may still come to the front.
    front: bool,
    run: Option<Command>,
}

#[derive(Default)]
struct Keys {
    /// The Windows key went down and nothing else since.
    alone: bool,
    /// A command of new_win was used with the Windows key.
    used: bool,
    /// Keys whose press was taken. Their repeats and release are taken too.
    taken: Vec<VIRTUAL_KEY>,
}

/// The settings can leave Win + S to Windows.
static SEARCH: AtomicBool = AtomicBool::new(true);

pub fn take_search(on: bool) {
    SEARCH.store(on, Ordering::Relaxed);
}

fn command(key: VIRTUAL_KEY, held: Held) -> Option<Command> {
    let Held {
        win,
        ctrl,
        shift,
        alt,
    } = held;
    // Windows would count the programs of its own taskbar, which is hidden.
    if let (VIRTUAL_KEY(n @ 0x31..=0x39), true) = (key, win) {
        let n = (n - 0x31) as u8;
        return match (ctrl, shift, alt) {
            (false, false, false) => Some(Command::Program(n)),
            (false, true, false) => Some(Command::Another(n)),
            (true, true, false) => Some(Command::Elevated(n)),
            (true, false, false) => Some(Command::Next(n)),
            (false, false, true) => Some(Command::Menu(n)),
            _ => None,
        };
    }
    match (win, ctrl, shift, alt) {
        (false, true, false, false) if key == VK_ESCAPE => Some(Command::Start),
        (false, true, true, false) if key == VK_ESCAPE => Some(Command::Processes),
        (true, false, false, false) => match key {
            VK_E => Some(Command::Files),
            VK_S if SEARCH.load(Ordering::Relaxed) => Some(Command::Search),
            VK_T => Some(Command::Programs),
            VK_B => Some(Command::Status),
            VK_A => Some(Command::Quick),
            VK_X => Some(Command::System),
            _ => None,
        },
        _ => None,
    }
}

impl Keys {
    fn key(&mut self, key: VIRTUAL_KEY, down: bool, held: Held) -> Answer {
        if matches!(key, VK_LWIN | VK_RWIN) {
            if !down {
                let alone = std::mem::take(&mut self.alone);
                let used = std::mem::take(&mut self.used);
                return Answer {
                    take: false,
                    mask: used || alone,
                    front: used,
                    run: alone.then_some(Command::Start),
                };
            }
            if !held.win {
                self.alone = held == Held::default();
                self.used = false;
                // A release can be missed, for example on the lock screen.
                self.taken.clear();
            }
            return Answer::default();
        }
        let known = self.taken.iter().position(|k| *k == key);
        if !down {
            return Answer {
                take: known.map(|n| self.taken.swap_remove(n)).is_some(),
                ..Default::default()
            };
        }
        self.alone = false;
        let Some(command) = command(key, held) else {
            if let Some(n) = known {
                self.taken.swap_remove(n);
            }
            return Answer::default();
        };
        self.used |= held.win;
        let fresh = known.is_none();
        if fresh {
            self.taken.push(key);
        }
        // Without a key between them, Alt opens the menu of a window and Ctrl
        // or Alt with Shift changes the keyboard layout.
        let more = fresh && held.win && (held.ctrl || held.shift || held.alt);
        Answer {
            take: true,
            mask: more,
            front: more,
            run: fresh.then_some(command),
        }
    }
}

type Send = Box<dyn Fn(Command) + std::marker::Send>;

struct Running {
    keys: Keys,
    /// The window of the bar.
    bar: HWND,
    send: Send,
}

thread_local! {
    static RUNNING: RefCell<Option<Running>> = const { RefCell::new(None) };
}

/// Marks the key press of this module, "new_win" in short.
const OWN: usize = 0x4e57_4b45;

fn held(key: VIRTUAL_KEY) -> bool {
    unsafe { GetAsyncKeyState(i32::from(key.0)) < 0 }
}

/// A key without a meaning between the press and the release of the Windows key.
fn mask() {
    let key = |flags| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(0xe8),
                dwFlags: flags,
                dwExtraInfo: OWN,
                ..Default::default()
            },
        },
    };
    let keys = [key(KEYBD_EVENT_FLAGS(0)), key(KEYEVENTF_KEYUP)];
    unsafe { SendInput(&keys, size_of::<INPUT>() as i32) };
}

/// Whether the bar can carry out a command now. While it hangs or waits for an
/// answer to a question, Windows gets every key.
fn answers(bar: HWND) -> bool {
    unsafe {
        IsWindow(Some(bar)).as_bool()
            && IsWindowEnabled(bar).as_bool()
            && !IsHungAppWindow(bar).as_bool()
    }
}

fn event(message: u32, event: &KBDLLHOOKSTRUCT) -> bool {
    let down = matches!(message, WM_KEYDOWN | WM_SYSKEYDOWN);
    let modifiers = Held {
        win: held(VK_LWIN) || held(VK_RWIN),
        ctrl: held(VK_CONTROL),
        shift: held(VK_SHIFT),
        alt: held(VK_MENU),
    };
    // The masking key comes back here, so nothing may be borrowed then.
    let answer = RUNNING.with_borrow_mut(|running| {
        let running = running.as_mut()?;
        let answer = running
            .keys
            .key(VIRTUAL_KEY(event.vkCode as u16), down, modifiers);
        if answer == Answer::default() {
            return None;
        }
        if !answers(running.bar) {
            running.keys = Keys::default();
            return None;
        }
        if let Some(command) = answer.run {
            (running.send)(command);
        }
        Some(answer)
    });
    let Some(answer) = answer else {
        return false;
    };
    if answer.mask {
        mask();
    }
    // Windows takes the right to come to the front from every program at the
    // next press, and the mask is one. What the command has just started has no
    // window yet.
    if answer.front {
        allow_front();
    }
    answer.take
}

unsafe extern "system" fn hook(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let key = unsafe { &*(l.0 as *const KBDLLHOOKSTRUCT) };
        if key.dwExtraInfo != OWN && event(w.0 as u32, key) {
            return LRESULT(1);
        }
    }
    unsafe { CallNextHookEx(None, code, w, l) }
}

/// The keys belong to new_win until this is dropped.
pub struct Hook(u32);

impl Hook {
    pub fn start(bar: HWND, send: impl Fn(Command) + std::marker::Send + 'static) -> Option<Self> {
        let bar = bar.0 as usize;
        let (ready, started) = channel();
        std::thread::Builder::new()
            .name("new_win.keys".into())
            .spawn(move || serve(HWND(bar as *mut _), Box::new(send), ready))
            .ok()?;
        started.recv().ok().map(Self)
    }
}

impl Drop for Hook {
    fn drop(&mut self) {
        let _ = unsafe { PostThreadMessageW(self.0, WM_QUIT, WPARAM(0), LPARAM(0)) };
    }
}

/// Every key of the computer waits for this thread, so it does nothing else.
fn serve(bar: HWND, send: Send, ready: Sender<u32>) {
    RUNNING.set(Some(Running {
        keys: Keys::default(),
        bar,
        send,
    }));
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
        let mut msg = MSG::default();
        // The queue must exist before anyone can post the end.
        let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
        let module = GetModuleHandleW(None).ok().map(Into::into);
        let Ok(hook) = SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook), module, 0) else {
            return;
        };
        if ready.send(GetCurrentThreadId()).is_ok() {
            while GetMessageW(&mut msg, None, 0, 0).0 > 0 {}
        }
        let _ = UnhookWindowsHookEx(hook);
    }
}

/// Let the window that a key opens come to the front. Windows allows this only
/// to the process of the last input, so an empty movement of the mouse is sent.
pub fn allow_front() {
    let input = INPUT {
        r#type: INPUT_MOUSE,
        ..Default::default()
    };
    unsafe {
        SendInput(&[input], size_of::<INPUT>() as i32);
        let _ = AllowSetForegroundWindow(ASFW_ANY);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIN: Held = Held {
        win: true,
        ctrl: false,
        shift: false,
        alt: false,
    };
    const NONE: Held = Held { win: false, ..WIN };

    fn take(run: Option<Command>) -> Answer {
        Answer {
            take: true,
            run,
            ..Default::default()
        }
    }
    fn release(run: Option<Command>) -> Answer {
        Answer {
            take: false,
            mask: true,
            // Start asks for the front itself, after the release.
            front: run.is_none(),
            run,
        }
    }

    #[test]
    fn a_bar_that_waits_for_an_answer_leaves_the_keys_to_windows() {
        unsafe {
            let class = windows::core::w!("STATIC");
            let (ex, style) = (WINDOW_EX_STYLE(0), WS_POPUP);
            let bar = CreateWindowExW(ex, class, None, style, 0, 0, 0, 0, None, None, None, None);
            let bar = bar.unwrap();
            assert!(answers(bar));
            // A question disables its owner.
            let _ = EnableWindow(bar, false);
            assert!(!answers(bar));
            let _ = EnableWindow(bar, true);
            assert!(answers(bar));
            DestroyWindow(bar).unwrap();
            assert!(!answers(bar));
        }
    }

    #[test]
    fn only_a_single_press_of_the_windows_key_opens_start() {
        let mut keys = Keys::default();
        let pass = Answer::default();
        assert_eq!(keys.key(VK_LWIN, true, NONE), pass);
        assert_eq!(keys.key(VK_LWIN, true, WIN), pass, "a repeat");
        assert_eq!(keys.key(VK_LWIN, false, WIN), release(Some(Command::Start)));
        // Win+R, Win+L and the rest belong to Windows, also without a release.
        for (other, up) in [(VK_R, true), (VK_L, false), (VK_LSHIFT, true)] {
            assert_eq!(keys.key(VK_LWIN, true, NONE), pass);
            assert_eq!(keys.key(other, true, WIN), pass);
            if up {
                assert_eq!(keys.key(other, false, WIN), pass);
                assert_eq!(keys.key(VK_LWIN, false, WIN), pass);
            }
        }
        // After the lock screen the next press is a single one again.
        assert_eq!(keys.key(VK_LWIN, true, NONE), pass);
        assert_eq!(keys.key(VK_LWIN, false, WIN), release(Some(Command::Start)));
        let ctrl = Held { ctrl: true, ..NONE };
        assert_eq!(keys.key(VK_LWIN, true, ctrl), pass);
        assert_eq!(keys.key(VK_LWIN, false, ctrl), pass);
    }

    #[test]
    fn a_command_runs_once_and_windows_never_sees_its_key() {
        let mut keys = Keys::default();
        keys.key(VK_LWIN, true, NONE);
        assert_eq!(keys.key(VK_E, true, WIN), take(Some(Command::Files)));
        assert_eq!(keys.key(VK_E, true, WIN), take(None), "a repeat");
        assert_eq!(keys.key(VK_E, false, WIN), take(None));
        assert_eq!(keys.key(VK_3, true, WIN), take(Some(Command::Program(2))));
        // The Windows key goes up first. The digit does not reach a program.
        assert_eq!(keys.key(VK_LWIN, false, WIN), release(None));
        assert_eq!(keys.key(VK_3, false, NONE), take(None));
        assert_eq!(keys.key(VK_3, true, NONE), Answer::default());

        // A missed release does not swallow the letter later.
        keys.key(VK_LWIN, true, NONE);
        keys.key(VK_E, true, WIN);
        assert_eq!(keys.key(VK_E, true, NONE), Answer::default());
        assert_eq!(keys.key(VK_E, false, NONE), Answer::default());
    }

    #[test]
    fn a_number_opens_the_program_of_this_bar_whatever_is_held_with_it() {
        let held = |ctrl, shift, alt| Held {
            win: true,
            ctrl,
            shift,
            alt,
        };
        for (with, wanted) in [
            (held(false, true, false), Some(Command::Another(1))),
            (held(true, true, false), Some(Command::Elevated(1))),
            (held(true, false, false), Some(Command::Next(1))),
            (held(false, false, true), Some(Command::Menu(1))),
            (held(true, false, true), None),
        ] {
            assert_eq!(command(VK_2, with), wanted);
            let mut keys = Keys::default();
            keys.key(VK_LWIN, true, NONE);
            let answer = keys.key(VK_2, true, with);
            // Neither the menu of a window nor another layout comes of it, and
            // the program may still come to the front.
            let known = wanted.is_some();
            let first = Answer {
                take: known,
                mask: known,
                front: known,
                run: wanted,
            };
            assert_eq!(answer, first);
            assert_eq!(keys.key(VK_2, true, with).run, None, "a repeat");
        }
        // Not for the other commands.
        let ctrl = Held { ctrl: true, ..NONE };
        let answer = Keys::default().key(VK_ESCAPE, true, ctrl);
        assert_eq!(answer, take(Some(Command::Start)));
    }

    #[test]
    fn a_started_program_may_come_to_the_front_after_a_short_press() {
        for key in [VK_E, VK_3] {
            // Either key can go up first.
            for order in [[key, VK_LWIN], [VK_LWIN, key]] {
                let mut keys = Keys::default();
                keys.key(VK_LWIN, true, NONE);
                assert!(keys.key(key, true, WIN).run.is_some());
                for up in order {
                    let answer = keys.key(up, false, WIN);
                    assert_eq!((answer.mask, answer.front), (up == VK_LWIN, up == VK_LWIN));
                }
            }
        }
        // Nothing of new_win was started here.
        let mut keys = Keys::default();
        keys.key(VK_LWIN, true, NONE);
        keys.key(VK_R, true, WIN);
        assert_eq!(keys.key(VK_LWIN, false, WIN), Answer::default());
    }

    #[test]
    fn escape_opens_start_or_processes_and_other_modifiers_stay_with_windows() {
        let ctrl = Held { ctrl: true, ..NONE };
        let both = Held {
            shift: true,
            ..ctrl
        };
        assert_eq!(command(VK_ESCAPE, ctrl), Some(Command::Start));
        assert_eq!(command(VK_ESCAPE, both), Some(Command::Processes));
        for held in [NONE, WIN, Held { alt: true, ..ctrl }] {
            assert_eq!(command(VK_ESCAPE, held), None);
        }
        assert_eq!(command(VK_X, WIN), Some(Command::System));
        for held in [ctrl, both, Held { shift: true, ..WIN }] {
            assert_eq!(command(VK_E, held), None);
        }
        for held in [NONE, ctrl, both] {
            assert_eq!(command(VK_1, held), None);
        }
        for key in [VK_0, VK_D, VK_I, VK_R, VK_L, VK_V, VK_TAB, VK_Q, VK_N] {
            assert_eq!(command(key, WIN), None);
        }
        assert_eq!(command(VK_S, WIN), Some(Command::Search));
        // A picture of the screen.
        assert_eq!(command(VK_S, Held { shift: true, ..WIN }), None);
        take_search(false);
        assert_eq!(command(VK_S, WIN), None);
        take_search(true);
    }
}
