//! A whole clipboard on request. It crosses the same encrypted link as input,
//! in parts that wait whenever input does.
use super::{Event, Id, Mesh, Peers, wire::Message};
use base64::{Engine as _, engine::general_purpose::STANDARD_NO_PAD};
use serde::{Deserialize, Serialize};
use std::fmt;
use zeroize::{Zeroize, Zeroizing};

/// Largest clipboard in bytes.
pub const LIMIT: usize = 64 << 20;
/// Automatic handoffs count file bodies or encoded image bytes, excluding headers.
pub const HANDOFF_MEDIA_LIMIT: usize = 10 << 20;
pub const FILES: usize = 1000;
/// Bytes in one part. Its record is much larger than one for input.
const PART: usize = 6144;
/// Parts on their way at once. A key press waits behind no more than these.
const WINDOW: usize = 8;

type Bytes = Zeroizing<Vec<u8>>;

#[derive(Clone, PartialEq, Eq)]
pub enum Content {
    Text(Zeroizing<String>),
    /// A PNG file.
    Image(Vec<u8>),
    /// Names without a folder, and contents.
    Files(Vec<(String, Vec<u8>)>),
}

impl fmt::Debug for Content {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Content([redacted])")
    }
}

/// Precedes the contents, after its own length.
#[derive(Serialize, Deserialize)]
enum Header {
    Text,
    Image,
    Files(Vec<(String, usize)>),
}

impl Content {
    fn allowed_on_switch(&self, files: bool) -> bool {
        match self {
            Self::Text(text) => !text.is_empty() && !text.contains('\0') && !text.contains("kw1_"),
            Self::Image(png) => files && (1..=HANDOFF_MEDIA_LIMIT).contains(&png.len()),
            Self::Files(list) => {
                files
                    && (1..=FILES).contains(&list.len())
                    && list.iter().map(|(_, data)| data.len()).sum::<usize>() <= HANDOFF_MEDIA_LIMIT
            }
        }
    }

    fn encode(&self) -> Option<Bytes> {
        let (header, bodies): (_, Vec<&[u8]>) = match self {
            Self::Text(text) => (Header::Text, vec![text.as_bytes()]),
            Self::Image(png) => (Header::Image, vec![png]),
            Self::Files(files) => (
                Header::Files(files.iter().map(|(n, b)| (n.clone(), b.len())).collect()),
                files.iter().map(|(_, bytes)| &bytes[..]).collect(),
            ),
        };
        let header = serde_json::to_vec(&header).ok()?;
        let size = 4 + header.len() + bodies.iter().map(|b| b.len()).sum::<usize>();
        if size > LIMIT {
            return None;
        }
        // Reserve once, so no partial copy stays behind in freed memory.
        let mut bytes = Zeroizing::new(Vec::with_capacity(size));
        bytes.extend((header.len() as u32).to_be_bytes());
        bytes.extend(header);
        bodies.iter().for_each(|body| bytes.extend_from_slice(body));
        Some(bytes)
    }

    fn decode(bytes: &[u8]) -> Option<Self> {
        let (size, rest) = bytes.split_first_chunk::<4>()?;
        let (header, mut body) = rest.split_at_checked(u32::from_be_bytes(*size) as usize)?;
        match serde_json::from_slice(header).ok()? {
            Header::Text => {
                let text = std::str::from_utf8(body).ok()?;
                let sensitive = text.contains('\0') || text.contains("kw1_");
                (!text.is_empty() && !sensitive).then(|| Self::Text(text.to_owned().into()))
            }
            Header::Image => (!body.is_empty()).then(|| Self::Image(body.to_vec())),
            Header::Files(list) if (1..=FILES).contains(&list.len()) => {
                let mut files = vec![];
                for (name, size) in list {
                    let (file, rest) = body.split_at_checked(size)?;
                    files.push((file_name(&name), file.to_vec()));
                    body = rest;
                }
                body.is_empty().then_some(Self::Files(files))
            }
            Header::Files(_) => None,
        }
    }
}

/// Make a name from another computer valid on every system and keep it inside
/// one folder.
pub fn file_name(name: &str) -> String {
    let clean: String = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            // Direction overrides can disguise an extension.
            '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    // Windows drops trailing dots and spaces. A leading dot hides a file.
    let clean = clean.trim_matches(|c: char| c == '.' || c.is_whitespace());
    let (stem, extension) = match clean.rsplit_once('.') {
        Some((stem, extension)) if extension.len() <= 16 => (stem, Some(extension)),
        _ => (clean, None),
    };
    let device = stem.split('.').next().unwrap_or_default().trim_end();
    let device = device.to_ascii_uppercase();
    let numbered =
        |prefix| (device.strip_prefix(prefix)).is_some_and(|n| n.chars().count() == 1 && n != "0");
    let reserved = matches!(device.as_str(), "" | "CON" | "PRN" | "AUX" | "NUL")
        || numbered("COM")
        || numbered("LPT");
    let mut result = if reserved { "file_" } else { "" }.to_owned();
    for c in stem.chars() {
        if result.len() + c.len_utf8() > 180 {
            break;
        }
        result.push(c);
    }
    if let Some(extension) = extension {
        result.push('.');
        result.push_str(extension);
    }
    result
}

#[derive(Serialize, Deserialize)]
pub(super) enum Step {
    Start {
        size: usize,
    },
    Handoff {
        size: usize,
        counter: u64,
    },
    Part(String),
    /// The recipient has taken one part.
    Ack,
    /// The recipient has it all, or refuses the rest.
    Done(bool),
}

/// The sending half of a transfer.
pub(super) struct Upload {
    pub(super) counter: Option<u64>,
    bytes: Bytes,
    started: bool,
    sent: usize,
    pending: usize,
}

impl Upload {
    pub fn new(content: &Content) -> Option<Self> {
        Some(Self {
            counter: None,
            bytes: content.encode()?,
            started: false,
            sent: 0,
            pending: 0,
        })
    }

    pub fn acknowledge(&mut self) {
        self.pending = self.pending.saturating_sub(1);
    }

    pub fn next(&mut self) -> Option<Message> {
        if !self.started {
            self.started = true;
            let size = self.bytes.len();
            return Some(Message::Transfer(match self.counter {
                Some(counter) => Step::Handoff { size, counter },
                None => Step::Start { size },
            }));
        }
        let rest = &self.bytes[self.sent..];
        if rest.is_empty() || self.pending == WINDOW {
            return None;
        }
        let part = &rest[..rest.len().min(PART)];
        self.sent += part.len();
        self.pending += 1;
        Some(Message::Transfer(Step::Part(STANDARD_NO_PAD.encode(part))))
    }
}

/// The receiving half of a transfer.
pub(super) struct Download {
    counter: Option<u64>,
    size: usize,
    // Grows with what has arrived, never with what the sender announced.
    parts: Vec<Bytes>,
    received: usize,
}

impl Download {
    /// Returns false for a part that doesn't belong.
    fn push(&mut self, mut part: String) -> bool {
        let bytes = STANDARD_NO_PAD.decode(&part);
        part.zeroize();
        let Ok(bytes) = bytes.map(Zeroizing::new) else {
            return false;
        };
        self.received += bytes.len();
        let valid = !bytes.is_empty() && self.received <= self.size;
        self.parts.push(bytes);
        valid
    }

    fn finish(self) -> Option<Content> {
        let mut bytes = Zeroizing::new(Vec::with_capacity(self.size));
        self.parts.iter().for_each(|p| bytes.extend_from_slice(p));
        Content::decode(&bytes)
    }
}

impl Mesh {
    pub fn handoff(&self, id: Id, counter: u64, content: &Content) -> bool {
        if !content.allowed_on_switch(true) {
            return false;
        }
        let Some(mut upload) = Upload::new(content) else {
            return false;
        };
        upload.counter = Some(counter);
        let peers = self.hub.peers.lock().unwrap();
        peers.can_handoff(id)
            && (matches!(content, Content::Text(_)) || peers.shares_files(id))
            && peers.links[&id].outgoing.upload(upload)
    }

    pub fn shares_files(&self, id: Id) -> bool {
        self.hub.peers.lock().unwrap().shares_files(id)
    }

    /// Start sending in the background. [`Event::Sent`] reports the outcome.
    /// Returns false if the computer can't take it now or it is too large.
    pub fn transfer(&self, id: Id, content: &Content) -> bool {
        // Copying a large clipboard must not hold up input on other links.
        let Some(upload) = Upload::new(content) else {
            return false;
        };
        let peers = self.hub.peers.lock().unwrap();
        peers.accepts_transfer(id) && peers.links[&id].outgoing.upload(upload)
    }
}

impl Peers {
    fn shares_files(&self, id: Id) -> bool {
        self.can_handoff(id)
            && self.clipboard_files.contains(&id)
            && self.links[&id]
                .remote
                .as_ref()
                .is_some_and(|r| r.clipboard_files)
    }

    fn can_handoff(&self, id: Id) -> bool {
        self.shares_clipboard(id) && self.links[&id].remote.as_ref().is_some_and(|r| r.handoff)
    }

    /// Whether the other computer lets this one send a clipboard.
    pub(super) fn accepts_transfer(&self, id: Id) -> bool {
        self.ready(id) && (self.links[&id].remote.as_ref()).is_some_and(|r| r.transfer)
    }

    pub(super) fn step(&mut self, id: Id, step: Step) -> Option<Event> {
        // Pairing on both sides is enough. A computer that can't type here can
        // still send its clipboard.
        if !self.ready(id) {
            return None;
        }
        let enabled = self.can_handoff(id);
        let files = self.shares_files(id);
        let link = self.links.get_mut(&id)?;
        match step {
            Step::Start { size } | Step::Handoff { size, .. } => {
                let counter = match step {
                    Step::Handoff { counter, .. } => Some(counter),
                    _ => None,
                };
                link.download = None;
                if size <= LIMIT && (counter.is_none() || enabled) {
                    link.download = Some(Download {
                        counter,
                        size,
                        parts: vec![],
                        received: 0,
                    });
                } else {
                    link.queue(Message::Transfer(Step::Done(false)));
                }
                None
            }
            Step::Part(part) => {
                // Parts still under way after a refusal have no download.
                let mut download = link.download.take()?;
                if !download.push(part) {
                    link.queue(Message::Transfer(Step::Done(false)));
                    return None;
                }
                link.queue(Message::Transfer(Step::Ack));
                if download.received < download.size {
                    link.download = Some(download);
                    return None;
                }
                let counter = download.counter;
                let content = download.finish().filter(|content| {
                    counter.is_none() || (enabled && content.allowed_on_switch(files))
                });
                link.queue(Message::Transfer(Step::Done(content.is_some())));
                content.map(|content| match counter {
                    Some(counter) => Event::Handoff(id, counter, content),
                    None => Event::Transfer(id, content),
                })
            }
            Step::Ack => {
                link.outgoing.acknowledge();
                None
            }
            Step::Done(accepted) => {
                (link.outgoing.finish_upload()).then_some(Event::Sent(id, accepted))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn automatic_media_limit_excludes_headers_and_counts_the_entire_selection() {
        let video = ("clip.mp4".into(), vec![1; HANDOFF_MEDIA_LIMIT]);
        let mut selection = Content::Files(vec![video]);
        assert!(selection.allowed_on_switch(true));
        assert!(!selection.allowed_on_switch(false));
        if let Content::Files(files) = &mut selection {
            files.push(("note".into(), vec![1]));
        }
        assert!(!selection.allowed_on_switch(true));
        assert!(selection.encode().is_some()); // manual transfer
        assert!(Content::Image(vec![1; HANDOFF_MEDIA_LIMIT]).allowed_on_switch(true));
        assert!(!Content::Image(vec![1; HANDOFF_MEDIA_LIMIT + 1]).allowed_on_switch(true));
    }

    #[test]
    fn contents_survive_encoding_and_never_show_in_logs() {
        let files = vec![
            ("notes.txt".into(), b"hello".to_vec()),
            ("empty".into(), vec![]),
        ];
        for content in [
            Content::Text("Salut 鍵 😃\n".to_owned().into()),
            Content::Image(vec![7; 100]),
            Content::Files(files),
        ] {
            let bytes = content.encode().unwrap();
            assert_eq!(Content::decode(&bytes), Some(content.clone()));
            assert_eq!(Content::decode(&bytes[..3]), None);
            assert_eq!(format!("{content:?}"), "Content([redacted])");
        }
    }

    #[test]
    fn refuses_empty_oversized_and_sensitive_contents() {
        let text = |text: &str| Content::Text(text.to_owned().into());
        for content in [
            text(""),
            text("a\0b"),
            text("My key is kw1_abc"),
            Content::Image(vec![]),
            Content::Files(vec![]),
        ] {
            assert_eq!(Content::decode(&content.encode().unwrap()), None);
        }
        assert!(Content::Image(vec![0; LIMIT]).encode().is_none());
        let mut long = Content::Files(vec![("a".into(), vec![1; 9])])
            .encode()
            .unwrap();
        long.push(0);
        assert_eq!(Content::decode(&long), None);
    }

    #[test]
    fn file_names_stay_in_the_folder_on_every_system() {
        for (name, clean) in [
            ("Été 2026.pdf", "Été 2026.pdf"),
            ("../../etc/passwd", "_.._etc_passwd"),
            ("C:\\Windows\\a.dll", "C__Windows_a.dll"),
            (".bashrc", "bashrc"),
            ("a.txt. ", "a.txt"),
            ("..", "file_"),
            ("nul.txt", "file_nul.txt"),
            ("COM1", "file_COM1"),
            ("COMPUTER", "COMPUTER"),
            ("cod\u{202e}exe.txt", "cod_exe.txt"),
        ] {
            assert_eq!(file_name(name), clean);
        }
        let long = file_name(&format!("{}.png", "鍵".repeat(300)));
        assert!(long.len() <= 200 && long.ends_with("鍵.png"));
    }
}
