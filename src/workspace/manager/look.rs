//! What the file panel shows besides the report: a picture of the file, the
//! icons of the programs and how the chosen one has opened the file. Every
//! reading opens the file for a moment, so it never runs beside a check, which
//! would name this program as one more user.
use super::{glance::Glance, rows::Known, *};
use crate::surface::Surface as Pixels;
use new_win::native::{
    local::image::{self, Bitmap},
    shell::{self, Icon},
};
use std::{collections::HashMap, os::windows::fs::MetadataExt};
use windows::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS, FILE_ATTRIBUTE_RECALL_ON_OPEN,
};

pub(super) type Instance = (u32, u64);

#[derive(Default)]
pub(super) struct Look {
    pub size: Option<u64>,
    /// Whether it is the content of the file, not an icon.
    pub cover: bool,
    pub picture: Option<Rc<Pixels>>,
    /// Larger icons than those of the process table.
    pub icons: Known,
    /// The rights of the open handles. None when there was no such handle.
    pub access: HashMap<Instance, Option<u32>>,
    /// None when Windows does not show what the process has open.
    pub open: HashMap<Instance, Option<Glance>>,
    /// Whose lines are in the short list.
    pub glanced: Cell<Option<(Instance, bool)>>,
    /// How many programs the last answer had. The next one keeps their place.
    pub users: Cell<i32>,
    reading: bool,
    asking: bool,
}

pub(super) struct Found {
    pub size: u64,
    content: Option<Bitmap>,
    icon: Option<Icon>,
    programs: Vec<(PathBuf, Option<Icon>)>,
}

impl Look {
    pub(super) fn busy(&self) -> bool {
        self.reading || self.asking
    }

    /// Another check of the same file keeps its picture until the next one.
    pub(super) fn forget(&mut self, same: bool) {
        self.access.clear();
        self.open.clear();
        if !same {
            (self.size, self.picture, self.cover) = (None, None, false);
        }
    }
}

impl Found {
    pub(super) fn read(
        path: &Path,
        programs: &[PathBuf],
        (large, small): (i32, i32),
    ) -> Option<Self> {
        let made_up = scene::picture();
        let path = made_up.as_deref().unwrap_or(path);
        let about = std::fs::metadata(path).ok()?;
        let away = FILE_ATTRIBUTE_OFFLINE
            | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS
            | FILE_ATTRIBUTE_RECALL_ON_OPEN;
        // A picture is not worth a download.
        let here = about.file_attributes() & away.0 == 0;
        let content = (here && image::named(path))
            .then(|| image::wallpaper(path).ok())
            .flatten();
        let icon = match content {
            None => shell::file_icons(&[path.to_owned()], large)
                .pop()
                .and_then(|found| found.1),
            Some(_) => None,
        };
        Some(Self {
            size: made_up.as_ref().map_or(about.len(), |_| scene::PICTURE),
            content,
            icon,
            programs: shell::file_icons(programs, small),
        })
    }
}

impl Found {
    /// The picture of the file, and whether it is its content.
    pub(super) fn pictures(&self) -> (Option<Rc<Pixels>>, bool) {
        let content = self.content.as_ref().and_then(Pixels::from_image);
        let cover = content.is_some();
        let icon = || self.icon.as_ref().and_then(Pixels::from_icon);
        (content.or_else(icon).map(Rc::new), cover)
    }
}

/// "PNG image" describes a file by its name only, never by its content.
pub(super) fn kind(win: &Window, path: &Path) -> String {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    let (en, uk) = if image::named(path) {
        ("image", "Зображення")
    } else {
        ("file", "Файл")
    };
    match ext.to_uppercase() {
        ext if ext.is_empty() => win.tr("File", "Файл").into(),
        ext if win.uk() => format!("{uk} {ext}"),
        ext => format!("{ext} {en}"),
    }
}

impl Manager {
    pub(super) fn read_look(&mut self, win: &Window, programs: Vec<PathBuf>) {
        let Some(file) = self.file.as_ref().filter(|_| !cfg!(test)) else {
            return;
        };
        let (file, generation) = (file.path().to_owned(), self.generation);
        let sides = (win.px(48), win.px(32));
        self.look.reading = self.jobs.submit(move || {
            let found = Found::read(&file, &programs, sides);
            Reply::Look(generation, found.map(Box::new))
        });
    }

    pub(super) fn show_look(&mut self, win: &Window, generation: u64, found: Option<Box<Found>>) {
        self.look.reading = false;
        if generation == self.generation
            && self.file_page
            && let Some(found) = found
        {
            let pixels = |icon: Icon| Pixels::from_icon(&icon).map(Rc::new);
            self.look.size = Some(found.size);
            (self.look.picture, self.look.cover) = found.pictures();
            let programs = found.programs.into_iter();
            let programs = programs.map(|(path, icon)| (path, icon.and_then(pixels)));
            self.look.icons.borrow_mut().extend(programs);
            win.repaint(USERS);
            self.user_detail(win);
        }
        self.ask_others(win);
        self.run_inspection(win);
    }

    /// One process at a time: everything it has open is asked for its name.
    pub(super) fn ask_access(&mut self, (pid, started): Instance) {
        if cfg!(test) || self.look.busy() || self.look.open.contains_key(&(pid, started)) {
            return;
        }
        let Some(file) = &self.file else { return };
        let (file, generation) = (file.path().to_owned(), self.generation);
        self.look.asking = self.jobs.submit(move || {
            let file = std::fs::canonicalize(&file).unwrap_or(file);
            let all = scene::handles(pid, started).ok();
            let found = all.map(|all| Glance::new(all, &file));
            Reply::Access(generation, (pid, started), found)
        });
    }

    /// The short table names the access of every user of the file. A new check
    /// goes first.
    pub(super) fn ask_others(&mut self, win: &Window) {
        if !self.scoped() || self.requested.is_some() {
            return;
        }
        let users = self.model.rows.iter().filter_map(|row| match row.key {
            Some(Key::Process(pid, started)) => Some((pid, started)),
            _ => None,
        });
        let next = users
            .into_iter()
            .find(|user| !self.look.open.contains_key(user));
        if let Some(user) = next {
            self.ask_access(user);
        }
        self.render(win, false);
    }

    /// In the order of the short table. That no open handle was found is an
    /// answer too.
    pub(super) fn accesses(&self, win: &Window) -> Vec<String> {
        let access = |row: &Row| {
            let Some(Key::Process(pid, started)) = row.key else {
                return "—";
            };
            match self.look.access.get(&(pid, started)) {
                Some(Some(mask)) => handles::file_access(win, *mask),
                Some(None) => win.tr("Not confirmed", "Не підтверджено"),
                None => win.tr("Checking…", "Перевіряється…"),
            }
        };
        let rows = self.model.rows.iter();
        rows.map(|row| access(row).to_owned()).collect()
    }

    pub(super) fn show_access(
        &mut self,
        win: &Window,
        generation: u64,
        user: Instance,
        found: Option<Glance>,
    ) {
        self.look.asking = false;
        if generation == self.generation && self.file_page {
            // What was learned with administrator rights stays.
            let access = found.as_ref().and_then(|glance| glance.access);
            self.look.access.entry(user).or_insert(access);
            self.look.open.insert(user, found);
            // Another process may have been chosen meanwhile.
            self.user_detail(win);
        }
        self.ask_others(win);
        self.run_inspection(win);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use new_win::native::handles;
    use std::fs;

    #[test]
    fn the_file_is_seen_with_the_rights_it_was_opened_with() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("new-win-look-{}", std::process::id()));
        fs::create_dir(&root)?;
        let path = root.join("Файл.txt");
        fs::write(&path, b"12345")?;
        let pid = std::process::id();
        let started = processes::identity(pid).unwrap().0;
        let ask = || {
            let full = fs::canonicalize(&path).unwrap();
            handles::list(pid, started).unwrap().access(&full)
        };
        assert_eq!(ask(), None);
        let reader = fs::File::open(&path)?;
        let read = ask().unwrap();
        assert!(read & 1 != 0 && read & 2 == 0);
        let writer = fs::OpenOptions::new().write(true).open(&path)?;
        assert_eq!(ask().unwrap() & 3, 3);
        drop((reader, writer));

        let exe = std::env::current_exe()?;
        let found = Found::read(&path, std::slice::from_ref(&exe), (48, 32)).unwrap();
        assert!(found.size == 5 && found.content.is_none() && found.icon.is_some());
        assert_eq!(found.programs[0].0, exe);
        // A name alone does not make a picture.
        let fake = root.join("fake.png");
        fs::write(&fake, b"not a picture")?;
        assert!(Found::read(&fake, &[], (48, 32)).unwrap().content.is_none());
        assert!(Found::read(&root.join("gone"), &[], (48, 32)).is_none());
        for file in [path, fake] {
            fs::remove_file(file)?;
        }
        fs::remove_dir(root)
    }

    #[test]
    fn a_program_gets_its_larger_icon_and_the_file_its_picture() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        win.resize_hidden(1584, 960)?;
        let mut m = Manager::new(&mut win)?;
        m.reading = true;
        m.look.reading = true;
        // A program with an icon of its own, the test program has none.
        let exe = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("explorer.exe");
        m.inspect(&win, Some(Request::Path(exe.clone())));
        assert!(
            m.requested.is_some() && !m.inspecting,
            "not beside a reading"
        );
        let found = Found::read(&exe, std::slice::from_ref(&exe), (48, 32)).unwrap();
        m.show_look(&win, m.generation, Some(found.into()));
        assert!(m.inspecting && m.look.picture.is_some() && !m.look.cover);
        assert!(m.look.icons.borrow()[&exe].is_some());
        assert!(win.value(FILE_CARD).contains("MB"));
        // Not from an earlier check.
        m.look.forget(false);
        m.show_look(&win, m.generation - 1, None);
        assert!(m.look.picture.is_none());
        Ok(())
    }
}
