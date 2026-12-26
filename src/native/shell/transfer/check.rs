//! Compares copies with their originals, byte by byte. Both come from the disks
//! themselves: what Windows still has in memory says nothing about a disk.
use super::*;
use std::io::Read;

/// Without the memory of Windows a disk gives whole sectors to whole places.
const SECTOR: usize = 4096;
const PART: usize = 4 << 20;

impl Transfer {
    /// The same files once more, now only to compare them.
    pub fn check(&self) -> Self {
        let plan = self.plan.lock().unwrap_or_else(|e| e.into_inner());
        let copied = |n: &&Node| {
            let whole = self.task == Task::Check || n.state == State::Done;
            whole && !n.branches() && n.to.is_some()
        };
        let nodes = plan.nodes.iter().filter(copied).map(|n| Node {
            parent: None,
            state: State::Waiting,
            ..n.clone()
        });
        let nodes = nodes.collect();
        let mut transfer = Self::new(Vec::new(), self.status().destination, false);
        transfer.sources = self.sources.clone();
        transfer.task = Task::Check;
        let plan = transfer.plan.get_mut().unwrap_or_else(|e| e.into_inner());
        plan.nodes = nodes;
        let shared = transfer.shared.get_mut();
        let status = &mut shared.unwrap_or_else(|e| e.into_inner()).status;
        summarize(status, plan);
        status.phase = Phase::Running;
        transfer
    }

    pub(super) fn compare(&self, plan: &mut Plan) -> Result<(), Stopped> {
        for node in &mut plan.nodes {
            self.gate()?;
            let base = self.shared().status.bytes;
            self.shared().status.current = node.name().to_string_lossy().into_owned();
            let copy = node.to.as_deref().unwrap_or(&node.source);
            // What a link leads to was not copied, only the link itself.
            let same = if node.link {
                fs::read_link(&node.source)
                    .and_then(|there| Ok(there == fs::read_link(copy)?))
                    .map_err(Halt::from)
            } else {
                self.same_contents(&node.source, copy)
            };
            node.state = match same {
                Ok(true) => State::Done,
                Ok(false) => State::Failed(Problem::Differs),
                Err(Halt::Failed(problem)) => State::Failed(problem),
                Err(_) => return Err(Stopped),
            };
            if node.state != State::Done {
                self.shared().status.bytes = base;
            }
            count(&mut self.shared().status, node);
        }
        Ok(())
    }

    pub(super) fn same_contents(&self, from: &Path, to: &Path) -> Result<bool, Halt> {
        let base = self.shared().status.bytes;
        let open = |path| {
            let flags = FILE_FLAG_NO_BUFFERING | FILE_FLAG_SEQUENTIAL_SCAN;
            let mut options = File::options();
            options.read(true).custom_flags(flags.0).open(path)
        };
        let (mut from, mut to) = (open(from)?, open(to)?);
        let size = from.metadata()?.len();
        if to.metadata()?.len() != size {
            return Ok(false);
        }
        let (mut one, mut two) = (vec![0; PART + SECTOR], vec![0; PART + SECTOR]);
        let start = |part: &Vec<u8>| part.as_ptr().align_offset(SECTOR);
        let (at, other) = (start(&one), start(&two));
        let (one, two) = (&mut one[at..][..PART], &mut two[other..][..PART]);
        let mut done = 0;
        while done < size {
            self.gate().map_err(|_| Halt::Stopped)?;
            let part = (size - done).min(PART as u64) as usize;
            let whole = fill(&mut from, one, part)? && fill(&mut to, two, part)?;
            if !whole || one[..part] != two[..part] {
                self.shared().status.bytes = base;
                return Ok(false);
            }
            done += part as u64;
            self.shared().status.bytes = base + done;
        }
        Ok(true)
    }
}

/// False if the file ends earlier.
fn fill(file: &mut File, part: &mut [u8], size: usize) -> io::Result<bool> {
    let mut done = 0;
    while done < size {
        match file.read(&mut part[done..])? {
            0 => return Ok(false),
            read => done += read,
        }
    }
    Ok(true)
}
