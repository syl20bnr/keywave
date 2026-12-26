//! Where the computers are relative to each other. All of them keep the same
//! places, and the latest change wins.
use super::Id;
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};

/// Most computers with a place.
pub const MOST_PLACES: usize = 32;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Layout {
    /// Counts the changes. The second number belongs to the computer that made
    /// the last one, so that all choose the same of two simultaneous changes.
    pub version: (u64, u64),
    /// Columns to the right and rows down. No two computers share a cell.
    pub places: Vec<(Id, [i8; 2])>,
    /// Points between two tiles of the switch popup.
    #[serde(default = "usual_margin")]
    pub margin: u8,
}

fn usual_margin() -> u8 {
    28
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            version: (0, 0),
            places: vec![],
            margin: usual_margin(),
        }
    }
}

/// One place. Together they are larger than a record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Part {
    version: (u64, u64),
    /// How many parts follow this one.
    left: u8,
    id: String,
    at: [i8; 2],
    #[serde(default = "usual_margin")]
    margin: u8,
}

impl Layout {
    pub const MOST_MARGIN: u8 = 80;

    pub fn newer_than(&self, other: &Self) -> bool {
        self.version > other.version
    }

    pub fn place(&self, id: Id) -> Option<[i8; 2]> {
        let mut places = self.places.iter();
        places.find(|(who, _)| *who == id).map(|(_, at)| *at)
    }

    fn valid(&self) -> bool {
        let mut rest = self.places.as_slice();
        while let Some(((id, at), others)) = rest.split_first() {
            if others.iter().any(|(who, cell)| who == id || cell == at) {
                return false;
            }
            rest = others;
        }
        !self.places.is_empty() && self.places.len() <= MOST_PLACES
    }

    /// Nothing for a layout that nobody changed yet.
    pub(super) fn parts(&self) -> Vec<Part> {
        if !self.valid() {
            return vec![];
        }
        let places = self.places.iter().enumerate();
        places
            .map(|(i, (id, at))| Part {
                version: self.version,
                left: (self.places.len() - 1 - i) as u8,
                id: URL_SAFE_NO_PAD.encode(id),
                at: *at,
                margin: self.margin,
            })
            .collect()
    }

    /// Add a part to the layout that arrives. Returns it once it is complete.
    pub(super) fn collect(arriving: &mut Option<Self>, part: Part) -> Option<Self> {
        let mut id = [0; 32];
        if URL_SAFE_NO_PAD.decode_slice(&part.id, &mut id) != Ok(32) {
            *arriving = None;
            return None;
        }
        // A newer layout can follow before the last part of another one.
        let started = arriving
            .take()
            .filter(|layout| layout.version == part.version);
        let mut layout = started.unwrap_or(Self {
            version: part.version,
            places: vec![],
            margin: part.margin.min(Self::MOST_MARGIN),
        });
        layout.places.push((id, part.at));
        if part.left > 0 && layout.places.len() < MOST_PLACES {
            *arriving = Some(layout);
            return None;
        }
        (part.left == 0 && layout.valid()).then_some(layout)
    }
}
