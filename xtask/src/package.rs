use crate::{root, run};
use anyhow::{Context, Result, bail, ensure};
use std::{env, fs, path::Path, process::Command};

const LEGAL: [&str; 2] = ["LICENSE", crate::commands::notices::FILE];

pub fn build() -> Result<()> {
    let target = root().join(env::var_os("CARGO_TARGET_DIR").unwrap_or_else(|| "target".into()));
    run(Command::new("cargo")
        .args([
            "build",
            "--locked",
            "--release",
            "--package",
            "keywave",
            "--bin",
            "keywave",
        ])
        .arg("--target-dir")
        .arg(&target))?;

    let binary = target
        .join("release")
        .join(format!("keywave{}", env::consts::EXE_SUFFIX));
    let dist = root().join("dist");
    let output = match env::consts::OS {
        "windows" => {
            let exe = dist.join("Keywave.exe");
            copy(&binary, &exe)?;
            exe
        }
        "macos" => {
            let app = dist.join("Keywave.app");
            bundle(&binary, &app, &app_version()?)?;
            run(Command::new("plutil")
                .arg("-lint")
                .arg(app.join("Contents/Info.plist")))?;
            run(Command::new("codesign")
                .args(["--force", "--sign", "-"])
                .arg(&app))?;
            run(Command::new("codesign")
                .args(["--verify", "--strict"])
                .arg(&app))?;
            app
        }
        "linux" => {
            let tree = dist.join("keywave-linux");
            linux_tree(&binary, &tree)?;
            tree
        }
        other => bail!("Packaging is unavailable for {other}"),
    };
    println!("Packaged {}", output.display());
    Ok(())
}

fn copy(from: &Path, to: &Path) -> Result<()> {
    fs::create_dir_all(to.parent().unwrap())?;
    fs::copy(from, to)
        .with_context(|| format!("Cannot copy {} to {}", from.display(), to.display()))?;
    Ok(())
}

fn linux_tree(binary: &Path, tree: &Path) -> Result<()> {
    copy(binary, &tree.join("bin/keywave"))?;
    for file in LEGAL {
        copy(
            &root().join(file),
            &tree.join("share/licenses/keywave").join(file),
        )?;
    }
    copy(
        &root().join("packaging/keywave.desktop"),
        &tree.join("share/applications/keywave.desktop"),
    )?;
    copy(
        &root().join("brand/mark.svg"),
        &tree.join("share/icons/hicolor/scalable/apps/keywave.svg"),
    )
}

fn bundle(binary: &Path, app: &Path, version: &str) -> Result<()> {
    let contents = app.join("Contents");
    copy(binary, &contents.join("MacOS/Keywave"))?;
    for file in LEGAL {
        copy(&root().join(file), &contents.join("Resources").join(file))?;
    }
    copy(
        &root().join("packaging/Keywave.icns"),
        &contents.join("Resources/Keywave.icns"),
    )?;
    let plist = include_str!("../../packaging/Info.plist").replace("@VERSION@", version);
    fs::write(contents.join("Info.plist"), plist)?;
    Ok(())
}

// CARGO_PKG_VERSION belongs to xtask. Ask Cargo for Keywave's own version.
fn app_version() -> Result<String> {
    let output = Command::new("cargo")
        .current_dir(root())
        .args(["pkgid", "--locked", "--package", "keywave"])
        .output()?;
    ensure!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let id = std::str::from_utf8(&output.stdout)?.trim();
    let (_, version) = id
        .rsplit_once(['@', '#'])
        .context("Missing Cargo package version")?;
    let version = version.split(['-', '+']).next().unwrap();
    ensure!(
        version.split('.').count() == 3 && version.split('.').all(|n| n.parse::<u64>().is_ok()),
        "Invalid bundle version {version}"
    );
    Ok(version.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packages_reference_their_bundled_files() -> Result<()> {
        let dir = env::temp_dir().join(format!("keywave-xtask-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let binary = dir.join("fixture");
        fs::write(&binary, "test binary")?;
        let app = dir.join("Keywave.app");
        bundle(&binary, &app, "1.2.3")?;
        let plist = fs::read_to_string(app.join("Contents/Info.plist"))?;
        assert_eq!(plist.matches("<string>1.2.3</string>").count(), 2);
        assert!(plist.contains("<string>_keywave._tcp</string>"));
        assert!(plist.contains("<string>Keywave.icns</string>"));
        assert!(app.join("Contents/Resources/Keywave.icns").is_file());
        for file in LEGAL {
            assert!(app.join("Contents/Resources").join(file).is_file());
        }
        assert_eq!(
            fs::read_to_string(app.join("Contents/MacOS/Keywave"))?,
            "test binary"
        );

        let tree = dir.join("keywave-linux");
        linux_tree(&binary, &tree)?;
        let entry = fs::read_to_string(tree.join("share/applications/keywave.desktop"))?;
        assert!(entry.lines().any(|line| line == "Exec=keywave"));
        assert!(entry.lines().any(|line| line == "Icon=keywave"));
        for file in LEGAL {
            assert!(tree.join("share/licenses/keywave").join(file).is_file());
        }
        assert_eq!(
            fs::read(tree.join("share/icons/hicolor/scalable/apps/keywave.svg"))?,
            include_bytes!("../../brand/mark.svg")
        );
        assert_eq!(fs::read_to_string(tree.join("bin/keywave"))?, "test binary");
        fs::remove_dir_all(dir)?;
        Ok(())
    }
}
