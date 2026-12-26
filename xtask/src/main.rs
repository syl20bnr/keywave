use std::process::Command as Process;
use tracel_xtask::prelude::*;

mod commands;
mod package;

#[macros::declare_command_args(None, None)]
struct RunArgs {
    /// Launch an optimized binary.
    #[arg(long)]
    release: bool,
    /// Launch with this many made-up computers. Nothing outside of Keywave
    /// changes, and it runs next to the installed one.
    #[arg(long, value_name = "COMPUTERS")]
    demo: Option<usize>,
}

#[macros::base_commands]
enum Command {
    /// Launch Keywave in the system tray.
    Run(RunArgs),
    /// Build a release for this host in dist/ without installing it.
    Package,
    /// Write the licenses of all dependencies to THIRD-PARTY-NOTICES.txt.
    Notices,
    /// Update the sponsors on the About page from GitHub.
    Sponsors,
    /// Check the Ueye Iced scenes.
    Scenes,
}

fn main() -> anyhow::Result<()> {
    let (args, environment) = init_xtask::<Command>(parse_args::<Command>()?)?;
    match args.command {
        Command::Run(args) => {
            let mut cargo = Process::new("cargo");
            cargo.args(["run", "--locked", "--package", "keywave"]);
            if args.release {
                cargo.arg("--release");
            }
            if let Some(count) = args.demo {
                cargo.args(["--", "--demo", &count.to_string()]);
            }
            run(&mut cargo)
        }
        Command::Package => package::build(),
        Command::Notices => commands::notices::write(),
        Command::Sponsors => commands::sponsors::update(),
        Command::Scenes => {
            for (scene, script) in [
                ("main", "tests/settings.json"),
                ("solo", "tests/discovery.json"),
                ("pair", "tests/pair.json"),
                ("welcome", "tests/welcome.json"),
                ("update", "tests/update.json"),
                ("update-notice", "tests/update-notice.json"),
            ] {
                check_scene(scene, script)?;
            }
            Ok(())
        }
        _ => dispatch_base_commands(args, environment),
    }
}

fn root() -> &'static std::path::Path {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
}

fn run(command: &mut Process) -> anyhow::Result<()> {
    let status = command.current_dir(root()).status()?;
    anyhow::ensure!(status.success(), "{command:?} exited with {status}");
    Ok(())
}

// Invoke the testkit from the same checkout as the application. An installed
// CLI may predate the iced-minimal backend or speak a different protocol.
fn check_scene(scene: &str, script: &str) -> anyhow::Result<()> {
    use serde_json::{Value, json};
    use std::fs;
    let output = root().join("target/scenes").join(scene);
    fs::create_dir_all(&output)?;
    let request = output.join("request.json");
    let response = output.join("response.json");
    let read = |path: &str| -> anyhow::Result<Value> {
        Ok(serde_json::from_slice(&fs::read(root().join(path))?)?)
    };
    let (width, height) = match scene {
        "welcome" | "update" => (540, 584),
        "update-notice" => (540, 616),
        _ => (1280, 800),
    };
    fs::write(
        &request,
        serde_json::to_vec(&json!({
            "schema_version":1, "operation":"check", "scene":scene, "width":width, "height":height,
            "mode":"dark", "theme":read("theme.json")?, "script":read(script)?,
            "output":output, "baseline":root().join(format!("tests/ueye-baselines/iced/{scene}-expanded-dark.png")),
            "update_baselines":false,
        }))?,
    )?;
    run(Process::new("cargo")
        .args([
            "run",
            "--locked",
            "--quiet",
            "--package",
            "keywave-scenes",
            "--",
        ])
        .arg(request)
        .arg(&response))?;
    let result: Value = serde_json::from_slice(&fs::read(response)?)?;
    anyhow::ensure!(
        result["passed"] == true,
        "Scene {scene} failed: {}",
        result["diagnostics"]
    );
    Ok(())
}
