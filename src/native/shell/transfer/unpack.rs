//! Takes files out of an archive. They are first written into an unfinished
//! folder inside the destination, where nothing else is. Only whole files leave
//! it, by the same steps as files that are moved, so names that are taken are
//! asked about in the same way and a cancelled one leaves nothing behind.
use super::*;
use crate::native::archive::{Chosen, Entry, Fault, Kind, REPEATS, Reader, behind, parts};
use std::io::{Read, Write};

const ZONE: &str = ":Zone.Identifier";

/// Everything that is still inside goes away with it.
pub(super) struct Staging(pub(super) PathBuf);

impl Drop for Staging {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Where an entry goes inside the chosen folder. A name in an archive can be
/// anything, so one that Windows would read differently is refused.
fn inside(name: &str) -> Option<PathBuf> {
    let mut path = PathBuf::new();
    if name.starts_with(['/', '\\']) {
        return None;
    }
    for part in parts(name) {
        if !allowed(part) {
            return None;
        }
        path.push(part);
    }
    Some(path)
}

/// Whether Windows takes it as the name of one item and nothing else.
pub(super) fn allowed(part: &str) -> bool {
    let bad = |c: char| c < ' ' || "<>:\"|?*/\\".contains(c);
    !part.is_empty() && !part.ends_with(['.', ' ']) && !part.contains(bad) && !device(part)
}

/// Such a name means a device in every folder.
pub(in crate::native::shell) fn device(part: &str) -> bool {
    let stem = part.split('.').next().unwrap_or_default().trim_end();
    let stem = stem.to_ascii_uppercase();
    if matches!(&*stem, "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$") {
        return true;
    }
    let number = stem.strip_prefix("COM").or(stem.strip_prefix("LPT"));
    number.is_some_and(|n| {
        let mut signs = n.chars();
        matches!(
            (signs.next(), signs.next()),
            (Some('0'..='9' | '¹' | '²' | '³'), None)
        )
    })
}

fn beside(path: &Path, stream: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(stream);
    name.into()
}

/// The note that a file came from the internet. Its contents came with it.
fn origin(archive: &Path) -> Vec<u8> {
    let mut note = Vec::new();
    if let Ok(file) = File::open(beside(archive, ZONE)) {
        let _ = file.take(0x1_0000).read_to_end(&mut note);
    }
    note
}

/// Returns the topmost folder that had to be made.
pub(super) fn make_place(folder: &Path) -> io::Result<Option<PathBuf>> {
    let absent = |path: &&Path| !path.exists();
    let top = folder.ancestors().take_while(absent).last();
    fs::create_dir_all(folder)?;
    Ok(top.map(Path::to_owned))
}

/// Folders made for the contents go away when there are none.
pub(super) fn unmake(folder: &Path, made: &Path) {
    for path in folder.ancestors().take_while(|path| path.starts_with(made)) {
        if fs::remove_dir(path).is_err() {
            break;
        }
    }
}

fn full(problem: &Problem) -> bool {
    problem.is(&[
        ERROR_DISK_FULL,
        ERROR_HANDLE_DISK_FULL,
        ERROR_DISK_QUOTA_EXCEEDED,
    ])
}

impl Transfer {
    /// The password is only for this one and is not kept after it. Without a
    /// choice everything comes out.
    pub fn unpack(
        archive: PathBuf,
        folder: PathBuf,
        secret: Option<String>,
        chosen: Option<Chosen>,
    ) -> Self {
        let mut transfer = Self::new(Vec::new(), folder, true);
        transfer.sources = vec![archive];
        transfer.task = Task::Extract;
        transfer.secret = Mutex::new(secret);
        transfer.chosen = chosen;
        transfer
    }

    fn takes(&self, entry: &Entry) -> bool {
        self.chosen.as_ref().is_none_or(|c| c.takes(&entry.name))
    }

    /// Nothing comes back when the user cancelled it.
    pub(super) fn contents(&self, plan: &mut Plan) -> io::Result<Option<Staging>> {
        let secret = self.secret.lock().unwrap_or_else(|e| e.into_inner()).take();
        plan.made = make_place(&plan.folder)?;
        plan.place = Some(Mark::read(&plan.folder)?);
        self.save(plan);
        loop {
            plan.refused.clear();
            plan.torn = None;
            let problem = match self.stage(plan, secret.as_deref()) {
                Ok(staging) => return Ok(Some(staging)),
                Err(Halt::Failed(problem)) => problem,
                Err(_) => return Ok(None),
            };
            if !self.stuck(plan, problem)? {
                return Ok(None);
            }
        }
    }

    /// The chosen folder and not another one that has its path now.
    pub(super) fn at_place(&self, plan: &Plan) -> Result<(), Halt> {
        let now = Mark::read(&plan.folder)?;
        if plan.place.is_some_and(|place| now.same(&place)) {
            return Ok(());
        }
        Err(Halt::Failed(Problem::Os(ERROR_PATH_NOT_FOUND.0 as i32)))
    }

    /// Asks about a full or missing disk. True when all of it begins again,
    /// false when the user cancelled it. Other problems end it.
    pub(super) fn stuck(&self, plan: &mut Plan, problem: Problem) -> io::Result<bool> {
        let found = if full(&problem) {
            Obstacle::Space {
                need: self.shared().status.total,
                free: free_space(&plan.folder),
            }
        } else if self.at_place(plan).is_err() {
            Obstacle::DestinationGone
        } else {
            let Problem::Os(code) = problem else {
                return Err(io::ErrorKind::InvalidData.into());
            };
            return Err(io::Error::from_raw_os_error(code));
        };
        match self.ask(Phase::Blocked(found)) {
            Err(Stopped) => return Ok(false),
            Ok(Answer::Folder(folder)) => {
                if let Ok(place) = Mark::read(&folder) {
                    if let Some(made) = plan.made.take() {
                        unmake(&plan.folder, &made);
                    }
                    plan.place = Some(place);
                    plan.folder = folder.clone();
                    self.save(plan);
                    self.shared().status.destination = folder;
                }
            }
            Ok(_) => {}
        }
        Ok(true)
    }

    fn stage(&self, plan: &mut Plan, secret: Option<&str>) -> Result<Staging, Halt> {
        let staging = Staging(plan.folder.join(format!("~{:x}.partial", self.id)));
        if let Err(halt) = self.at_place(plan) {
            std::mem::forget(staging);
            return Err(halt);
        }
        if let Err(error) = fs::create_dir(&staging.0) {
            // Not ours to remove.
            std::mem::forget(staging);
            return Err(error.into());
        }
        let archive = &self.sources[0];
        let (mut total, mut count) = (0u64, 0);
        // shortcut: a packed tar is read twice, count compressed bytes instead
        // if that is too slow. The second time reports what is wrong with it.
        if let Ok(mut reader) = Reader::open(archive, secret) {
            while let Ok(Some(entry)) = reader.entry() {
                self.gate().map_err(|_| Halt::Stopped)?;
                if entry.kind == Kind::File && self.takes(&entry) {
                    total = total.saturating_add(entry.size.unwrap_or(0));
                    count += 1;
                }
            }
        }
        {
            let mut shared = self.shared();
            let status = &mut shared.status;
            (status.bytes, status.total) = (0, total);
            (status.files, status.count) = (0, count);
            status.phase = Phase::Running;
        }
        // Zero also means that the disk did not tell.
        let free = free_space(&plan.folder);
        #[cfg(test)]
        let free = match self.fault.lock().unwrap().take() {
            Some(_) => 1,
            None => free,
        };
        if free > 0 && total > free {
            return Err(Halt::Failed(Problem::Os(ERROR_DISK_FULL.0 as i32)));
        }
        // A removed disk is not a damaged archive.
        let lost = |fault: Fault| match File::open(archive) {
            Err(error) => error.into(),
            Ok(_) => Problem::Archive(fault),
        };
        let note = origin(archive);
        let mut reader = match Reader::open(archive, secret) {
            Ok(reader) => reader,
            Err(fault) => {
                plan.torn = Some((archive.clone(), lost(fault)));
                return Ok(staging);
            }
        };
        let mut buffer = vec![0; 256 * 1024];
        let (mut seen, mut repeats) = (0, 0);
        let mut found = self.chosen.is_none();
        loop {
            self.gate().map_err(|_| Halt::Stopped)?;
            let entry = match reader.entry() {
                Ok(Some(entry)) => entry,
                Ok(None) => {
                    // The archive is not the one that was on screen.
                    if !found {
                        plan.torn = Some((archive.clone(), Problem::Changed));
                    }
                    return Ok(staging);
                }
                Err(fault) => {
                    plan.torn = Some((archive.clone(), lost(fault)));
                    return Ok(staging);
                }
            };
            seen += 1;
            if !self.takes(&entry) {
                continue;
            }
            found = true;
            let base = self.shared().status.bytes;
            match self.take_out(&mut reader, &entry, &staging.0, &note, &mut buffer) {
                Ok(()) => {
                    self.shared().status.files += usize::from(entry.kind == Kind::File);
                }
                Err(Halt::Failed(problem)) if !full(&problem) && staging.0.is_dir() => {
                    self.shared().status.bytes = base;
                    plan.refused.push((PathBuf::from(entry.name), problem));
                }
                Err(halt) => return Err(halt),
            }
            if reader.is_broken() {
                // Files after a damaged one can still be whole.
                repeats += 1;
                let next = match repeats {
                    ..=REPEATS => behind(archive, secret, seen, || self.gate().is_ok()),
                    _ => None,
                };
                self.gate().map_err(|_| Halt::Stopped)?;
                let Some(next) = next else {
                    plan.torn = Some((archive.clone(), lost(Fault::Damaged)));
                    return Ok(staging);
                };
                reader = next;
            }
        }
    }

    fn take_out(
        &self,
        reader: &mut Reader,
        entry: &Entry,
        staging: &Path,
        note: &[u8],
        buffer: &mut [u8],
    ) -> Result<(), Halt> {
        // The whole name is judged, also the part that is left out.
        let mut name = inside(&entry.name).ok_or(Problem::Name)?;
        if let Some(chosen) = &self.chosen {
            let rest = name.strip_prefix(chosen.base()).map(Path::to_owned);
            name = rest.map_err(|_| Problem::Name)?;
        }
        let path = staging.join(&name);
        match entry.kind {
            Kind::Folder => return Ok(fs::create_dir_all(path)?),
            Kind::Other => return Err(Halt::Failed(Problem::Link)),
            Kind::File => {}
        }
        let (Some(last), Some(parent)) = (name.file_name(), path.parent()) else {
            return Err(Halt::Failed(Problem::Name));
        };
        self.shared().status.current = last.to_string_lossy().into_owned();
        fs::create_dir_all(parent)?;
        // Two entries can have one name, and neither may replace the other.
        let mut file = File::create_new(&path)?;
        let unfinished = Written(&path);
        let mut write = || -> Result<(), Halt> {
            if !note.is_empty() {
                // Some disks cannot keep it.
                let _ = fs::write(beside(&path, ZONE), note);
            }
            let mut written = 0u64;
            loop {
                let n = reader.read(buffer)?;
                if n == 0 {
                    break;
                }
                written += n as u64;
                // Space was counted by the size that the archive told.
                if entry.size.is_some_and(|size| written > size) {
                    return Err(Halt::Failed(Problem::Archive(Fault::Damaged)));
                }
                file.write_all(&buffer[..n])?;
                self.shared().status.bytes += n as u64;
                self.gate().map_err(|_| Halt::Stopped)?;
            }
            if entry.size.is_some_and(|size| written != size) {
                return Err(Halt::Failed(Problem::Archive(Fault::Damaged)));
            }
            if let Some(time) = entry.modified {
                let _ = file.set_modified(time);
            }
            Ok(())
        };
        let result = write();
        drop(file);
        result?;
        std::mem::forget(unfinished);
        Ok(())
    }
}

#[cfg(test)]
mod tests;
