//! Delete received clipboards once they are old enough. The folder they are in
//! can hold anything else, so keep a list of the files that Keywave saved and
//! touch no other.
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, Metadata},
    io::{self, Write},
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

/// Seconds that the time of a file can be off by on some disks.
const ROUNDING: u64 = 2;

#[derive(Serialize, Deserialize)]
struct Saved {
    path: PathBuf,
    /// When Keywave saved it, in seconds since 1970.
    at: u64,
    /// Both change once someone edits or replaces the file.
    size: u64,
    modified: u64,
}

impl Saved {
    fn untouched(&self, file: &Metadata) -> bool {
        file.is_file()
            && file.len() == self.size
            && modified(file).is_some_and(|time| time.abs_diff(self.modified) <= ROUNDING)
    }

    /// Delete the file if it is still the one that Keywave saved. Returns
    /// whether to try again later.
    fn delete(&self) -> bool {
        match fs::symlink_metadata(&self.path) {
            Ok(file) if self.untouched(&file) => match fs::remove_file(&self.path) {
                Ok(()) => false,
                // Another application can have it open.
                Err(error) => error.kind() != io::ErrorKind::NotFound,
            },
            Ok(_) => false,
            // A disk that isn't connected can come back.
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                !self.path.parent().is_some_and(Path::exists)
            }
            Err(_) => true,
        }
    }
}

fn seconds(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn modified(file: &Metadata) -> Option<u64> {
    file.modified().ok().map(seconds)
}

pub struct Received {
    list: PathBuf,
    files: Vec<Saved>,
}

impl Received {
    /// The files from before a restart. Without a readable list, none of them
    /// is ever deleted.
    pub fn open(dir: &Path) -> Self {
        let list = dir.join("received.json");
        let files = fs::read(&list)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        Self { list, files }
    }

    pub fn add(&mut self, paths: &[PathBuf]) {
        let at = seconds(SystemTime::now());
        let count = self.files.len();
        self.files.extend(paths.iter().filter_map(|path| {
            // The list only holds names that are valid Unicode.
            path.to_str()?;
            let file = fs::symlink_metadata(path).ok()?;
            Some(Saved {
                path: path.clone(),
                at,
                size: file.len(),
                modified: modified(&file)?,
            })
        }));
        if self.files.len() != count {
            self.write();
        }
    }

    /// Delete the files that were saved at least this long before `now`.
    pub fn clean(&mut self, age: Duration, now: SystemTime) {
        let now = seconds(now);
        let count = self.files.len();
        self.files
            .retain(|file| now.saturating_sub(file.at) < age.as_secs() || file.delete());
        if self.files.len() != count {
            self.write();
        }
    }

    fn write(&self) {
        let write = || -> io::Result<()> {
            let dir = self.list.parent().unwrap_or(Path::new("."));
            let mut file = tempfile::NamedTempFile::new_in(dir)?;
            file.write_all(&serde_json::to_vec(&self.files)?)?;
            file.persist(&self.list)?;
            Ok(())
        };
        if let Err(error) = write() {
            eprintln!("Cannot save the list of received clipboards: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: Duration = Duration::from_secs(3600);

    #[test]
    fn deletes_only_old_files_that_keywave_saved() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("Documents");
        fs::create_dir(&folder).unwrap();
        let file = |name: &str| {
            let path = folder.join(name);
            fs::write(&path, name).unwrap();
            path
        };
        let [saved, edited, replaced, mine] = ["saved", "edited", "replaced", "mine"].map(file);
        let mut received = Received::open(dir.path());
        received.add(&[saved.clone(), edited.clone(), replaced.clone()]);
        fs::write(&edited, "with my notes").unwrap();
        fs::remove_file(&replaced).unwrap();
        fs::create_dir(&replaced).unwrap();

        received.clean(HOUR, SystemTime::now() + HOUR / 2);
        assert!(saved.exists(), "too early");
        // A clock that went back deletes nothing.
        received.clean(HOUR, UNIX_EPOCH);
        assert!(saved.exists());
        // It still knows them after a restart.
        let mut received = Received::open(dir.path());
        received.clean(HOUR, SystemTime::now() + 2 * HOUR);
        assert!(!saved.exists());
        for kept in [edited, replaced, mine] {
            assert!(kept.exists(), "{kept:?}");
        }
        assert!(Received::open(dir.path()).files.is_empty());
    }

    #[test]
    fn a_new_file_with_the_name_of_a_deleted_one_stays() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.txt");
        fs::write(&path, "same").unwrap();
        let mut received = Received::open(dir.path());
        received.add(std::slice::from_ref(&path));
        let file = fs::File::options().write(true).open(&path).unwrap();
        file.set_modified(SystemTime::now() + HOUR).unwrap();
        received.clean(HOUR, SystemTime::now() + 2 * HOUR);
        assert!(path.exists());
    }

    #[test]
    fn waits_for_a_disk_that_is_gone_and_survives_a_broken_list() {
        let dir = tempfile::tempdir().unwrap();
        let (disk, away) = (dir.path().join("disk"), dir.path().join("away"));
        fs::create_dir(&disk).unwrap();
        let path = disk.join("a.txt");
        fs::write(&path, "a").unwrap();
        let mut received = Received::open(dir.path());
        received.add(std::slice::from_ref(&path));
        let later = SystemTime::now() + 2 * HOUR;
        fs::rename(&disk, &away).unwrap();
        received.clean(HOUR, later);
        fs::rename(&away, &disk).unwrap();
        received.clean(HOUR, later);
        assert!(!path.exists());

        fs::write(dir.path().join("received.json"), "broken").unwrap();
        assert!(Received::open(dir.path()).files.is_empty());
    }
}
