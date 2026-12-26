//! Pipes are inherited only by our own settings window. No local control port.
use anyhow::Result;
use keywave::{Command, DiscoveryReply, Snapshot};
use std::{
    io::{BufRead, BufReader, Write},
    process::{Child, Stdio},
    sync::mpsc::{self, Receiver, Sender},
    thread,
};
use zeroize::Zeroizing;

pub enum Page {
    Current,
    #[cfg(target_os = "macos")]
    Settings,
    #[cfg(target_os = "macos")]
    Computers,
}

enum Update {
    State(Box<Snapshot>, Option<Page>),
    Discovery(DiscoveryReply),
}

pub struct Window {
    child: Child,
    updates: Sender<Update>,
    show: Option<Page>,
    commands: Receiver<Command>,
}

impl Window {
    pub fn open(page: Page) -> Result<Self> {
        let mut child = std::process::Command::new(std::env::current_exe()?)
            .arg("--panel")
            // Only the switch popup needs the graphics card.
            .env("ICED_BACKEND", "tiny-skia")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let mut input = child.stdin.take().unwrap();
        let output = child.stdout.take().unwrap();
        let (updates, rx) = mpsc::channel();
        let (tx, commands) = mpsc::channel::<Command>();
        // A window blocked in a native dialog must never stall input delivery.
        thread::spawn(move || {
            while let Ok(first) = rx.recv() {
                if send_batch(&mut input, std::iter::once(first).chain(rx.try_iter())).is_err() {
                    break;
                }
            }
        });
        thread::spawn(move || {
            for line in BufReader::new(output).lines().map_while(Result::ok) {
                if let Ok(command) = serde_json::from_str(&Zeroizing::new(line))
                    && tx.send(command).is_err()
                {
                    break;
                }
            }
        });
        Ok(Self {
            child,
            updates,
            // A new window is already visible. Send explicit navigation only.
            show: (!matches!(page, Page::Current)).then_some(page),
            commands,
        })
    }

    pub fn show(&mut self, page: Page) {
        self.show = Some(page);
    }

    pub fn update(&mut self, state: &Snapshot) {
        let _ = self
            .updates
            .send(Update::State(Box::new(state.clone()), self.show.take()));
    }

    pub fn discovery(&self, reply: DiscoveryReply) {
        let _ = self.updates.send(Update::Discovery(reply));
    }

    pub fn command(&self) -> Option<Command> {
        self.commands.try_recv().ok()
    }

    pub fn exited(&mut self) -> bool {
        self.child.try_wait().is_ok_and(|status| status.is_some())
    }
}

// Coalesce frequent device updates, but always deliver explicit key replies.
fn send_batch(mut pipe: impl Write, updates: impl Iterator<Item = Update>) -> Result<()> {
    let mut latest = None;
    let mut show = None;
    for update in updates {
        match update {
            Update::State(state, activate) => {
                latest = Some(state);
                show = activate.or(show);
            }
            Update::Discovery(reply) => {
                pipe.write_all(&Zeroizing::new(serde_json::to_vec(&reply)?))?;
                pipe.write_all(b"\n")?;
            }
        }
    }
    if let Some(state) = latest {
        serde_json::to_writer(&mut pipe, &state)?;
        pipe.write_all(b"\n")?;
    }
    if let Some(page) = show {
        pipe.write_all(match page {
            Page::Current => b"show\n",
            #[cfg(target_os = "macos")]
            Page::Settings => b"settings\n",
            #[cfg(target_os = "macos")]
            Page::Computers => b"computers\n",
        })?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use keywave::{DiscoveryKey, Preferences};

    #[test]
    fn discovery_replies_stay_separate_from_coalesced_device_updates() {
        let key = DiscoveryKey::generate().unwrap();
        let mut state = Snapshot {
            layout: Default::default(),
            local: [1; 32],
            target: [1; 32],
            preferences: Preferences::new("Studio".into()),
            announced_name: String::new(),
            peers: vec![],
            runtime: Default::default(),
            notice: None,
        };
        let first = Update::State(Box::new(state.clone()), Some(Page::Current));
        state.preferences.name = "Desk".into();
        let batch = [
            first,
            Update::Discovery(DiscoveryReply::Changed(key.clone())),
            Update::State(Box::new(state.clone()), None),
        ];
        let mut pipe = Vec::new();
        send_batch(&mut pipe, batch.into_iter()).unwrap();
        let output = String::from_utf8(pipe).unwrap();
        let mut lines = output.lines();
        let reply = serde_json::from_str(lines.next().unwrap()).unwrap();
        assert!(matches!(reply, DiscoveryReply::Changed(saved) if saved == key));
        let snapshot = lines.next().unwrap();
        assert!(!snapshot.contains("kw1_"));
        assert_eq!(serde_json::from_str::<Snapshot>(snapshot).unwrap(), state);
        assert_eq!(lines.next(), Some("show"));
        assert_eq!(lines.next(), None);

        #[cfg(target_os = "macos")]
        for (page, expected) in [(Page::Settings, "settings"), (Page::Computers, "computers")] {
            let batch = [Some(Page::Current), Some(page), None]
                .map(|show| Update::State(Box::new(state.clone()), show));
            let mut pipe = Vec::new();
            send_batch(&mut pipe, batch.into_iter()).unwrap();
            let output = String::from_utf8(pipe).unwrap();
            assert_eq!(output.lines().collect::<Vec<_>>(), [snapshot, expected]);
        }
    }
}
