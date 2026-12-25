//! One bounded text snapshot per handoff. TCP preserves chunk order.
use super::{Id, Mesh, Message, Packet, outbox::CAPACITY};
use base64::{Engine as _, engine::general_purpose::STANDARD_NO_PAD};
use serde::{Deserialize, Serialize};
use std::fmt;
use zeroize::{Zeroize, Zeroizing};

// Base64 bounds JSON expansion even for quoted text and control characters.
// 192 raw bytes become 256 ASCII bytes, leaving space for the record header.
const CHUNK: usize = 192;
const LIMIT: usize = 8192;

pub fn shareable(text: &str) -> bool {
    !text.is_empty() && text.len() <= LIMIT && !text.contains('\0') && !text.contains("kw1_")
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipboardChunk {
    offset: u16,
    last: bool,
    data: String,
}

impl fmt::Debug for ClipboardChunk {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ClipboardChunk([redacted])")
    }
}

impl Drop for ClipboardChunk {
    fn drop(&mut self) {
        self.data.zeroize();
    }
}

fn chunks(text: &str) -> impl Iterator<Item = ClipboardChunk> + '_ {
    text.as_bytes().chunks(CHUNK).enumerate().map(|(i, bytes)| {
        let offset = i * CHUNK;
        ClipboardChunk {
            offset: offset as u16,
            last: offset + bytes.len() == text.len(),
            data: STANDARD_NO_PAD.encode(bytes),
        }
    })
}

impl Mesh {
    pub fn send_clipboard(&self, id: Id, counter: u64, text: &str) {
        if !shareable(text) {
            return;
        }
        let mut peers = self.hub.peers.lock().unwrap();
        if !peers.shares_clipboard(id) {
            return;
        }
        let link = peers.links.get_mut(&id).unwrap();
        // A slow link needs room for input and releases. Skip the whole
        // transfer if it would occupy more than half the queue.
        if link.remote.as_ref().is_some_and(|r| r.receive_only)
            || link.outgoing.len() + text.len().div_ceil(CHUNK) > CAPACITY / 2
        {
            return;
        }
        for chunk in chunks(text) {
            if !link.queue(Message::Data(Packet::Clipboard { counter, chunk })) {
                break;
            }
        }
    }
}

/// Discard a malformed transfer and ignore replays for the rest of the handoff.
#[derive(Default)]
pub struct ClipboardBuffer {
    bytes: Zeroizing<Vec<u8>>,
    closed: bool,
}

impl ClipboardBuffer {
    pub fn push(&mut self, chunk: ClipboardChunk) -> Option<Zeroizing<String>> {
        if self.closed {
            return None;
        }
        self.closed = true;
        if usize::from(chunk.offset) != self.bytes.len() || chunk.data.len() > 256 {
            return None;
        }
        let part = Zeroizing::new(STANDARD_NO_PAD.decode(&chunk.data).ok()?);
        if part.is_empty()
            || (!chunk.last && part.len() != CHUNK)
            || self.bytes.len() + part.len() > LIMIT
        {
            return None;
        }
        self.bytes.extend_from_slice(&part);
        if !chunk.last {
            self.closed = false;
            return None;
        }
        let text = std::str::from_utf8(&self.bytes).ok()?;
        let result = shareable(text).then(|| Zeroizing::new(text.to_owned()));
        self.bytes.zeroize();
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_chunk_fits_the_wire_record_and_preserves_split_unicode() {
        let text = format!(
            "{}😃{}",
            "a".repeat(CHUNK - 1),
            "\n".repeat(LIMIT - CHUNK - 3)
        );
        assert_eq!(text.len(), LIMIT);
        let mut buffer = ClipboardBuffer::default();
        for chunk in chunks(&text) {
            let packet = Packet::Clipboard {
                counter: u64::MAX,
                chunk: chunk.clone(),
            };
            assert!(!format!("{packet:?}").contains(&chunk.data));
            let mut record = [b' '; 384];
            serde_json::to_writer(&mut record[..], &Message::Data(packet)).unwrap();
            let Message::Data(Packet::Clipboard { chunk, .. }) =
                serde_json::from_slice(&record).unwrap()
            else {
                panic!()
            };
            let last = chunk.last;
            assert_eq!(buffer.push(chunk).as_deref(), last.then_some(&text));
        }
        assert!(buffer.push(chunks("replay").next().unwrap()).is_none());
    }

    #[test]
    fn drops_oversized_malformed_or_sensitive_text() {
        let key = super::super::DiscoveryKey::generate().unwrap();
        for text in [
            "".to_owned(),
            "x".repeat(LIMIT + 1),
            "a\0b".into(),
            format!("My key is {}", key.encode()),
        ] {
            assert!(!shareable(&text));
            let mut buffer = ClipboardBuffer::default();
            assert!(chunks(&text).all(|chunk| buffer.push(chunk).is_none()));
        }
        let mut buffer = ClipboardBuffer::default();
        let text = "x".repeat(CHUNK + 1);
        assert!(buffer.push(chunks(&text).nth(1).unwrap()).is_none());
        assert!(chunks(&text).all(|chunk| buffer.push(chunk).is_none()));
    }
}
