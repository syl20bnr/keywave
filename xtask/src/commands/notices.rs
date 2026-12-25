//! Writes the licenses of everything Keywave ships to THIRD-PARTY-NOTICES.txt.
use crate::root;
use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    fmt::Write,
    fs,
    path::{Path, PathBuf},
    process::Command,
};

pub const FILE: &str = "THIRD-PARTY-NOTICES.txt";

/// Every program that ends up in a package, and where it runs.
const PROGRAMS: [(&str, &str, &str); 4] = [
    ("Cargo.toml", "keywave", "x86_64-pc-windows-msvc"),
    ("Cargo.toml", "keywave", "aarch64-apple-darwin"),
    ("Cargo.toml", "keywave", "x86_64-unknown-linux-gnu"),
    (
        "popup/Cargo.toml",
        "keywave-popup",
        "wasm32-unknown-unknown",
    ),
];

/// From https://www.nuget.org/packages/Microsoft.Web.WebView2/1.0.3650.58/License.
/// The crate that links the loader leaves it out.
const WEBVIEW2: &str = "\
Copyright (C) Microsoft Corporation. All rights reserved.

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are
met:

   * Redistributions of source code must retain the above copyright
notice, this list of conditions and the following disclaimer.
   * Redistributions in binary form must reproduce the above
copyright notice, this list of conditions and the following disclaimer
in the documentation and/or other materials provided with the
distribution.
   * The name of Microsoft Corporation, or the names of its contributors
may not be used to endorse or promote products derived from this
software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS
\"AS IS\" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT
LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR
A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT
OWNER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL,
SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT
LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE,
DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY
THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
(INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.";

struct Package {
    title: String,
    license: String,
    repository: String,
    authors: String,
    dir: PathBuf,
}

impl Package {
    fn offers(&self, license: &str) -> bool {
        self.license
            .split(|c: char| !(c.is_alphanumeric() || "-.".contains(c)))
            .any(|word| word == license)
    }

    /// The license to follow where the package gives a choice.
    fn choice(&self) -> &str {
        ["MIT", "Apache-2.0"]
            .into_iter()
            .find(|license| self.offers(license))
            .unwrap_or(&self.license)
    }

    /// The license files that apply, without the ones the choice leaves out.
    fn texts(&self) -> Result<Vec<String>> {
        let mut files = Vec::new();
        for entry in fs::read_dir(&self.dir)? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().to_uppercase();
            // No package offers only the GPL. See `choice`.
            if name.contains("GPL") {
                continue;
            }
            let legal = ["LICENSE", "LICENCE", "COPYING", "NOTICE", "COPYRIGHT"];
            if legal.iter().any(|start| name.starts_with(start)) && entry.path().is_file() {
                files.push((name, entry.path()));
            }
        }
        files.sort();
        ensure!(
            !self.license.contains("GPL") || self.choice() != self.license,
            "{} is under {}",
            self.title,
            self.license
        );
        if !self.license.contains(" AND ") && self.choice() == "MIT" {
            let mit = |name: &str| name.contains("MIT") || name.starts_with("NOTICE");
            if files.iter().any(|(name, _)| name.contains("MIT")) {
                files.retain(|(name, _)| mit(name));
            }
        }
        files
            .iter()
            .map(|(_, path)| {
                Ok(String::from_utf8_lossy(&fs::read(path)?)
                    .trim_start_matches('\u{feff}')
                    .replace("\r\n", "\n"))
            })
            .collect()
    }
}

fn metadata(manifest: &str, target: &str) -> Result<Value> {
    let output = Command::new("cargo")
        .current_dir(root())
        .args(["metadata", "--locked", "--format-version", "1"])
        .args(["--manifest-path", manifest, "--filter-platform", target])
        .output()?;
    ensure!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(serde_json::from_slice(&output.stdout)?)
}

fn list(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}

/// Adds the packages that `program` links, without build tools and macros.
fn collect(metadata: &Value, program: &str, found: &mut BTreeMap<String, Package>) -> Result<()> {
    let packages: HashMap<_, _> = list(&metadata["packages"])
        .map(|package| (text(&package["id"]), package))
        .collect();
    let nodes: HashMap<_, _> = list(&metadata["resolve"]["nodes"])
        .map(|node| (text(&node["id"]), node))
        .collect();
    let start = packages
        .iter()
        .find(|(_, package)| package["name"] == program)
        .context("Missing program")?;
    let mut queue = vec![start.0.clone()];
    let mut seen: HashSet<_> = queue.iter().cloned().collect();
    while let Some(id) = queue.pop() {
        let package = packages[&id];
        // Packages without a source are Keywave's own.
        if !package["source"].is_null() {
            let title = format!("{} {}", text(&package["name"]), text(&package["version"]));
            let authors: Vec<_> = list(&package["authors"])
                .map(|author| text(author).split(" <").next().unwrap().to_owned())
                .collect();
            let manifest = text(&package["manifest_path"]);
            found.entry(title.clone()).or_insert(Package {
                title,
                license: text(&package["license"]).replace('/', " OR "),
                repository: text(&package["repository"]),
                authors: authors.join(", "),
                dir: Path::new(&manifest).parent().unwrap().to_owned(),
            });
        }
        for dependency in list(&nodes[&id]["deps"]) {
            let id = text(&dependency["pkg"]);
            let linked = list(&dependency["dep_kinds"]).any(|kind| kind["kind"].is_null());
            let is_macro = list(&packages[&id]["targets"])
                .any(|target| list(&target["kind"]).any(|kind| kind == "proc-macro"));
            if linked && !is_macro && seen.insert(id.clone()) {
                queue.push(id);
            }
        }
    }
    Ok(())
}

fn is_copyright(line: &str) -> bool {
    let line = line.trim().to_lowercase();
    line.strip_prefix("copyright").is_some_and(|rest| {
        let rest = rest.trim_start_matches([' ', ':']);
        rest.starts_with(|c: char| c.is_ascii_digit() || c == '©')
            || rest.starts_with("(c)")
            || rest.starts_with("the ")
    })
}

/// Packages that share a license text, by their copyright lines.
#[derive(Default)]
struct Shared {
    body: String,
    owners: BTreeMap<String, BTreeSet<String>>,
}

#[derive(Default)]
struct Notices(BTreeMap<String, Shared>);

impl Notices {
    fn add(&mut self, title: &str, text: &str) {
        let (copyright, body): (Vec<_>, Vec<_>) = text.lines().partition(|l| is_copyright(l));
        let copyright: Vec<_> = copyright.iter().map(|line| line.trim()).collect();
        // Texts that differ only in case, line breaks and punctuation marks
        // around them are the same license.
        let key = body
            .join(" ")
            .to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .filter(|word| !word.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        let key = key
            .trim_start_matches("the mit license mit ")
            .trim_start_matches("the mit license ")
            .trim_start_matches("mit license ")
            .to_owned();
        let shared = self.0.entry(key).or_default();
        if shared.body.is_empty() {
            shared.body = body.join("\n").trim().to_owned();
        }
        shared
            .owners
            .entry(copyright.join("\n"))
            .or_default()
            .insert(title.to_owned());
    }

    fn render(&self) -> String {
        let mut out = String::from(
            "Keywave includes the software and fonts below. Each stays under its own license.\n",
        );
        let mut shared: Vec<_> = self.0.values().collect();
        let count = |s: &Shared| s.owners.values().map(BTreeSet::len).sum::<usize>();
        shared.sort_by(|a, b| count(b).cmp(&count(a)).then(a.body.cmp(&b.body)));
        for shared in shared {
            let _ = write!(out, "\n{}\n", "=".repeat(72));
            for (copyright, titles) in &shared.owners {
                let titles: Vec<_> = titles.iter().map(String::as_str).collect();
                let _ = write!(out, "\n{}\n", titles.join(", "));
                if !copyright.is_empty() {
                    let _ = writeln!(out, "{copyright}");
                }
            }
            if !shared.body.is_empty() {
                let _ = write!(out, "\n{}\n", shared.body);
            }
        }
        let lines: Vec<_> = out.lines().map(str::trim_end).collect();
        lines.join("\n") + "\n"
    }
}

pub fn write() -> Result<()> {
    let mut packages = BTreeMap::new();
    for (manifest, program, target) in PROGRAMS {
        collect(&metadata(manifest, target)?, program, &mut packages)?;
    }
    let mut texts = HashMap::new();
    let mut by_repository = HashMap::new();
    let mut by_license = HashMap::new();
    for package in packages.values() {
        let found = package.texts()?;
        if found.is_empty() {
            continue;
        }
        if !package.repository.is_empty() {
            by_repository
                .entry((&package.repository, package.choice()))
                .or_insert(found.clone());
        }
        // A package with a single license has its plain text.
        if found.len() == 1 && !package.license.contains(' ') {
            by_license
                .entry(package.license.clone())
                .or_insert(found[0].clone());
        }
        texts.insert(&package.title, found);
    }

    let mut notices = Notices::default();
    for package in packages.values() {
        let found = texts
            .get(&package.title)
            .or_else(|| by_repository.get(&(&package.repository, package.choice())));
        if let Some(found) = found {
            for text in found {
                notices.add(&package.title, text);
            }
            // The MPL asks to say where its source code is.
            if package.offers("MPL-2.0") && package.choice() != "MIT" {
                let link = package.title.replace(' ', "/");
                notices.add(
                    &package.title,
                    &format!("Its source code is at https://crates.io/crates/{link}."),
                );
            }
            continue;
        }
        if ["CC0-1.0", "Unlicense"].contains(&package.license.as_str()) {
            notices.add(
                &package.title,
                &format!("Dedicated to the public domain ({}).", package.license),
            );
            continue;
        }
        // Some packages leave the file out. Name their authors instead.
        let Some(text) = by_license.get(package.choice()) else {
            bail!(
                "No license text for {} ({})",
                package.title,
                package.license
            );
        };
        let body: Vec<_> = text.lines().filter(|line| !is_copyright(line)).collect();
        let owner = match package.authors.as_str() {
            "" => format!("the {} contributors", package.title),
            authors => authors.to_owned(),
        };
        notices.add(
            &package.title,
            &format!("Copyright (c) {owner}\n{}", body.join("\n")),
        );
    }
    let mit = by_license.get("MIT").context("Missing the MIT text")?;
    let mit: Vec<_> = mit.lines().filter(|line| !is_copyright(line)).collect();
    notices.add(
        "Rust standard library",
        &format!(
            "Copyright (c) The Rust Project Contributors\n{}",
            mit.join("\n")
        ),
    );
    notices.add("Microsoft Edge WebView2 loader", WEBVIEW2);
    let fonts = fs::read_to_string(root().join("popup/fonts/OFL-LICENSE.txt"))?;
    notices.add("IBM Plex Sans", &fonts.replace("\r\n", "\n"));
    notices.add(
        "Tux",
        "Tux by Larry Ewing, drawn from Simple Icons (CC0 1.0).",
    );

    fs::write(root().join(FILE), notices.render())?;
    println!("Wrote {FILE} for {} packages", packages.len());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    // Run `xtask notices` after changing dependencies.
    #[test]
    fn notices_match_the_locked_versions() -> Result<()> {
        let mut locked = HashSet::new();
        for lock in ["Cargo.lock", "popup/Cargo.lock"] {
            let lock = fs::read_to_string(root().join(lock))?.replace("\r\n", "\n");
            let quoted = |line: &str| line.split('"').nth(1).unwrap_or_default().to_owned();
            for package in lock.split("[[package]]").skip(1) {
                let mut lines = package.trim_start().lines();
                let name = quoted(lines.next().unwrap());
                locked.insert(format!("{name} {}", quoted(lines.next().unwrap())));
            }
        }
        let notices = fs::read_to_string(root().join(FILE))?;
        let listed: BTreeSet<_> = notices
            .lines()
            .flat_map(|line| line.trim_end().split(", "))
            .filter(|title| {
                title.split_once(' ').is_some_and(|(name, version)| {
                    name.chars()
                        .all(|c| c.is_ascii_alphanumeric() || "-_".contains(c))
                        && version.split('.').count() >= 3
                        && version.starts_with(|c: char| c.is_ascii_digit())
                        && !version.ends_with('.')
                        && !version.contains(' ')
                })
            })
            .collect();
        assert!(listed.len() > 500, "Only {} packages", listed.len());
        let old: Vec<_> = listed.iter().filter(|t| !locked.contains(**t)).collect();
        assert!(old.is_empty(), "Run `xtask notices`. Outdated: {old:?}");
        Ok(())
    }
}
