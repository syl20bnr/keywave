//! Transfer a single snapshot at a mutually approved handoff. Clipboard
//! access can wait on another process, so keep it off the input loop.
use relay_links::{ClipboardBuffer, ClipboardChunk, Content, Id, Mesh};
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
    Read { files: bool },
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
        self.pending = matches!(route, Some((_, _, true))).then_some(Job::Read { files: false });
    }

    pub fn receive(&mut self, peer: Id, counter: u64, chunk: ClipboardChunk) {
        if self.route == Some((peer, counter, false))
            && let Some(text) = self.incoming.push(chunk)
            && self.accept(peer, counter).is_some()
        {
            self.pending = Some(Job::Write(text));
        }
    }

    pub fn accept(&mut self, peer: Id, counter: u64) -> Option<Weak<()>> {
        if self.received || self.route != Some((peer, counter, false)) {
            return None;
        }
        self.received = true;
        Some(Arc::downgrade(&self.token))
    }

    pub fn write(&mut self, text: Text) {
        self.pending = Some(Job::Write(text));
    }

    pub fn poll(&mut self, mesh: &Mesh) {
        if self.worker.is_none() && self.pending.is_some() {
            self.worker = Worker::start();
        }
        let Some(worker) = &self.worker else { return };
        if let Ok((token, content)) = worker.reads.try_recv()
            && token.strong_count() != 0
            && let Some((id, counter, true)) = self.route
        {
            let sent =
                matches!(&content, Content::Text(text) if mesh.send_clipboard(id, counter, text));
            if !sent {
                mesh.handoff(id, counter, &content);
            }
        }
        if let Some(Job::Read { files }) = &mut self.pending
            && let Some((id, _, true)) = self.route
        {
            *files = mesh.shares_files(id);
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
    reads: Receiver<(Weak<()>, Content)>,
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
                        Job::Read { files } => {
                            if let Ok(content) = crate::share::read(
                                board,
                                files.then_some(relay_links::HANDOFF_MEDIA_LIMIT),
                            ) && token.strong_count() != 0
                            {
                                let _ = done.send((token, content));
                            }
                        }
                        Job::Write(text) => crate::share::retry_write(
                            || token.strong_count() == 0,
                            || board.set_text(text.as_str()),
                        ),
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
    fn a_bulk_snapshot_is_bound_to_one_switch_and_excludes_legacy_replays() {
        let mut clipboard = Clipboard::default();
        let id = [1; 32];
        clipboard.route(Some((id, 4, false)));
        assert!(clipboard.accept(id, 3).is_none());
        assert!(clipboard.accept([2; 32], 4).is_none());
        let token = clipboard.accept(id, 4).unwrap();
        clipboard.receive(id, 4, hello());
        assert!(clipboard.pending.is_none());
        assert!(clipboard.accept(id, 4).is_none());
        clipboard.route(None);
        assert_eq!(token.strong_count(), 0);
    }

    #[test]
    fn read_once_and_cancel_on_route_change_even_if_the_counter_repeats() {
        let mut clipboard = Clipboard::default();
        let route = Some(([1; 32], 1, true));
        clipboard.route(route);
        let delayed = Arc::downgrade(&clipboard.token);
        assert!(matches!(clipboard.pending.take(), Some(Job::Read { .. })));
        clipboard.route(route);
        clipboard.receive([1; 32], 1, hello());
        assert!(clipboard.pending.is_none());
        clipboard.route(None);
        clipboard.route(route);
        assert_eq!(delayed.strong_count(), 0);
        assert!(matches!(clipboard.pending, Some(Job::Read { .. })));
    }
}
