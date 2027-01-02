//! Transfer a single text snapshot at a mutually approved handoff. Clipboard
//! access can wait on another process, so keep it off the input loop.
use relay_links::{ClipboardBuffer, ClipboardChunk, Content, Id, Mesh, TRANSFER_LIMIT};
use std::{
    sync::{
        Arc, Weak,
        mpsc::{Receiver, SyncSender, TrySendError, sync_channel},
    },
    thread,
};
use zeroize::Zeroizing;

type Text = Zeroizing<String>;

enum Job {
    Read,
    Write(Text),
}

#[derive(Default)]
pub struct Clipboard {
    // Peer, focus counter, sending. None while paused or missing consent.
    route: Option<(Id, u64, bool)>,
    // Mesh restarts can reuse a counter. A fresh token invalidates even an
    // identical handoff that was still waiting on an OS clipboard read.
    token: Arc<()>,
    incoming: ClipboardBuffer,
    received: bool,
    pending: Option<Job>,
    worker: Option<Worker>,
}

impl Clipboard {
    pub fn route(&mut self, route: Option<(Id, u64, bool)>) {
        if self.route == route {
            return;
        }
        self.token = Arc::new(());
        self.route = route;
        self.incoming = ClipboardBuffer::default();
        self.received = false;
        self.pending = matches!(route, Some((_, _, true))).then_some(Job::Read);
    }

    pub fn receive(&mut self, peer: Id, counter: u64, chunk: ClipboardChunk) {
        if self.route == Some((peer, counter, false))
            && let Some(text) = self.incoming.push(chunk)
        {
            self.snapshot(peer, counter, text);
        }
    }

    pub fn snapshot(&mut self, peer: Id, counter: u64, text: Text) {
        if !self.received && self.route == Some((peer, counter, false)) {
            self.received = true;
            self.pending = Some(Job::Write(text));
        }
    }

    pub fn poll(&mut self, mesh: &Mesh) {
        if self.worker.is_none() && self.pending.is_some() {
            self.worker = Worker::start();
        }
        let Some(worker) = &self.worker else { return };
        if let Ok((token, text)) = worker.reads.try_recv()
            && token.strong_count() != 0
            && let Some((id, counter, true)) = self.route
        {
            if !mesh.send_clipboard(id, counter, &text) {
                mesh.handoff(id, counter, &Content::Text(text));
            }
        }
        if let Some(job) = self.pending.take()
            && let Err(TrySendError::Full((_, job))) =
                worker.jobs.try_send((Arc::downgrade(&self.token), job))
        {
            self.pending = Some(job);
        }
    }
}

struct Worker {
    jobs: SyncSender<(Weak<()>, Job)>,
    reads: Receiver<(Weak<()>, Text)>,
}

impl Worker {
    fn start() -> Option<Self> {
        let (jobs, work) = sync_channel::<(Weak<()>, Job)>(1);
        let (done, reads) = sync_channel(1);
        thread::Builder::new()
            .name("clipboard".into())
            .spawn(move || {
                // Keep the clipboard owner alive between writes on Linux.
                let mut clipboard = None;
                for (token, job) in work {
                    if token.strong_count() == 0 {
                        continue;
                    }
                    if clipboard.is_none() {
                        clipboard = arboard::Clipboard::new().ok();
                    }
                    let Some(board) = &mut clipboard else {
                        continue;
                    };
                    match job {
                        Job::Read => {
                            if let Ok(text) = board.get_text() {
                                let text = Zeroizing::new(text);
                                if token.strong_count() != 0
                                    && text.len() < TRANSFER_LIMIT
                                    && !text.is_empty()
                                    && !text.contains('\0')
                                    && !text.contains("kw1_")
                                {
                                    let _ = done.send((token, text));
                                }
                            }
                        }
                        Job::Write(text) if token.strong_count() != 0 => {
                            let _ = board.set_text(text.as_str());
                        }
                        Job::Write(_) => {}
                    }
                }
            })
            .ok()?;
        Some(Self { jobs, reads })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hello() -> ClipboardChunk {
        serde_json::from_str(r#"{"offset":0,"last":true,"data":"aGVsbG8"}"#).unwrap()
    }

    #[test]
    fn receives_once_only_for_the_negotiated_sender_and_focus() {
        let mut clipboard = Clipboard::default();
        let id = [1; 32];
        clipboard.receive(id, 1, hello());
        assert!(clipboard.pending.is_none());
        clipboard.route(Some((id, 1, false)));
        clipboard.receive([2; 32], 1, hello());
        clipboard.receive(id, 2, hello());
        assert!(clipboard.pending.is_none());
        clipboard.receive(id, 1, hello());
        assert!(matches!(clipboard.pending.take(), Some(Job::Write(text)) if *text == "hello"));
        clipboard.receive(id, 1, hello());
        assert!(clipboard.pending.is_none());
    }

    #[test]
    fn read_once_and_cancel_on_route_change_even_if_the_counter_repeats() {
        let mut clipboard = Clipboard::default();
        let route = Some(([1; 32], 1, true));
        clipboard.route(route);
        let delayed = Arc::downgrade(&clipboard.token);
        assert!(matches!(clipboard.pending.take(), Some(Job::Read)));
        clipboard.route(route);
        clipboard.receive([1; 32], 1, hello());
        assert!(clipboard.pending.is_none());
        clipboard.route(None);
        clipboard.route(route);
        assert_eq!(delayed.strong_count(), 0);
        assert!(matches!(clipboard.pending, Some(Job::Read)));
    }
}
