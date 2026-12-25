//! What a transfer is about to do, saved before its first change. The file
//! stays open for as long as the transfer runs and goes away at its end, so
//! one that can be opened belongs to a transfer that was interrupted.
use super::*;
use crate::native::account::{protect, unprotect};
use std::io::{Read, Write};

const HEADER: &str = "new_win.transfer.v1";
const LIMIT: u64 = 256 * 1024 * 1024;

/// Protected blocks, each after its length. The first one is the whole
/// intention, the later ones say where something went.
pub(super) struct Record {
    file: File,
    path: PathBuf,
}

/// Others may only delete it, so nobody can take the record of a running
/// transfer, and Windows gives it back when the program is gone.
fn options() -> fs::OpenOptions {
    let mut options = File::options();
    options
        .read(true)
        .write(true)
        .share_mode(FILE_SHARE_DELETE.0);
    options
}

impl Record {
    fn create(folder: &Path, id: u64) -> io::Result<Self> {
        fs::create_dir_all(folder)?;
        let path = folder.join(format!("{id:x}.v1"));
        let file = options().create_new(true).open(&path)?;
        Ok(Self { file, path })
    }

    fn open(path: PathBuf) -> io::Result<(Self, Vec<String>)> {
        let mut file = options().open(&path)?;
        if file.metadata()?.len() > LIMIT {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        let (mut texts, mut rest) = (Vec::new(), &bytes[..]);
        // The last block can be torn. Everything before it still counts.
        while let Some((size, after)) = rest.split_first_chunk::<4>()
            && let Some((block, after)) = after.split_at_checked(u32::from_le_bytes(*size) as usize)
            && let Ok(text) = unprotect(block)
            && let Ok(text) = String::from_utf8(text)
        {
            texts.push(text);
            rest = after;
        }
        let size = rest.first_chunk::<4>().map(|n| u32::from_le_bytes(*n));
        if texts.is_empty() && size.is_none_or(|n| rest.len() as u64 - 4 < u64::from(n)) {
            // It ended before the intention was saved, so nothing had begun.
            Self { file, path }.remove();
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        if texts.is_empty() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        if !rest.is_empty() {
            use std::io::Seek;
            let whole = (bytes.len() - rest.len()) as u64;
            file.set_len(whole)?;
            file.seek(io::SeekFrom::Start(whole))?;
        }
        Ok((Self { file, path }, texts))
    }

    fn add(&mut self, text: &str) -> io::Result<()> {
        let block = protect(text.as_bytes())?;
        let size = u32::try_from(block.len()).map_err(|_| io::ErrorKind::InvalidData)?;
        self.file
            .write_all(&[&size.to_le_bytes()[..], &block].concat())
    }

    fn remove(self) {
        let _ = fs::remove_file(&self.path);
    }
}

impl Mark {
    fn encode(&self) -> String {
        let Self {
            volume,
            id,
            size,
            written,
        } = self;
        format!("{volume:x} {id:x} {size:x} {written:x}")
    }

    fn decode(text: &str) -> Option<Self> {
        let mut parts = text
            .split(' ')
            .map(|part| u64::from_str_radix(part, 16).ok());
        let mark = Self {
            volume: parts.next()??.try_into().ok()?,
            id: parts.next()??,
            size: parts.next()??,
            written: parts.next()??,
        };
        parts.next().is_none().then_some(mark)
    }
}

/// Where a folder or a file with another name was put, and whether nothing had
/// this name before.
pub(super) type Known = HashMap<PathBuf, (PathBuf, bool)>;

struct Saved {
    id: u64,
    task: Task,
    moving: bool,
    place: (Mark, PathBuf),
    sources: Vec<(Mark, PathBuf)>,
    known: Known,
    shown: bool,
}

const TASKS: [(Task, &str); 4] = [
    (Task::Files, "files"),
    (Task::Extract, "extract"),
    (Task::Pack, "pack"),
    (Task::Phone, "phone"),
];

impl Saved {
    /// The newest intention and what came after it.
    fn decode(texts: &[String]) -> Option<Self> {
        let start = texts.iter().rposition(|text| text.starts_with(HEADER))?;
        let mut lines = texts[start].lines();
        let mut head = lines.next()?.split('\t');
        (head.next()? == HEADER).then_some(())?;
        let id = u64::from_str_radix(head.next()?, 16).ok()?;
        let task = head.next()?;
        let task = TASKS.into_iter().find(|(_, name)| *name == task)?.0;
        let moving = head.next()? == "move";
        let mut paths = lines.map(|line| {
            let (mark, path) = line.split_once('\t')?;
            Some((Mark::decode(mark)?, PathBuf::from(path)))
        });
        let mut saved = Self {
            id,
            task,
            moving,
            place: paths.next()??,
            sources: paths.collect::<Option<_>>()?,
            known: Known::new(),
            shown: false,
        };
        // Only what is on a phone has no real path.
        let real = |(_, path): &(Mark, PathBuf)| path.is_absolute();
        if !real(&saved.place) || task != Task::Phone && !saved.sources.iter().all(real) {
            return None;
        }
        for text in &texts[start + 1..] {
            match text.split('\t').collect::<Vec<_>>()[..] {
                ["shown"] => saved.shown = true,
                [how, from, to] => {
                    let to = (PathBuf::from(to), how == "new");
                    saved.known.insert(from.into(), to);
                }
                _ => return None,
            }
        }
        (!saved.sources.is_empty()).then_some(saved)
    }
}

/// Transfers that ended together with their program or with Windows. They are
/// taken: no other window finds them until this program ends.
pub fn interrupted(folder: &Path) -> Vec<Transfer> {
    let all = fs::read_dir(folder).into_iter().flatten().flatten();
    let mut found: Vec<_> = all
        .filter(|entry| entry.path().extension().is_some_and(|e| e == "v1"))
        .filter_map(|entry| {
            let (record, texts) = Record::open(entry.path()).ok()?;
            let time = record.file.metadata().and_then(|m| m.modified()).ok()?;
            Some(Transfer::resume(Saved::decode(&texts)?, record, time))
        })
        .collect();
    found.sort_by_key(|transfer| transfer.interrupted);
    found
}

impl Transfer {
    /// Keeps a record in this folder for as long as it runs.
    pub fn recorded(mut self, folder: Option<PathBuf>) -> Self {
        self.records = folder;
        self
    }

    fn resume(saved: Saved, record: Record, time: SystemTime) -> Self {
        let (place, folder) = saved.place;
        let mut transfer = Self::new(Vec::new(), folder, saved.moving);
        transfer.task = saved.task;
        transfer.id = saved.id;
        transfer.sources = saved.sources.iter().map(|(_, path)| path.clone()).collect();
        transfer.records = record.path.parent().map(Path::to_owned);
        transfer.interrupted = Some(time);
        let plan = transfer.plan.get_mut().unwrap_or_else(|e| e.into_inner());
        plan.place = Some(place);
        plan.awaited = saved.sources;
        plan.known = saved.known;
        plan.shown = saved.shown;
        plan.record = Some(record);
        // What was done before is not in the hands of this one.
        plan.incomplete = true;
        plan.unclean = true;
        transfer
    }

    /// True once for every interrupted transfer, whichever window asks.
    pub fn announce(&self) -> bool {
        let mut plan = self.plan.lock().unwrap_or_else(|e| e.into_inner());
        let plan = &mut *plan;
        let new = !std::mem::replace(&mut plan.shown, true);
        if new && let Some(record) = &mut plan.record {
            let _ = record.add("shown");
        }
        new
    }

    /// Forgets an interrupted transfer. Only its unfinished files are deleted.
    pub fn discard(&self) -> io::Result<()> {
        let mut plan = self.plan.lock().unwrap_or_else(|e| e.into_inner());
        let result = self.clean(&plan);
        self.forget(&mut plan);
        result
    }

    pub(super) fn forget(&self, plan: &mut Plan) {
        if let Some(record) = plan.record.take() {
            record.remove();
        }
    }

    /// Deletes what this transfer had not finished writing. The number in the
    /// name comes from the record, and nothing else is touched.
    pub(super) fn clean(&self, plan: &Plan) -> io::Result<()> {
        let now = Mark::read(&plan.folder)?;
        if !plan.place.is_some_and(|place| now.same(&place)) {
            return Err(io::ErrorKind::NotFound.into());
        }
        let ours = |name: &OsStr| {
            let name = name.to_str()?.strip_prefix(&format!("~{:x}", self.id))?;
            let number = name.strip_suffix(".partial")?;
            let digits = |n: &str| n.bytes().all(|b| b.is_ascii_digit());
            Some(number.is_empty() || number.strip_prefix('-').is_some_and(digits))
        };
        let known = plan.known.values().cloned();
        let mut folders: Vec<_> = known.chain([(plan.folder.clone(), false)]).collect();
        let mut result = Ok(());
        while let Some((folder, new)) = folders.pop() {
            // Also a file with another name, or a folder that is gone.
            let Ok(all) = fs::read_dir(&folder) else {
                continue;
            };
            for entry in all.flatten() {
                let path = entry.path();
                if ours(&entry.file_name()) != Some(true) {
                    // Only the topmost of the folders that it made is known.
                    if new && entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                        folders.push((path, true));
                    }
                    continue;
                }
                if self.unpacks() && entry.file_type()?.is_dir() {
                    drop(unpack::Staging(path.clone()));
                } else {
                    drop(Written(&path));
                }
                if existing(&path)?.is_some() {
                    result = Err(io::ErrorKind::PermissionDenied.into());
                }
            }
        }
        result
    }

    /// Saves what is still ahead, before the first change and again when the
    /// rest goes to another folder. The files matter more than their record,
    /// so nothing stops when it cannot be saved.
    pub(super) fn save(&self, plan: &mut Plan) {
        let (Some(place), true) = (plan.place, self.records.is_some()) else {
            return;
        };
        let task = TASKS.into_iter().find(|(task, _)| *task == self.task);
        let task = task.map_or("", |(_, name)| name);
        let how = if self.moving { "move" } else { "copy" };
        let mut text = format!("{HEADER}\t{:x}\t{task}\t{how}\n", self.id);
        let mut line = |mark: &Mark, path: &Path| {
            // shortcut: a path that is not valid Unicode has no record.
            text += &format!("{}\t{}\n", mark.encode(), path.to_str()?);
            Some(())
        };
        let mut known = Vec::new();
        let written = (|| {
            line(&place, &plan.folder)?;
            if self.task != Task::Files {
                // Only their unfinished files matter later.
                return self
                    .sources
                    .iter()
                    .try_for_each(|s| line(&Mark::default(), s));
            }
            for (node, home) in plan.nodes.iter().zip(&plan.homes) {
                if matches!(node.state, State::Waiting | State::Open) {
                    line(home, &node.source)?;
                }
            }
            for (i, node) in plan.nodes.iter().enumerate() {
                if node.state == State::Open && plan.notable(i, node.to.as_ref()?) {
                    known.push((node.source.clone(), node.to.clone()?, node.fresh));
                }
            }
            Some(())
        })();
        if written.is_none() {
            return self.forget(plan);
        }
        if plan.record.is_none()
            && let Some(folder) = &self.records
        {
            plan.record = Record::create(folder, self.id).ok();
        }
        let Some(record) = &mut plan.record else {
            return;
        };
        let saved = record.add(&text).and_then(|()| record.file.sync_all());
        if saved.is_err() {
            return self.forget(plan);
        }
        for (from, to, fresh) in known {
            plan.remember(&from, &to, fresh);
        }
    }

    /// Finds the sources again. One that is not there any more was either moved
    /// before the interruption or is reported.
    pub(super) fn recover(&self, plan: &mut Plan) -> Result<(), Stopped> {
        for (home, path) in std::mem::take(&mut plan.awaited) {
            let disk = path.parent().unwrap_or(&path);
            while !Mark::read(disk).is_ok_and(|now| now.volume == home.volume) {
                self.ask(Phase::Blocked(Obstacle::SourceGone))?;
            }
            let read = || Ok::<_, io::Error>((Mark::read(&path)?, path.symlink_metadata()?));
            let problem = match read() {
                Ok((now, data)) if now.same(&home) => {
                    plan.homes.push(now);
                    plan.nodes.push(Node::new(path, None, &data));
                    continue;
                }
                Ok(_) => Problem::Changed,
                Err(error) => {
                    if let Some(data) = plan.arrived(&path, &home).filter(|_| self.moving) {
                        let mut node = Node::new(path, None, &data);
                        (node.state, node.renamed) = (State::Done, true);
                        plan.homes.push(home);
                        plan.nodes.push(node);
                        continue;
                    }
                    error.into()
                }
            };
            plan.refused.push((path, problem));
        }
        Ok(())
    }

    /// The size and the date of a copy can be on the disk without its contents.
    pub(super) fn same_contents(&self, from: &Path, to: &Path) -> Result<bool, Halt> {
        let base = self.shared().status.bytes;
        let (mut from, mut to) = (File::open(from)?, File::open(to)?);
        let (mut one, mut two) = (vec![0; 1024 * 1024], vec![0; 1024 * 1024]);
        let mut done = 0;
        let same = loop {
            self.gate().map_err(|_| Halt::Stopped)?;
            let size = from.read(&mut one)?;
            if size == 0 {
                break to.read(&mut two)? == 0;
            }
            match to.read_exact(&mut two[..size]) {
                Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => break false,
                result => result?,
            }
            if one[..size] != two[..size] {
                break false;
            }
            done += size as u64;
            self.shared().status.bytes = base + done;
        };
        if !same {
            self.shared().status.bytes = base;
        }
        Ok(same)
    }
}

impl Plan {
    /// Whether it goes into a folder that this transfer has made.
    pub(super) fn within(&self, i: usize) -> bool {
        self.nodes[i].parent.is_some_and(|p| self.nodes[p].fresh)
    }

    /// Another name, or a folder that is not simply a part of a new one.
    pub(super) fn notable(&self, i: usize, target: &Path) -> bool {
        let node = &self.nodes[i];
        target.file_name() != Some(node.name()) || node.branches() && !self.within(i)
    }

    /// Where to look after an interruption. `new` had no namesake before.
    pub(super) fn remember(&mut self, from: &Path, to: &Path, new: bool) {
        if let Some(record) = &mut self.record
            && let (Some(from), Some(to)) = (from.to_str(), to.to_str())
        {
            let how = if new { "new" } else { "into" };
            // Without it a question comes twice, nothing worse.
            let _ = record.add(&format!("{how}\t{from}\t{to}"));
        }
    }

    /// A moved file keeps its number on one disk, and its size and time on
    /// another. FAT32 counts time in steps of two seconds.
    fn arrived(&self, source: &Path, home: &Mark) -> Option<Metadata> {
        let usual = || self.folder.join(source.file_name().unwrap_or_default());
        let known = self.known.get(source).map(|(to, _)| to.clone());
        let to = known.unwrap_or_else(usual);
        let (now, data) = (Mark::read(&to).ok()?, to.symlink_metadata().ok()?);
        let copied = data.is_file()
            && now.size == home.size
            && now.written.abs_diff(home.written) <= 20_000_000;
        (now.same(home) || copied).then_some(data)
    }
}

#[cfg(test)]
mod tests;
