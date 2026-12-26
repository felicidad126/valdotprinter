//! What was printed, scanned and copied, kept on this device only. The last printed files
//! are kept as well, so they can be printed again.

use std::io;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use valprinter_core::job::{Ending, History, HistoryEntry, JobOutcome, ScanOutcome, Side, Task};

const MAX_ENTRIES: usize = 100;
/// Printed files kept, and how much room they may take together.
const MAX_FILES: usize = 20;
const MAX_FILE_BYTES: u64 = 200 * 1024 * 1024;
/// Page counts are only shown for the current month.
const COUNT_FOR: u64 = 62 * 24 * 60 * 60 * 1000;

pub struct Store {
    folder: PathBuf,
    /// One change at a time: every change rewrites the file.
    lock: Mutex<()>,
}

/// A finished job, before it gets an id and a time.
pub struct Record<'a> {
    pub task: Task,
    pub name: &'a str,
    pub planned: u32,
    pub side: Side,
    /// The printed file, to keep.
    pub file: Option<&'a [u8]>,
}

impl Store {
    pub fn new(folder: PathBuf) -> Self {
        Self {
            folder,
            lock: Mutex::new(()),
        }
    }

    pub fn load(&self) -> History {
        let _guard = self.guard();
        self.read()
    }

    pub fn print(&self, record: &Record, result: &Result<JobOutcome, String>) {
        let (pages, ending, problem) = match result {
            Ok(out) if out.cancelled => (out.pages, Ending::Cancelled, None),
            Ok(out) => (out.pages, Ending::Done, None),
            Err(err) => (0, Ending::Failed, Some(err.clone())),
        };
        self.add(record, pages, ending, problem, None);
    }

    pub fn scan(&self, record: &Record, result: &Result<ScanOutcome, String>) {
        match result {
            Ok(out) => {
                let name = out.path.rsplit(['/', '\\']).next().unwrap_or(&out.path);
                let record = Record { name, ..*record };
                self.add(&record, out.pages, Ending::Done, None, out.open.clone());
            }
            Err(err) => self.add(record, 0, Ending::Failed, Some(err.clone()), None),
        }
    }

    pub fn clear(&self) -> io::Result<()> {
        let _guard = self.guard();
        // The monthly count stays: it is about the printer, not about what was printed.
        let printed = self.read().printed;
        for name in ["history.json", "files"] {
            let path = self.folder.join(name);
            let gone = if path.is_dir() {
                std::fs::remove_dir_all(path)
            } else {
                std::fs::remove_file(path)
            };
            match gone {
                Err(err) if err.kind() != io::ErrorKind::NotFound => return Err(err),
                _ => {}
            }
        }
        self.write(&History {
            entries: Vec::new(),
            printed,
        })
    }

    pub fn entry(&self, id: u64) -> Option<HistoryEntry> {
        self.load().entries.into_iter().find(|e| e.id == id)
    }

    /// The printed file of entry `id`.
    pub fn file(&self, id: u64) -> io::Result<Vec<u8>> {
        std::fs::read(self.file_path(id))
    }

    fn add(
        &self,
        record: &Record,
        pages: u32,
        ending: Ending,
        problem: Option<String>,
        open: Option<String>,
    ) {
        let _guard = self.guard();
        let mut history = self.read();
        let time = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64);

        // The backs of a two-sided print belong to the line of its fronts.
        let fronts = history.entries.first_mut().filter(|last| {
            record.side == Side::Back && last.task == record.task && last.name == record.name
        });
        if let Some(entry) = fronts {
            entry.pages += pages;
            entry.time = time;
            entry.ending = ending;
            entry.problem = problem;
        } else {
            let id = history.entries.iter().map(|e| e.id).max().unwrap_or(0) + 1;
            let kept = record.file.is_some_and(|bytes| self.keep(id, bytes));
            history.entries.insert(
                0,
                HistoryEntry {
                    id,
                    task: record.task,
                    name: record.name.to_string(),
                    pages,
                    planned: record.planned,
                    time,
                    ending,
                    problem,
                    open,
                    kept,
                },
            );
        }
        if record.task != Task::Scan && pages > 0 {
            history.printed.insert(0, (time, pages));
        }
        history
            .printed
            .retain(|(at, _)| time.saturating_sub(*at) < COUNT_FOR);
        self.prune(&mut history);
        if let Err(err) = self.write(&history) {
            log::warn!("history not saved: {err}");
        }
    }

    fn keep(&self, id: u64, bytes: &[u8]) -> bool {
        let path = self.file_path(id);
        let written = std::fs::create_dir_all(self.folder.join("files"))
            .and_then(|()| std::fs::write(&path, bytes));
        if let Err(err) = &written {
            log::warn!("printed file not kept: {err}");
            let _ = std::fs::remove_file(path);
        }
        written.is_ok()
    }

    /// Drops the oldest lines and files.
    fn prune(&self, history: &mut History) {
        let (mut files, mut room) = (0, MAX_FILE_BYTES);
        for (at, entry) in history.entries.iter_mut().enumerate() {
            if !entry.kept {
                continue;
            }
            let path = self.file_path(entry.id);
            let size = std::fs::metadata(&path).map_or(u64::MAX, |m| m.len());
            if at >= MAX_ENTRIES || files == MAX_FILES || size > room {
                let _ = std::fs::remove_file(path);
                entry.kept = false;
            } else {
                files += 1;
                room -= size;
            }
        }
        history.entries.truncate(MAX_ENTRIES);
    }

    fn guard(&self) -> MutexGuard<'_, ()> {
        self.lock.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn file_path(&self, id: u64) -> PathBuf {
        self.folder.join("files").join(id.to_string())
    }

    fn read(&self) -> History {
        std::fs::read(self.folder.join("history.json"))
            .ok()
            .and_then(|json| serde_json::from_slice(&json).ok())
            .unwrap_or_default()
    }

    /// Written aside first, so a crash cannot leave half a file.
    fn write(&self, history: &History) -> io::Result<()> {
        std::fs::create_dir_all(&self.folder)?;
        let new = self.folder.join("history.new");
        std::fs::write(&new, serde_json::to_vec(history)?)?;
        std::fs::rename(new, self.folder.join("history.json"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store(name: &str) -> Store {
        let folder = std::env::temp_dir().join(format!("valprinter-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        Store::new(folder)
    }

    fn record<'a>(name: &'a str, planned: u32, side: Side) -> Record<'a> {
        Record {
            task: Task::Print,
            name,
            planned,
            side,
            file: Some(name.as_bytes()),
        }
    }

    fn printed(pages: u32) -> Result<JobOutcome, String> {
        Ok(JobOutcome {
            pages,
            bytes_sent: 1,
            cancelled: false,
        })
    }

    #[test]
    fn remembers_jobs_and_files() {
        let store = store("remembers");
        assert_eq!(store.load(), History::default());
        store.print(&record("a.pdf", 3, Side::All), &printed(3));
        store.print(&record("b.pdf", 2, Side::All), &Err("kertas habis".into()));
        let scan = ScanOutcome {
            path: r"C:\Documents\ValPrinter\x.pdf".into(),
            pages: 1,
            files: 1,
            open: Some("x".into()),
        };
        let what = Record {
            task: Task::Scan,
            file: None,
            ..record("Scan", 1, Side::All)
        };
        store.scan(&what, &Ok(scan));

        // As after a restart.
        let store = Store::new(store.folder.clone());
        let history = store.load();
        let names: Vec<_> = history.entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["x.pdf", "b.pdf", "a.pdf"]);
        assert_eq!(history.entries[1].ending, Ending::Failed);
        assert_eq!(history.entries[1].problem.as_deref(), Some("kertas habis"));
        // Neither the scan nor the failed job used paper.
        assert_eq!(history.printed.iter().map(|p| p.1).sum::<u32>(), 3);
        assert_eq!(store.file(history.entries[2].id).unwrap(), b"a.pdf");
        assert!(!history.entries[0].kept);

        store.clear().unwrap();
        let cleared = store.load();
        assert!(cleared.entries.is_empty() && cleared.printed.len() == 1);
        assert!(!store.folder.join("files").exists());
        std::fs::remove_dir_all(&store.folder).unwrap();
    }

    #[test]
    fn backs_join_their_fronts() {
        let store = store("backs");
        store.print(&record("a.pdf", 4, Side::Front), &printed(2));
        store.print(&record("a.pdf", 4, Side::Back), &printed(2));
        let entries = store.load().entries;
        assert_eq!((entries.len(), entries[0].pages), (1, 4));
        std::fs::remove_dir_all(&store.folder).unwrap();
    }

    #[test]
    fn old_lines_and_files_make_room() {
        let store = store("room");
        for n in 0..105 {
            store.print(&record(&format!("{n}.pdf"), 1, Side::All), &printed(1));
        }
        let entries = store.load().entries;
        assert_eq!((entries.len(), entries[0].name.as_str()), (100, "104.pdf"));
        assert_eq!(entries.iter().filter(|e| e.kept).count(), MAX_FILES);
        assert!(entries[19].kept && !entries[20].kept);
        let files = std::fs::read_dir(store.folder.join("files")).unwrap();
        assert_eq!(files.count(), MAX_FILES);
        std::fs::remove_dir_all(&store.folder).unwrap();
    }
}
