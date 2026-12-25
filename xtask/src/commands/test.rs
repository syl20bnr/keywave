use std::process::Command as Process;
use strum::IntoEnumIterator;
use tracel_xtask::prelude::*;

/// The package in popup/, a workspace of its own that the base command can't see.
const POPUP: &str = "keywave-popup";

#[macros::extend_command_args(TestCmdArgs, Target, KeywaveTestSubCommand)]
pub struct KeywaveTestCmdArgs {}

#[macros::extend_subcommands(TestSubCommand)]
pub enum KeywaveTestSubCommand {
    /// Run the tests of the switch popup.
    Popup,
}

pub fn handle_command(
    args: KeywaveTestCmdArgs,
    env: Environment,
    ctx: Context,
) -> anyhow::Result<()> {
    match args.get_command() {
        KeywaveTestSubCommand::Popup => {
            // The base arguments have no command for the popup.
            let mut base = args.clone();
            base.command = None;
            if !base_commands::test::check_environment(&base.try_into()?, &env) {
                std::process::exit(1);
            }
            popup(&args)
        }
        KeywaveTestSubCommand::All => KeywaveTestSubCommand::iter()
            .filter(|command| *command != KeywaveTestSubCommand::All)
            .filter(|command| *command != KeywaveTestSubCommand::Popup || includes_popup(&args))
            .try_for_each(|command| {
                let mut args = args.clone();
                args.command = Some(command);
                handle_command(args, env.clone(), ctx.clone())
            }),
        _ => base_commands::test::handle_command(args.try_into()?, env, ctx),
    }
}

/// Whether `test all` with these arguments covers the popup too.
fn includes_popup(args: &KeywaveTestCmdArgs) -> bool {
    let named = |names: &[String]| names.iter().any(|name| name == POPUP);
    args.miri.is_none()
        && args.target != Target::Examples
        && !named(&args.exclude)
        && (args.only.is_empty() || named(&args.only))
}

fn popup(args: &KeywaveTestCmdArgs) -> anyhow::Result<()> {
    let mut cargo = Process::new("cargo");
    cargo.args(["test", "--locked", "--manifest-path", "popup/Cargo.toml"]);
    if let Some(jobs) = args.jobs {
        cargo.args(["--jobs", &jobs.to_string()]);
    }
    if args.release {
        cargo.arg("--release");
    }
    cargo.args(&args.test).args(["--", "--color=always"]);
    if let Some(threads) = args.threads {
        cargo.args(["--test-threads", &threads.to_string()]);
    }
    if args.no_capture {
        cargo.arg("--nocapture");
    }
    crate::run(&mut cargo)
}
