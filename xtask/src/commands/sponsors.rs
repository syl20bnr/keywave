//! Reads the public sponsors of the author from GitHub for the About page.
use crate::{root, run};
use anyhow::{Context, Result, ensure};
use image::{ImageFormat, imageops::FilterType};
use std::{fs, process::Command};

const PAGE: &str = "https://github.com/sponsors/syl20bnr";
const PICTURES: &str = "brand/sponsors";
const LIST: &str = "src/view/sponsors.rs";
/// Twice the size on screen.
const PIXELS: u32 = 96;

fn download(url: &str) -> Result<Vec<u8>> {
    let output = Command::new("curl")
        .args(["--fail", "--silent", "--show-error", "--location", url])
        .output()
        .context("Cannot run curl")?;
    ensure!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(output.stdout)
}

/// The login and picture of each current sponsor. GitHub leaves out private
/// ones.
fn parse(page: &str) -> Result<Vec<(&str, String)>> {
    let current = page
        .split_once("Current sponsors")
        .context("GitHub lists no current sponsors")?
        .1;
    let current = current
        .split_once("Past sponsors")
        .map_or(current, |(current, _)| current);
    let until = |text: &'_ str, end| text.find(end).unwrap_or(text.len());
    let sponsors = current.split("<a ").skip(1).filter_map(|link| {
        let (_, login) = link.split_once("href=\"/")?;
        let login = &login[..until(login, '"')];
        let (_, picture) = link.split_once("src=\"https://avatars.githubusercontent.com/")?;
        let picture = &picture[..until(picture, '?').min(until(picture, '"'))];
        let safe = |text: &str, extra| {
            !text.is_empty()
                && (text.chars()).all(|c: char| c.is_ascii_alphanumeric() || c == extra)
        };
        (safe(login, '-') && safe(picture, '/')).then(|| {
            let picture = format!("https://avatars.githubusercontent.com/{picture}?s={PIXELS}");
            (login, picture)
        })
    });
    let sponsors: Vec<_> = sponsors.collect();
    ensure!(!sponsors.is_empty(), "Cannot read the sponsors on {PAGE}");
    Ok(sponsors)
}

pub fn update() -> Result<()> {
    let page = String::from_utf8(download(PAGE)?)?;
    let mut pictures = vec![];
    for (login, url) in parse(&page)? {
        let picture = image::load_from_memory(&download(&url)?)?;
        pictures.push((
            login,
            picture.resize_to_fill(PIXELS, PIXELS, FilterType::Lanczos3),
        ));
    }
    // Keep the old ones until all the new ones are here.
    let folder = root().join(PICTURES);
    if folder.exists() {
        fs::remove_dir_all(&folder)?;
    }
    fs::create_dir_all(&folder)?;
    let mut list = String::from(
        "//! `xtask sponsors` writes this file.\n\n\
         /// The GitHub profile and picture of each sponsor.\n\
         pub(super) const SPONSORS: &[(&str, &[u8])] = &[\n",
    );
    for (login, picture) in &pictures {
        let picture = picture.to_rgb8();
        picture.save_with_format(folder.join(format!("{login}.png")), ImageFormat::Png)?;
        list += &format!(
            "(\"https://github.com/{login}\", include_bytes!(\"../../{PICTURES}/{login}.png\")),\n"
        );
    }
    fs::write(root().join(LIST), list + "];\n")?;
    run(Command::new("rustfmt").args(["--edition", "2024", LIST]))?;
    println!("Saved {} sponsors", pictures.len());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_current_sponsors_only() {
        let person = |login: &str, id: u8| {
            format!(
                r#"<a class="d-inline-block" href="/{login}"><img src="https://avatars.githubusercontent.com/u/{id}?s=60&amp;v=4" /></a>"#
            )
        };
        let page = format!(
            r#"{}Current sponsors <a href="/x">x</a>{}{}{}Past sponsors{}"#,
            person("author", 1),
            person("first-one", 2),
            person("../up", 3),
            person("second", 4),
            person("gone", 5)
        );
        let sponsors = parse(&page).unwrap();
        let logins: Vec<_> = sponsors.iter().map(|(login, _)| *login).collect();
        assert_eq!(logins, ["first-one", "second"]);
        assert!(sponsors[1].1.ends_with("/u/4?s=96"));
        assert!(parse("nobody").is_err());
    }
}
