//! Puts files into a new archive. It is written under a temporary name and gets
//! its own only when it is complete, and it never takes the place of a file.
use super::*;
use crate::native::archive::{Format, Level, Writer};
use std::{io::Read, os::windows::fs::MetadataExt};

/// How many files may change under the reader before it gives up.
const RESTARTS: usize = 5;

pub struct Pack {
    /// With the ending.
    pub name: String,
    pub format: Format,
    pub level: Level,
}

/// What must stay the same while a file is read.
fn state(file: &File) -> io::Result<(u64, u64)> {
    let data = file.metadata()?;
    Ok((data.len(), data.last_write_time()))
}

/// The contents of one file did not come out as they were announced, which
/// leaves the whole archive unusable.
enum Broken {
    File(Problem),
    Halt(Halt),
}

impl<E: Into<Halt>> From<E> for Broken {
    fn from(halt: E) -> Self {
        Self::Halt(halt.into())
    }
}

impl Transfer {
    /// The password is only for this one and is not kept after it.
    pub fn pack(sources: Vec<Source>, folder: PathBuf, pack: Pack, secret: Option<String>) -> Self {
        let mut transfer = Self::new(sources, folder, false);
        transfer.task = Task::Pack;
        transfer.pack = Some(pack);
        transfer.secret = Mutex::new(secret);
        transfer
    }

    /// The name of the archive that is being made.
    pub fn archive(&self) -> Option<&str> {
        self.pack.as_ref().map(|pack| &*pack.name)
    }

    pub(super) fn bundle(&self, plan: &mut Plan, pack: &Pack) -> io::Result<()> {
        let secret = self.secret.lock().unwrap_or_else(|e| e.into_inner()).take();
        plan.place = Some(Mark::read(&plan.folder)?);
        let sources = std::mem::take(&mut plan.sources);
        for source in &sources {
            source.verify()?;
        }
        for source in sources {
            let path = source.path().to_owned();
            let data = path.symlink_metadata()?;
            plan.nodes.push(Node::new(path, None, &data));
        }
        for i in 0..plan.nodes.len() {
            if self.list(plan, i).is_err() {
                return Ok(());
            }
        }
        let mut restarts = 0;
        self.save(plan);
        loop {
            let result = self.put_in(plan, pack, secret.as_deref());
            if result.is_ok() {
                return Ok(());
            }
            // Nothing is finished without the end of the archive.
            for node in &mut plan.nodes {
                if node.state == State::Done {
                    node.state = State::Waiting;
                }
            }
            match result {
                Ok(()) | Err(Broken::File(_)) if restarts < RESTARTS => restarts += 1,
                Ok(()) | Err(Broken::File(_)) => return Err(io::ErrorKind::InvalidData.into()),
                Err(Broken::Halt(Halt::Failed(problem))) => {
                    if !self.stuck(plan, problem)? {
                        return Ok(());
                    }
                }
                Err(Broken::Halt(_)) => return Ok(()),
            }
        }
    }

    fn put_in(&self, plan: &mut Plan, pack: &Pack, secret: Option<&str>) -> Result<(), Broken> {
        self.at_place(plan)?;
        let partial = plan.folder.join(format!("~{:x}.partial", self.id));
        File::create_new(&partial).map_err(Halt::from)?;
        let unfinished = Written(&partial);
        {
            let mut shared = self.shared();
            summarize(&mut shared.status, plan);
            shared.status.phase = Phase::Running;
        }
        #[cfg(test)]
        if let Some(code) = self.fault.lock().unwrap().take() {
            return Err(Halt::Failed(Problem::Os(code.0 as i32)).into());
        }
        let mut writer =
            Writer::create(&partial, pack.format, pack.level, secret).map_err(Halt::from)?;
        let mut names: Vec<String> = Vec::with_capacity(plan.nodes.len());
        // Files from different folders may have the same name.
        let mut roots = HashSet::new();
        let mut taken = |path: &Path| Ok(!roots.insert(path.to_string_lossy().to_lowercase()));
        let mut buffer = vec![0; 256 * 1024];
        for i in 0..plan.nodes.len() {
            self.gate().map_err(|_| Halt::Stopped)?;
            let node = &plan.nodes[i];
            // Parents come before what is in them.
            let name = match (node.name().to_str(), node.parent) {
                (Some(name), Some(parent)) => Some(format!("{}/{name}", names[parent])),
                (Some(name), None) => {
                    let mut name = PathBuf::from(name);
                    if taken(&name).map_err(Halt::from)? {
                        name = another_name(&name, node.folder, &mut taken).map_err(Halt::from)?;
                    }
                    name.into_os_string().into_string().ok()
                }
                (None, _) => None,
            };
            let known = name.is_some();
            names.push(name.unwrap_or_default());
            if node.state != State::Waiting {
                continue;
            }
            let state = if !known || node.misread() {
                State::Failed(Problem::Name)
            } else if node.link {
                State::Failed(Problem::Link)
            } else if node.folder {
                let time = node.source.metadata().and_then(|m| m.modified()).ok();
                let name = format!("{}/", names[i]);
                writer.add(&name, true, 0, time).map_err(Halt::from)?;
                State::Done
            } else {
                match self.put_file(&mut writer, &node.source, &names[i], &mut buffer) {
                    Ok(state) => state,
                    Err(Broken::File(problem)) => {
                        // The next attempt goes without it.
                        plan.nodes[i].state = State::Failed(problem.clone());
                        return Err(Broken::File(problem));
                    }
                    Err(broken) => return Err(broken),
                }
            };
            plan.nodes[i].state = state;
            count(&mut self.shared().status, &plan.nodes[i]);
        }
        if !plan.nodes.iter().any(|node| node.state == State::Done) {
            return Ok(());
        }
        writer.finish().map_err(Halt::from)?;
        let file = File::options().write(true).open(&partial);
        file.and_then(|file| file.sync_all()).map_err(Halt::from)?;
        self.at_place(plan)?;
        let wanted = plan.folder.join(&pack.name);
        loop {
            let target = match existing(&wanted).map_err(Halt::from)? {
                Some(_) => free_name(&wanted, false).map_err(Halt::from)?,
                None => wanted.clone(),
            };
            match rename(&partial, &target, false, true).map_err(Problem::from) {
                Ok(()) => {
                    plan.packed = Some(target);
                    break;
                }
                // Another program was faster.
                Err(p) if p.is(&[ERROR_ALREADY_EXISTS, ERROR_FILE_EXISTS]) => {}
                Err(problem) => return Err(Halt::Failed(problem).into()),
            }
        }
        std::mem::forget(unfinished);
        Ok(())
    }

    fn put_file(
        &self,
        writer: &mut Writer,
        path: &Path,
        name: &str,
        buffer: &mut [u8],
    ) -> Result<State, Broken> {
        // Nothing of it is in the archive yet, so it can still be left out.
        let opened = File::open(path).and_then(|file| Ok((state(&file)?, file)));
        let (before, mut file) = match opened {
            Ok(opened) => opened,
            Err(error) => return Ok(State::Failed(error.into())),
        };
        self.shared().status.current = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let time = file.metadata().and_then(|m| m.modified()).ok();
        writer
            .add(name, false, before.0, time)
            .map_err(Halt::from)?;
        let mut left = before.0;
        while left > 0 {
            let part = buffer
                .len()
                .min(usize::try_from(left).unwrap_or(usize::MAX));
            let n = match file.read(&mut buffer[..part]) {
                Ok(0) => return Err(Broken::File(Problem::Changed)),
                Ok(n) => n,
                Err(error) => return Err(Broken::File(error.into())),
            };
            writer.write(&buffer[..n]).map_err(Halt::from)?;
            left -= n as u64;
            self.shared().status.bytes += n as u64;
            self.gate().map_err(|_| Halt::Stopped)?;
        }
        if state(&file).ok() != Some(before) {
            return Err(Broken::File(Problem::Changed));
        }
        Ok(State::Done)
    }
}

#[cfg(test)]
mod tests;
