//! Read the whole clipboard to send it on request, and save the ones that
//! arrive. Both can wait on other applications or a disk, so they stay off
//! the input loop.
use crate::received::Received;
use arboard::{Clipboard, ImageData};
use keywave::{Id, Preferences};
use relay_desktop::tr_with;
use relay_links::{Content, HANDOFF_MEDIA_LIMIT, TRANSFER_FILES, TRANSFER_LIMIT};
use std::sync::Weak;
use std::{
    borrow::Cow,
    fs::{self, File},
    io::{self, Cursor, Read, Write},
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, Sender, SyncSender},
    thread,
    time::{Duration, SystemTime},
};

/// Largest image in bytes once unpacked. A small file can hold a huge one.
const PIXELS: usize = 512 << 20;

enum Job {
    Read(Vec<Id>),
    Save {
        from: String,
        content: Content,
        folder: PathBuf,
        switch: Option<Weak<()>>,
    },
    /// Delete the saved ones that are older than this.
    Clean(Duration),
    Open(PathBuf),
}

pub enum Outcome {
    Read(Vec<Id>, Result<Content, &'static str>),
    Saved {
        from: String,
        result: io::Result<Vec<PathBuf>>,
    },
    Unopened(PathBuf),
}

pub struct Share {
    jobs: Sender<Job>,
    outcomes: Receiver<Outcome>,
}

impl Share {
    /// Every outcome also wakes the loop that collects it. The list of saved
    /// files is in `dir`.
    pub fn start(wake: SyncSender<()>, dir: &Path) -> Self {
        let mut received = Received::open(dir);
        let (jobs, work) = mpsc::channel();
        let (done, outcomes) = mpsc::channel();
        thread::spawn(move || {
            // Keep the clipboard owner alive between writes on Linux.
            let mut board = None;
            for job in work {
                let needs_board = matches!(job, Job::Read(_) | Job::Save { .. });
                if board.is_none() && needs_board {
                    board = Clipboard::new().ok();
                }
                let outcome = match job {
                    Job::Read(peers) => {
                        let read = board.as_mut().map_or(Err(UNAVAILABLE), |board| {
                            read(board, Some(TRANSFER_LIMIT - 1))
                        });
                        Outcome::Read(peers, read)
                    }
                    Job::Save {
                        from,
                        content,
                        folder,
                        switch,
                    } => {
                        let stale = || {
                            switch
                                .as_ref()
                                .is_some_and(|token| token.strong_count() == 0)
                        };
                        if stale() {
                            continue;
                        }
                        // When switching back, the original files may still be
                        // on the clipboard. Only inspect paths supplied locally.
                        if switch.is_some()
                            && let Some(board) = &mut board
                            && already_present(board, &content)
                        {
                            continue;
                        }
                        if stale() {
                            continue;
                        }
                        let saved = save(&folder, &from, &content);
                        // A full disk still leaves something to paste.
                        let paths = saved.as_deref().unwrap_or_default();
                        if !stale()
                            && let Some(board) = &mut board
                        {
                            write(board, &content, paths, stale);
                        }
                        received.add(paths);
                        Outcome::Saved {
                            from,
                            result: saved,
                        }
                    }
                    Job::Clean(age) => {
                        received.clean(age, SystemTime::now());
                        continue;
                    }
                    Job::Open(folder) => {
                        if Preferences::open_folder(&folder).is_ok() {
                            continue;
                        }
                        Outcome::Unopened(folder)
                    }
                };
                if done.send(outcome).is_err() {
                    break;
                }
                let _ = wake.try_send(());
            }
        });
        Self { jobs, outcomes }
    }

    pub fn read(&self, peers: Vec<Id>) {
        let _ = self.jobs.send(Job::Read(peers));
    }

    pub fn save(&self, from: String, content: Content, folder: PathBuf, switch: Option<Weak<()>>) {
        let _ = self.jobs.send(Job::Save {
            from,
            content,
            folder,
            switch,
        });
    }

    pub fn clean(&self, age: Duration) {
        let _ = self.jobs.send(Job::Clean(age));
    }

    pub fn open(&self, folder: PathBuf) {
        let _ = self.jobs.send(Job::Open(folder));
    }

    pub fn outcome(&self) -> Option<Outcome> {
        self.outcomes.try_recv().ok()
    }
}

const UNAVAILABLE: &str = "The clipboard is not available.";
const EMPTY: &str = "The clipboard is empty.";
const TOO_LARGE: &str = "The clipboard is larger than 64 MB.";
const FOLDER: &str = "Folders cannot be sent. Copy the files inside.";
const UNREADABLE: &str = "Could not read the copied files.";
const DISCOVERY_KEY: &str = "Discovery Keys cannot be sent.";

pub(crate) fn read(
    board: &mut Clipboard,
    media_limit: Option<usize>,
) -> Result<Content, &'static str> {
    // File managers also offer names as text and icons as images. Office
    // applications offer a picture of their text.
    if let Some(limit) = media_limit
        && let Ok(paths) = board.get().file_list()
        && !paths.is_empty()
    {
        return read_files(&paths, limit);
    }
    if let Ok(text) = board.get_text()
        && !text.is_empty()
    {
        if text.contains('\0') {
            return Err(EMPTY);
        }
        if text.contains("kw1_") {
            return Err(DISCOVERY_KEY);
        }
        if text.len() >= TRANSFER_LIMIT {
            return Err(TOO_LARGE);
        }
        return Ok(Content::Text(text.into()));
    }
    let limit = media_limit.ok_or(EMPTY)?;
    let image = board.get_image().map_err(|_| EMPTY)?;
    let png = encode(&image).ok_or(UNAVAILABLE)?;
    if matches!(&png, Content::Image(bytes) if bytes.len() > limit) {
        return Err(TOO_LARGE);
    }
    Ok(png)
}

fn read_files(paths: &[PathBuf], limit: usize) -> Result<Content, &'static str> {
    if paths.len() > TRANSFER_FILES {
        return Err(TOO_LARGE);
    }
    let mut remaining = limit as u64 + 1;
    let mut files = Vec::with_capacity(paths.len());
    for path in paths {
        let data = fs::symlink_metadata(path).map_err(|_| UNREADABLE)?;
        if data.is_dir() {
            return Err(FOLDER);
        }
        // Reading a pipe or a device might never end.
        if !data.is_file() {
            return Err(UNREADABLE);
        }
        if data.len() >= remaining {
            return Err(TOO_LARGE);
        }
        // A file can grow after the metadata check.
        let mut bytes = Vec::with_capacity(data.len() as usize);
        File::open(path)
            .and_then(|file| file.take(remaining).read_to_end(&mut bytes))
            .map_err(|_| UNREADABLE)?;
        remaining -= bytes.len() as u64;
        if remaining == 0 {
            return Err(TOO_LARGE);
        }
        let name = path
            .file_name()
            .ok_or(UNREADABLE)?
            .to_string_lossy()
            .into_owned();
        files.push((name, bytes));
    }
    Ok(Content::Files(files))
}

fn encode(image: &ImageData) -> Option<Content> {
    let mut file = vec![];
    let (width, height) = (image.width.try_into().ok()?, image.height.try_into().ok()?);
    let mut encoder = png::Encoder::new(&mut file, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    let mut writer = encoder.write_header().ok()?;
    writer.write_image_data(&image.bytes).ok()?;
    writer.finish().ok()?;
    Some(Content::Image(file))
}

fn decode(file: &[u8]) -> Option<ImageData<'static>> {
    let mut reader = png::Decoder::new(Cursor::new(file)).read_info().ok()?;
    let size = reader.output_buffer_size().filter(|size| *size <= PIXELS)?;
    let mut bytes = vec![0; size];
    let info = reader.next_frame(&mut bytes).ok()?;
    // Keywave writes no other format.
    if (info.color_type, info.bit_depth) != (png::ColorType::Rgba, png::BitDepth::Eight) {
        return None;
    }
    Some(ImageData {
        width: info.width as usize,
        height: info.height as usize,
        bytes: Cow::Owned(bytes),
    })
}

fn already_present(board: &mut Clipboard, incoming: &Content) -> bool {
    match incoming {
        Content::Files(files) => board
            .get()
            .file_list()
            .is_ok_and(|paths| same_files(&paths, files)),
        Content::Image(_) => {
            !board.get().file_list().is_ok_and(|paths| !paths.is_empty())
                && board
                    .get_image()
                    .ok()
                    .and_then(|image| encode(&image))
                    .as_ref()
                    == Some(incoming)
        }
        Content::Text(_) => false,
    }
}

fn same_files(paths: &[PathBuf], files: &[(String, Vec<u8>)]) -> bool {
    paths.len() == files.len()
        && paths
            .iter()
            .zip(files)
            .all(|(path, (name, _))| path.file_name().is_some_and(|file| file == name.as_str()))
        && matches!(read_files(paths, HANDOFF_MEDIA_LIMIT), Ok(Content::Files(current)) if current == files)
}

pub(crate) fn retry_write(
    stale: impl Fn() -> bool,
    mut attempt: impl FnMut() -> Result<(), arboard::Error>,
) {
    for delay in [0, 20, 50, 100] {
        if delay != 0 {
            thread::sleep(Duration::from_millis(delay));
        }
        if stale() || !matches!(attempt(), Err(arboard::Error::ClipboardOccupied)) {
            break;
        }
    }
}

fn write(board: &mut Clipboard, content: &Content, saved: &[PathBuf], stale: impl Fn() -> bool) {
    match content {
        Content::Text(text) => retry_write(stale, || board.set_text(text.as_str())),
        Content::Image(file) => {
            if let Some(image) = decode(file) {
                retry_write(stale, || {
                    board.set_image(ImageData {
                        width: image.width,
                        height: image.height,
                        bytes: Cow::Borrowed(&image.bytes),
                    })
                });
            }
        }
        Content::Files(_) if saved.is_empty() => {}
        Content::Files(_) => retry_write(stale, || board.set().file_list(saved)),
    }
}

fn save(folder: &Path, from: &str, content: &Content) -> io::Result<Vec<PathBuf>> {
    fs::create_dir_all(folder)?;
    let named = |extension| {
        relay_links::file_name(&format!(
            "{}.{extension}",
            tr_with("Clipboard from {}", from)
        ))
    };
    match content {
        Content::Text(text) => Ok(vec![create(folder, &named("txt"), text.as_bytes())?]),
        Content::Image(file) => Ok(vec![create(folder, &named("png"), file)?]),
        Content::Files(files) => files
            .iter()
            .map(|(name, bytes)| create(folder, name, bytes))
            .collect(),
    }
}

/// Never replace a file. Number the new one instead.
fn create(folder: &Path, name: &str, bytes: &[u8]) -> io::Result<PathBuf> {
    let (stem, extension) = match name.rsplit_once('.') {
        Some((stem, extension)) => (stem, format!(".{extension}")),
        None => (name, String::new()),
    };
    let mut options = File::options();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    for number in 1.. {
        let path = folder.join(match number {
            1 => name.to_owned(),
            _ => format!("{stem} ({number}){extension}"),
        });
        match options.open(&path) {
            Ok(mut file) => {
                if let Err(error) = file.write_all(bytes) {
                    // Don't leave half a file behind.
                    drop(file);
                    let _ = fs::remove_file(&path);
                    return Err(error);
                }
                return Ok(path);
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    unreachable!()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_clipboards_never_replace_a_file_and_stay_private() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("Keywave");
        let text = |text: &str| Content::Text(text.to_owned().into());
        for (content, names) in [
            (text("one"), &["Clipboard from Studio.txt"][..]),
            (text("two"), &["Clipboard from Studio (2).txt"]),
            (Content::Image(vec![1]), &["Clipboard from Studio.png"]),
            (
                Content::Files(vec![("a".into(), vec![1]), ("a".into(), vec![2])]),
                &["a", "a (2)"],
            ),
        ] {
            let paths = save(&folder, "Studio", &content).unwrap();
            assert_eq!(
                paths,
                names.iter().map(|n| folder.join(n)).collect::<Vec<_>>()
            );
            #[cfg(unix)]
            for path in paths {
                use std::os::unix::fs::PermissionsExt;
                assert_eq!(
                    fs::metadata(path).unwrap().permissions().mode() & 0o777,
                    0o600
                );
            }
        }
        let first = folder.join("Clipboard from Studio.txt");
        assert_eq!(fs::read(first).unwrap(), b"one");
        let paths = save(&folder, "../a:b", &text("x")).unwrap();
        assert_eq!(paths[0].parent().unwrap(), folder);
    }

    #[test]
    fn copied_files_are_read_whole_and_folders_refused() {
        let read_files = |paths: &[PathBuf]| super::read_files(paths, HANDOFF_MEDIA_LIMIT);
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.txt");
        fs::write(&file, "hello").unwrap();
        let expected = Content::Files(vec![("a.txt".into(), b"hello".to_vec())]);
        assert_eq!(read_files(std::slice::from_ref(&file)), Ok(expected));
        assert_eq!(read_files(&[file, dir.path().into()]), Err(FOLDER));
        assert_eq!(read_files(&[dir.path().join("gone")]), Err(UNREADABLE));
        let binary = dir.path().join("binary");
        fs::write(&binary, [0, 255, 13, 10]).unwrap();
        let content = read_files(std::slice::from_ref(&binary)).unwrap();
        let paths = save(dir.path(), "Studio", &content).unwrap();
        assert_eq!(fs::read(&paths[0]).unwrap(), [0, 255, 13, 10]);
        assert_eq!(
            read_files(&vec![binary; TRANSFER_FILES + 1]),
            Err(TOO_LARGE)
        );
        let large = dir.path().join("large");
        File::create(&large)
            .unwrap()
            .set_len(TRANSFER_LIMIT as u64)
            .unwrap();
        assert_eq!(read_files(&[large]), Err(TOO_LARGE));
    }

    #[test]
    fn retry_only_while_the_clipboard_is_busy_and_the_switch_is_current() {
        let mut attempts = 0;
        retry_write(
            || false,
            || {
                attempts += 1;
                if attempts == 1 {
                    Err(arboard::Error::ClipboardOccupied)
                } else {
                    Ok(())
                }
            },
        );
        assert_eq!(attempts, 2);
        retry_write(|| true, || panic!("the switch was cancelled"));
    }

    #[test]
    fn unchanged_files_on_the_return_trip_need_no_second_copy() {
        let dir = tempfile::tempdir().unwrap();
        let paths = [dir.path().join("clip.mp4")];
        let files = [("clip.mp4".into(), vec![0, 255])];
        fs::write(&paths[0], [0, 255]).unwrap();
        assert!(same_files(&paths, &files));
        fs::write(&paths[0], [0, 254]).unwrap();
        assert!(!same_files(&paths, &files));
    }

    #[test]
    fn video_at_the_switch_limit_is_saved_for_paste() {
        let dir = tempfile::tempdir().unwrap();
        let video = dir.path().join("clip.mp4");
        let bytes = vec![0x42; HANDOFF_MEDIA_LIMIT];
        fs::write(&video, &bytes).unwrap();
        let content = read_files(std::slice::from_ref(&video), HANDOFF_MEDIA_LIMIT).unwrap();
        let paths = save(&dir.path().join("clipboard"), "Studio", &content).unwrap();
        assert_eq!(paths[0].file_name().unwrap(), "clip.mp4");
        assert_eq!(fs::read(&paths[0]).unwrap(), bytes);
        let extra = dir.path().join("extra");
        fs::write(&extra, [1]).unwrap();
        assert_eq!(
            read_files(&[video, extra], HANDOFF_MEDIA_LIMIT),
            Err(TOO_LARGE)
        );
    }

    #[test]
    fn images_survive_the_trip() {
        let image = ImageData {
            width: 2,
            height: 1,
            bytes: Cow::Owned(vec![255, 0, 0, 255, 0, 255, 0, 128]),
        };
        let Some(Content::Image(file)) = encode(&image) else {
            panic!()
        };
        let restored = decode(&file).unwrap();
        assert_eq!((restored.width, restored.height), (2, 1));
        assert_eq!(restored.bytes, image.bytes);
        assert!(decode(b"not a png").is_none());
    }
}
