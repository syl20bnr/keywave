#![cfg_attr(windows, windows_subsystem = "windows")]

mod clipboard;
mod config;
mod panel;
mod recovery;
mod routing;
mod session;
mod share;
mod smoothing;
mod startup;

use anyhow::{Context, Result};
use relay_desktop::{Action, State};
use std::{sync::mpsc, thread};

fn main() -> Result<()> {
    let arg = std::env::args_os().nth(1);
    if arg.as_ref().is_some_and(|arg| arg == "--panel") {
        return keywave::run_panel();
    }
    let restored = arg.as_ref().is_some_and(|arg| arg == "--update-failed");
    let dirs = directories::ProjectDirs::from("com", "syl20bnr", "Keywave")
        .context("Cannot locate your local profile folder")?;
    if arg.as_ref().is_some_and(|arg| arg == recovery::ARG) {
        return recovery::run(dirs.config_local_dir().to_owned());
    }
    let Some(store) =
        config::Store::open_with_recovery(dirs.config_local_dir(), recovery::confirm)?
    else {
        return Ok(());
    };
    let (actions, rx) = mpsc::channel();
    let (display, updates) = mpsc::channel::<State>();
    let worker = thread::Builder::new()
        .name("keywave".into())
        .spawn(move || session::run(store, rx, display, restored))?;
    let mut starting = true;
    let result = relay_desktop::run(dirs.cache_dir().to_owned(), move |action| {
        if action != Action::Tick {
            let _ = actions.send(action);
        }
        let state = updates.try_iter().reduce(State::then);
        if starting && state.is_some() {
            keywave::update::cleanup();
            starting = false;
        }
        state
    });
    let restart = worker
        .join()
        .map_err(|_| anyhow::anyhow!("Input worker stopped"))?;
    if let Some(restart) = restart {
        restart.launch()?;
    }
    result.map_err(anyhow::Error::msg)
}
