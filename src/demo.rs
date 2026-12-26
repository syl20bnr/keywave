//! Made-up computers, to try the whole app on a single one. They answer like
//! paired computers, but nothing leaves this one.
use crate::config::{Profile, Store};
use anyhow::{Context, Result};
use keywave::{Id, Layout, MOST_PLACES, Recipients};
use relay_links::{Event, Mesh, Packet};
use std::{
    cell::RefCell,
    collections::VecDeque,
    ffi::OsString,
    path::Path,
    time::{Duration, Instant},
};

pub use relay_links::Content;

/// The argument that starts Keywave with a number of them.
pub const ARG: &str = "--demo";
/// This one needs a place too.
const MOST: usize = MOST_PLACES - 1;
/// How long they take to answer.
const ANSWER: Duration = Duration::from_millis(400);

const COMPUTERS: [(&str, &str); 8] = [
    ("Orion", "linux"),
    ("Studio", "macos"),
    ("Atelier", "windows"),
    ("Zenith", "macos"),
    ("Mélodie", "linux"),
    ("鍵盤", "windows"),
    ("Server", "linux"),
    ("Kitchen", "macos"),
];

/// How many computers to make up. None without the argument for it.
pub fn count(mut args: impl Iterator<Item = OsString>) -> Result<Option<usize>> {
    if args.next().is_none_or(|arg| arg != ARG) {
        return Ok(None);
    }
    let count = args.next().and_then(|n| n.to_str()?.parse().ok());
    let count = count.filter(|n| (1..=MOST).contains(n));
    let count = count.with_context(|| format!("Use {ARG} with a number from 1 to {MOST}"))?;
    Ok(Some(count))
}

fn computer(index: usize) -> (Id, String, String) {
    let (name, os) = COMPUTERS[index % COMPUTERS.len()];
    let round = index / COMPUTERS.len();
    let name = match round {
        0 => name.into(),
        _ => format!("{name} {}", round + 1),
    };
    ([index as u8 + 1; 32], name, os.into())
}

/// A profile of its own in `dir`, with the computers already paired.
pub fn store(dir: &Path, count: usize) -> Result<Store> {
    let store = Store::open_with_recovery(dir, || Ok(false))?;
    let mut store = store.context("Could not make a profile")?;
    let mut profile = store.profile.clone();
    profile.first_run = false;
    profile.trusted = (0..count)
        .map(computer)
        .map(|(id, name, _)| (id, name))
        .collect();
    // The tray and the window tell it apart from the real one.
    profile.preferences.name = "Demo".into();
    profile.preferences.sound = true;
    profile.preferences.controls.recipients = Recipients::All;
    // Never the folder with the real ones.
    profile.preferences.clipboard_folder = Some(dir.join("Clipboards"));
    store.commit(profile)?;
    Ok(store)
}

/// The other computers, real or not.
pub enum Network {
    Mesh(Mesh),
    Demo(Demo),
}

pub struct Demo {
    count: usize,
    /// What they answer, and when.
    answers: RefCell<VecDeque<(Instant, Event)>>,
}

impl Demo {
    pub fn start(count: usize, profile: &Profile) -> Self {
        let demo = Self {
            count,
            answers: Default::default(),
        };
        for (id, ..) in (0..count).map(computer) {
            let trusted = profile.trusted.iter().any(|(peer, _)| *peer == id);
            demo.meet(id, trusted, Instant::now());
        }
        demo
    }

    fn meet(&self, id: Id, trusted: bool, at: Instant) {
        let Some((id, name, os)) = (0..self.count).map(computer).find(|c| c.0 == id) else {
            return;
        };
        let event = Event::Peer {
            id,
            name,
            // Only paired computers tell this.
            os: trusted.then_some(os),
            trusted,
            ready: trusted,
            receive_only: false,
            clipboard: false,
            transfer: trusted,
        };
        self.answers.borrow_mut().push_back((at, event));
    }

    fn next(&self, now: Instant) -> Option<Event> {
        let mut answers = self.answers.borrow_mut();
        let (_, event) = answers.pop_front_if(|(at, _)| *at <= now)?;
        Some(event)
    }
}

impl Network {
    /// None for a demo.
    pub fn mesh(&self) -> Option<&Mesh> {
        match self {
            Self::Mesh(mesh) => Some(mesh),
            Self::Demo(_) => None,
        }
    }

    pub fn id(&self) -> Id {
        self.mesh().map_or([0xff; 32], Mesh::id)
    }

    pub fn try_recv(&self) -> Option<Event> {
        match self {
            Self::Mesh(mesh) => mesh.try_recv(),
            Self::Demo(demo) => demo.next(Instant::now()),
        }
    }

    pub fn send(&self, id: Id, packet: Packet) -> bool {
        self.mesh().is_none_or(|mesh| mesh.send(id, packet))
    }

    pub fn arrange(&self, id: Id, layout: &Layout) {
        if let Some(mesh) = self.mesh() {
            mesh.arrange(id, layout);
        }
    }

    pub fn rename(&self, name: String) {
        if let Some(mesh) = self.mesh() {
            mesh.rename(name);
        }
    }

    pub fn approve(&self, id: Id, trusted: bool, allow_input: bool) {
        match self {
            Self::Mesh(mesh) => mesh.approve(id, trusted, allow_input),
            Self::Demo(demo) => demo.meet(id, trusted, Instant::now() + ANSWER),
        }
    }

    pub fn transfer(&self, id: Id, content: &Content) -> bool {
        match self {
            Self::Mesh(mesh) => mesh.transfer(id, content),
            Self::Demo(demo) => {
                let answer = (Instant::now() + ANSWER, Event::Sent(id, true));
                demo.answers.borrow_mut().push_back(answer);
                true
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn the_argument_needs_a_number_of_computers() {
        let count = |args: &[&str]| count(args.iter().map(OsString::from));
        assert_eq!(count(&[]).unwrap(), None);
        assert_eq!(count(&["--panel", "3"]).unwrap(), None);
        assert_eq!(count(&[ARG, "3"]).unwrap(), Some(3));
        assert_eq!(count(&[ARG, "31"]).unwrap(), Some(31));
        for wrong in [&[ARG][..], &[ARG, "0"], &[ARG, "32"], &[ARG, "many"]] {
            assert!(count(wrong).is_err());
        }
    }

    #[test]
    fn the_computers_are_all_different_and_valid() {
        let computers: Vec<_> = (0..MOST).map(computer).collect();
        let ids: HashSet<_> = computers.iter().map(|c| c.0).collect();
        let names: HashSet<_> = computers.iter().map(|c| &c.1).collect();
        assert_eq!((ids.len(), names.len()), (MOST, MOST));
        assert!(
            names
                .iter()
                .all(|n| n.chars().count() <= keywave::NAME_LIMIT)
        );
    }
}
