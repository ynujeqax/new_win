//! Copies files from a phone. They have no path, so they are read as Windows
//! gives them. Everything after that is the same as for files on a disk.
use super::*;
use std::io::{Read, Write};

impl Transfer {
    /// `from` only tells the user where the items are.
    pub fn fetch(device: phone::Id, from: &Path, items: Vec<phone::Node>, folder: PathBuf) -> Self {
        let mut transfer = Self::new(Vec::new(), folder, false);
        transfer.sources = items.iter().map(|item| from.join(&item.name)).collect();
        transfer.task = Task::Phone;
        let plan = transfer.plan.get_mut().unwrap_or_else(|e| e.into_inner());
        let nodes = items
            .into_iter()
            .map(|item| Node::fetched(from, None, item));
        plan.phone = Some((device, nodes.collect()));
        transfer
    }

    pub(super) fn receive(
        &self,
        item: &phone::Node,
        to: &Path,
        base: u64,
        flush: bool,
    ) -> Result<(), Halt> {
        let mut from = phone::open(&item.id)?;
        let mut file = File::create_new(to)?;
        let mut buffer = vec![0; 1 << 20];
        let mut written = 0;
        loop {
            self.gate().map_err(|_| Halt::Stopped)?;
            let n = from.read(&mut buffer)?;
            if n == 0 {
                break;
            }
            file.write_all(&buffer[..n])?;
            written += n as u64;
            self.shared().status.bytes = base + written;
        }
        // A phone that went away can look like the end of the file. Without a
        // size only the phone itself can tell.
        let cut = match item.size {
            Some(size) => written < size,
            None => phone::open(&item.id).is_err(),
        };
        if cut {
            return Err(Halt::Failed(Problem::Changed));
        }
        if let Some(time) = item.modified {
            let _ = file.set_modified(time);
        }
        if flush {
            file.sync_all()?;
        }
        Ok(())
    }
}

impl Node {
    pub(super) fn fetched(from: &Path, parent: Option<usize>, item: phone::Node) -> Self {
        Self {
            source: from.join(&item.name),
            parent,
            folder: item.folder,
            link: false,
            size: item.size.unwrap_or(0),
            listed: false,
            state: State::Waiting,
            to: None,
            fresh: false,
            written: 0,
            renamed: false,
            noted: false,
            away: Some(item),
        }
    }
}

#[cfg(test)]
mod tests;
