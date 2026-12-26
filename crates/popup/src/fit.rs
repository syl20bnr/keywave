//! Fits the names of all computers in their cards at one size, on two lines where
//! they need it.
use super::flight::Grid;

/// Height of a line as a share of the size of the text.
pub const LINE: f32 = 1.2;
/// Space between the edge of a card and its text.
pub const PADDING: f32 = 12.;
/// The logo is a watermark behind the text.
pub const LOGO: f32 = 58.;
/// How far an apple goes up, as a share of its height. Its leaf is so light that
/// it looks too low in the middle.
pub const APPLE: f32 = 0.08;
const WIDTH: f32 = Grid::CARD - 2. * PADDING;
/// Longest name that a computer can have. Others come from older versions.
const LIMIT: usize = 12;
const LARGEST: usize = 27;
/// A long word breaks rather than getting smaller than this.
const SMALLEST: usize = 23;
pub const LINES: u32 = 2;

/// Size of the text of all names, at a card width of `Grid::CARD`. A name that is
/// too long ends with dots instead of making the others small.
pub fn size<'a>(names: impl Iterator<Item = &'a str>) -> f32 {
    let names = names.filter(|name| name.chars().count() <= LIMIT);
    let size = |name: &str| {
        let fits = |size: usize, whole| {
            let lines = wrap(name, WIDTH / size as f32, whole);
            lines.is_some_and(|lines| lines.len() <= LINES as usize)
        };
        let sizes = || (SMALLEST..=LARGEST).rev();
        sizes()
            .find(|size| fits(*size, true))
            .or_else(|| sizes().find(|size| fits(*size, false)))
            .unwrap_or(SMALLEST)
    };
    names.map(size).min().unwrap_or(LARGEST) as f32
}

/// Width of a name that takes more than one line at a `size`. The others are as
/// wide as their text.
pub fn width(name: &str, size: f32) -> Option<f32> {
    let room = WIDTH / size;
    let lines = wrap(name, room, true).or_else(|| wrap(name, room, false))?;
    if lines.len() > LINES as usize {
        return Some(WIDTH);
    }
    let widest = lines.iter().copied().fold(0., f32::max);
    // One point more, so that rounding never breaks a word.
    (lines.len() > 1).then_some((widest * size + 1.).min(WIDTH))
}

/// Widths of the lines of a text in a `room`, both as shares of the size of the
/// text. None if a word has to break and `whole` forbids it.
fn wrap(text: &str, room: f32, whole: bool) -> Option<Vec<f32>> {
    let mut lines = vec![0.];
    let mut word = 0.;
    // Spaces at the end of a line take no room.
    let mut space = 0.;
    let mut place = |word: &mut f32, space: &mut f32| {
        let line = lines.last_mut().unwrap();
        if *line + *space + *word <= room {
            *line += *space + *word;
        } else {
            lines.push(*word);
        }
        (*word, *space) = (0., 0.);
    };
    for letter in text.trim().chars() {
        let width = width_of(letter);
        if letter == ' ' {
            place(&mut word, &mut space);
            space = width;
            continue;
        }
        if word + width > room {
            if whole {
                return None;
            }
            place(&mut word, &mut space);
        }
        word += width;
        if letter == '-' || wide(letter) {
            place(&mut word, &mut space);
        }
    }
    place(&mut word, &mut space);
    Some(lines)
}

/// Widths of the letters from the space to `~` in IBM Plex Sans Bold, in
/// thousandths of the size of the text.
const WIDTHS: [u16; 95] = [
    236, 320, 493, 632, 601, 974, 721, 268, 338, 338, 601, 600, 310, 403, 310, 460, 600, 600, 600,
    600, 600, 600, 600, 600, 600, 600, 330, 330, 600, 600, 600, 500, 903, 685, 667, 651, 697, 607,
    585, 719, 724, 432, 559, 696, 530, 819, 724, 714, 656, 714, 674, 624, 584, 694, 650, 973, 673,
    649, 607, 334, 460, 334, 600, 556, 600, 569, 608, 517, 608, 562, 361, 552, 596, 286, 286, 577,
    303, 894, 596, 564, 608, 608, 404, 504, 383, 596, 538, 841, 560, 534, 518, 372, 402, 372, 600,
];

/// Width of a bold text as a share of its size.
pub fn text_width(text: &str) -> f32 {
    text.chars().map(width_of).sum()
}

/// Width of a letter as a share of the size of the text.
fn width_of(letter: char) -> f32 {
    let known = (letter as usize)
        .checked_sub(32)
        .and_then(|i| WIDTHS.get(i));
    match known {
        Some(width) => f32::from(*width) / 1000.,
        _ if wide(letter) => 1.,
        _ if letter.is_uppercase() => 0.75,
        _ => 0.64,
    }
}

/// Letters of East Asia are wide, and lines break between them.
fn wide(letter: char) -> bool {
    letter >= '\u{1100}'
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(names: &[&str]) -> f32 {
        size(names.iter().copied())
    }

    #[test]
    fn all_names_keep_one_large_size() {
        for name in [
            "Windows 11",
            "M4 Pro",
            "DESKTOP-2LTD",
            "Workstation",
            "abcdefghijkl",
            "WWWWWWWWWWWW",
            "書書書書書書書書書書書書",
        ] {
            let size = of(&[name, "Orion"]);
            assert!(size >= SMALLEST as f32, "{name} {size}");
            let lines = wrap(name, WIDTH / size, false).unwrap();
            assert!(lines.len() <= 2, "{name} {lines:?}");
            assert!(lines.iter().all(|line| line * size <= WIDTH + 0.01));
        }
        assert_eq!(of(&["Windows 11", "M4 Pro"]), 27.);
        // An older version of Keywave allowed more letters.
        assert_eq!(of(&["The Living Room Computer", "M4 Pro"]), 27.);
        assert_eq!(of(&[]), 27.);
    }

    #[test]
    fn two_lines_are_as_wide_as_the_longer_one() {
        assert_eq!(width("Windows 11", 27.), None);
        let width = width("Windows Server", 27.).unwrap();
        assert!((width - 27. * 4.358 - 1.).abs() < 1., "{width}");
    }
}
