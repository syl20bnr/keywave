use anyhow::{Context, Result, ensure};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};
use tempfile::TempDir;

const PREFIX: &str = ".keywave-update-";
const PENDING: &str = "pending-start";
const CLEANUP: &str = "KEYWAVE_UPDATE_CLEANUP";

pub(super) struct Target {
    pub name: &'static str,
    exe: PathBuf,
    destination: PathBuf,
    #[cfg(target_os = "linux")]
    package: Option<Package>,
}

impl Target {
    pub fn current() -> Result<Self> {
        let exe = std::env::current_exe()?;
        #[cfg(windows)]
        {
            ensure!(cfg!(target_arch = "x86_64"), "Updates require Windows x64.");
            Ok(Self {
                name: "Keywave-windows-x86_64.exe",
                destination: exe.clone(),
                exe,
            })
        }
        #[cfg(target_os = "macos")]
        {
            let app = exe
                .ancestors()
                .nth(3)
                .context("Cannot locate Keywave.app")?;
            ensure!(
                cfg!(target_arch = "aarch64")
                    && app.extension().is_some_and(|ext| ext == "app")
                    && exe.ends_with("Contents/MacOS/Keywave"),
                "Install the Keywave app for Apple silicon before updating."
            );
            Ok(Self {
                name: "Keywave-macos-arm64.zip",
                destination: app.to_owned(),
                exe,
            })
        }
        #[cfg(target_os = "linux")]
        {
            ensure!(cfg!(target_arch = "x86_64"), "Updates require Linux x64.");
            let package = if exe == Path::new("/usr/bin/keywave") {
                Some(Package::detect()?)
            } else {
                None
            };
            let name = match package {
                Some(Package::Debian) => "Keywave-linux-x86_64.deb",
                Some(Package::Arch) => "Keywave-linux-x86_64.pkg.tar.zst",
                Some(Package::Fedora) => "Keywave-linux-x86_64.rpm",
                None => "Keywave-linux-x86_64.tar.gz",
            };
            Ok(Self {
                name,
                destination: exe.clone(),
                exe,
                package,
            })
        }
    }

    pub fn install(self, bytes: Vec<u8>) -> Result<Restart> {
        let mut builder = tempfile::Builder::new();
        builder.prefix(PREFIX);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(fs::Permissions::from_mode(0o700));
        }
        #[cfg(target_os = "linux")]
        if let Some(package) = self.package {
            let work = builder.tempdir_in("/tmp")?;
            let path = work.path().join(self.name);
            fs::write(&path, bytes)?;
            package.install(&path)?;
            return Ok(Restart {
                exe: self.exe,
                replacement: None,
            });
        }
        // Stage on the same filesystem so renames can't become partial copies.
        let work = builder
            .tempdir_in(parent(&self.destination)?)
            .context("Cannot write to the Keywave installation folder")?;
        let path = work.path().join(self.name);
        fs::write(&path, bytes)?;
        let staged = unpack(&path, &self.destination)?;
        let replacement = Replacement {
            work,
            destination: self.destination,
            staged,
        };
        Ok(Restart {
            exe: self.exe,
            replacement: Some(replacement),
        })
    }
}

fn parent(path: &Path) -> Result<&Path> {
    path.parent()
        .context("Cannot locate the installation folder")
}

#[cfg(windows)]
fn unpack(path: &Path, current: &Path) -> Result<PathBuf> {
    use std::os::windows::process::CommandExt;
    // Keep paths out of the script, including quotes in portable locations.
    // An Authenticode-signed install must keep the same Windows publisher.
    let windows = std::env::var_os("SystemRoot").context("Cannot locate Windows")?;
    let status = Command::new(Path::new(&windows).join("System32/WindowsPowerShell/v1.0/powershell.exe"))
        .creation_flags(0x08000000) // CREATE_NO_WINDOW
        .args(["-NoProfile", "-NonInteractive", "-Command", r#"
            $ErrorActionPreference = 'Stop'
            Import-Module "$PSHOME/Modules/Microsoft.PowerShell.Security/Microsoft.PowerShell.Security.psd1"
            $old = Get-AuthenticodeSignature -LiteralPath $env:KEYWAVE_CURRENT
            $new = Get-AuthenticodeSignature -LiteralPath $env:KEYWAVE_NEW
            if ($old.Status -eq 'NotSigned' -and $new.Status -eq 'NotSigned') { exit 0 }
            if ($new.Status -ne 'Valid') { exit 1 }
            if ($old.Status -ne 'NotSigned' -and $old.SignerCertificate.Subject -ne $new.SignerCertificate.Subject) { exit 1 }
        "#])
        .env("KEYWAVE_CURRENT", current)
        .env("KEYWAVE_NEW", path)
        .status()?;
    ensure!(
        status.success(),
        "Windows could not verify the Keywave publisher."
    );
    Ok(path.to_owned())
}

#[cfg(target_os = "macos")]
fn unpack(path: &Path, current: &Path) -> Result<PathBuf> {
    let dir = parent(path)?;
    let app = dir.join("Keywave.app");
    let status = Command::new("/usr/bin/ditto")
        .args(["-x", "-k"])
        .arg(path)
        .arg(dir)
        .status()?;
    ensure!(
        status.success() && app.join("Contents/MacOS/Keywave").is_file(),
        "Could not extract the Keywave application."
    );
    let signing = Command::new("/usr/bin/codesign")
        .args(["-d", "--verbose=4"])
        .arg(current)
        .output()?;
    ensure!(
        signing.status.success(),
        "Cannot inspect the installed application."
    );
    let description = String::from_utf8_lossy(&signing.stderr);
    let team = description
        .lines()
        .find_map(|line| line.strip_prefix("TeamIdentifier="))
        .context("Cannot identify the installed application's signing team")?;
    let mut requirement = String::from("-R=identifier \"com.syl20bnr.keywave\"");
    if team != "not set" {
        ensure!(
            team.len() == 10 && team.bytes().all(|b| b.is_ascii_alphanumeric()),
            "Invalid signing team."
        );
        requirement.push_str(&format!(
            " and anchor apple generic and certificate leaf[subject.OU] = \"{team}\""
        ));
    }
    let status = Command::new("/usr/bin/codesign")
        .args(["--verify", "--strict", &requirement])
        .arg(&app)
        .status()?;
    ensure!(
        status.success(),
        "The application failed signature verification."
    );
    Ok(app)
}

#[cfg(target_os = "linux")]
fn unpack(path: &Path, _current: &Path) -> Result<PathBuf> {
    let dir = parent(path)?;
    let entry = "keywave-linux/bin/keywave";
    let status = Command::new("/usr/bin/tar")
        .arg("-xzf")
        .arg(path)
        .arg("-C")
        .arg(dir)
        .arg(entry)
        .status()?;
    let exe = dir.join(entry);
    ensure!(
        status.success() && exe.symlink_metadata()?.is_file(),
        "Could not extract the Keywave executable."
    );
    Ok(exe)
}

#[cfg(target_os = "linux")]
#[derive(Clone, Copy)]
enum Package {
    Debian,
    Arch,
    Fedora,
}

#[cfg(target_os = "linux")]
impl Package {
    fn detect() -> Result<Self> {
        ensure!(
            Path::new("/usr/bin/pkexec").is_file(),
            "Install this update with your package manager. PolicyKit is unavailable."
        );
        for (program, query, package) in [
            ("/usr/bin/dpkg-query", "-W", Self::Debian),
            ("/usr/bin/pacman", "-Q", Self::Arch),
            ("/usr/bin/rpm", "-q", Self::Fedora),
        ] {
            if Command::new(program)
                .args([query, "keywave"])
                .output()
                .is_ok_and(|output| output.status.success())
            {
                return Ok(package);
            }
        }
        anyhow::bail!("Update this system installation with your package manager.")
    }

    fn install(self, path: &Path) -> Result<()> {
        // Only the native package manager runs as administrator, following
        // the desktop authentication prompt. The tray stays unprivileged.
        let mut command = Command::new("/usr/bin/pkexec");
        match self {
            Self::Debian => command.args(["/usr/bin/dpkg", "--install"]),
            Self::Arch => command.args(["/usr/bin/pacman", "--noconfirm", "-U"]),
            Self::Fedora => command.args(["/usr/bin/dnf", "-y", "install"]),
        };
        let status = command.arg(path).status()?;
        ensure!(
            status.success(),
            "The system package update failed or was cancelled."
        );
        Ok(())
    }
}

/// Dropping an unlaunched update leaves the current executable intact.
pub struct Restart {
    exe: PathBuf,
    replacement: Option<Replacement>,
}

impl Restart {
    pub fn launch(self) -> Result<()> {
        let mut command = Command::new(&self.exe);
        if let Some(replacement) = self.replacement {
            if let Err(error) = replacement.activate(&mut command) {
                // On failure, resume the restored version where possible.
                let _ = Command::new(&self.exe).arg("--update-failed").spawn();
                return Err(error);
            }
        } else {
            command.spawn()?;
        }
        Ok(())
    }
}

struct Replacement {
    work: TempDir,
    destination: PathBuf,
    staged: PathBuf,
}

impl Replacement {
    fn activate(self, launch: &mut Command) -> Result<()> {
        let previous = self.work.path().join("previous");
        let pending = self.work.path().join(PENDING);
        fs::write(&pending, [])?;
        launch.env(CLEANUP, self.work.path().file_name().unwrap());
        fs::rename(&self.destination, &previous).context("Cannot move the old version")?;
        let result = fs::rename(&self.staged, &self.destination).and_then(|()| {
            start_replacement(launch, &pending).inspect_err(|_| {
                let _ = fs::rename(&self.destination, &self.staged);
            })
        });
        if let Err(error) = result {
            if fs::rename(&previous, &self.destination).is_err() {
                // Never delete the backup if the filesystem refused rollback.
                let backup = self.work.keep().join("previous");
                anyhow::bail!(
                    "Could not restore Keywave. Previous copy saved at {}",
                    backup.display()
                );
            }
            return Err(error).context("Could not restart Keywave. Previous version restored");
        }
        Ok(())
    }
}

/// Spawn can succeed even when the loader or profile initialization fails.
/// Only roll back a process known to have exited. A slow start or a native
/// permission prompt must never trigger a second instance.
fn start_replacement(launch: &mut Command, pending: &Path) -> std::io::Result<()> {
    let mut child = launch.spawn()?;
    for _ in 0..200 {
        let status = child.try_wait();
        if !pending.exists() {
            return Ok(());
        }
        if let Ok(Some(status)) = status {
            return Err(std::io::Error::other(format!(
                "Keywave exited during startup ({status})"
            )));
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    Ok(())
}

/// Acknowledge startup after the tray receives its first session state.
/// Only collect our own fixed backup inside a sibling staging directory.
pub fn cleanup() {
    if let Ok(token) = std::env::var(CLEANUP)
        && let Some(suffix) = token.strip_prefix(PREFIX)
        && !suffix.is_empty()
        && suffix.bytes().all(|b| b.is_ascii_alphanumeric())
        && let Ok(exe) = std::env::current_exe()
        && let Some(parent) = installation_parent(&exe)
    {
        let dir = parent.join(token);
        if dir.is_symlink() {
            return;
        }
        let Ok(()) = fs::remove_file(dir.join(PENDING)) else {
            return;
        };
        // The previous executable may stay locked until the old tray exits.
        #[cfg(windows)]
        std::thread::spawn(move || {
            for _ in 0..60 {
                if !dir.is_dir() || dir.is_symlink() {
                    break;
                }
                let _ = fs::remove_file(dir.join("previous"));
                if fs::remove_dir(&dir).is_ok() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(250));
            }
        });
    }
}

fn installation_parent(exe: &Path) -> Option<&Path> {
    #[cfg(target_os = "macos")]
    if exe.ends_with("Contents/MacOS/Keywave") {
        return exe.ancestors().nth(4);
    }
    exe.parent()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restores_previous_file_if_replacement_cannot_start() -> Result<()> {
        let root = tempfile::tempdir()?;
        let destination = root.path().join("keywave");
        fs::write(&destination, b"previous")?;
        let work = tempfile::tempdir_in(root.path())?;
        let staged = work.path().join("replacement");
        fs::write(&staged, b"new")?;
        let replacement = Replacement {
            work,
            destination: destination.clone(),
            staged,
        };
        let missing = root.path().join("missing");
        assert!(replacement.activate(&mut Command::new(missing)).is_err());
        assert_eq!(fs::read(destination)?, b"previous");
        Ok(())
    }

    #[test]
    fn restores_previous_file_if_replacement_exits_before_tray_startup() -> Result<()> {
        let root = tempfile::tempdir()?;
        let destination = root.path().join("keywave");
        fs::write(&destination, b"previous")?;
        let work = tempfile::tempdir_in(root.path())?;
        let staged = work.path().join("replacement");
        fs::write(&staged, b"new")?;
        let replacement = Replacement {
            work,
            destination: destination.clone(),
            staged,
        };
        let mut child = Command::new(std::env::current_exe()?);
        child.arg("--list").stdout(std::process::Stdio::null());
        assert!(replacement.activate(&mut child).is_err());
        assert_eq!(fs::read(destination)?, b"previous");
        Ok(())
    }

    // Use a disposable copy of this test binary to exercise Windows' running
    // image lock and verify activation at the same path, including spaces.
    #[test]
    fn replaces_a_running_executable_and_relaunches_at_the_same_path() -> Result<()> {
        const STAGE: &str = "KEYWAVE_RESTART_TEST_STAGE";
        let exe = std::env::current_exe()?;
        let dir = parent(&exe)?;
        let command = |path: &Path, stage: &str| {
            let mut command = Command::new(path);
            command
                .arg("replaces_a_running_executable_and_relaunches_at_the_same_path")
                .env(STAGE, stage)
                .stdout(std::process::Stdio::null());
            command
        };
        match std::env::var(STAGE).as_deref() {
            Ok("replacement") => {
                cleanup();
                fs::write(
                    dir.join("restarted"),
                    exe.file_name().unwrap().as_encoded_bytes(),
                )?;
            }
            Ok("original") => {
                ensure!(
                    exe.ends_with("Keywave Test.exe"),
                    "Expected a disposable test image."
                );
                let work = tempfile::Builder::new().prefix(PREFIX).tempdir_in(dir)?;
                let staged = work.path().join("replacement.exe");
                fs::copy(&exe, &staged)?;
                #[cfg(windows)]
                unpack(&staged, &exe)?;
                let replacement = Replacement {
                    work,
                    destination: exe.clone(),
                    staged,
                };
                replacement.activate(&mut command(&exe, "replacement"))?;
            }
            _ => {
                let root = tempfile::tempdir()?;
                let original = root.path().join("Keywave Test.exe");
                fs::copy(&exe, &original)?;
                assert!(command(&original, "original").status()?.success());
                let marker = root.path().join("restarted");
                for _ in 0..200 {
                    if fs::read(&marker).is_ok_and(|v| v == b"Keywave Test.exe") {
                        return Ok(());
                    }
                    std::thread::sleep(std::time::Duration::from_millis(25));
                }
                anyhow::bail!("Relaunch did not complete.")
            }
        }
        Ok(())
    }
}
