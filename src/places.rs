//! Where the computers are relative to each other. The switch popup and the
//! shortcut follow it on every computer.
use crate::{Id, Layout, MOST_PLACES, Snapshot};

/// A column and a row.
type Cell = [i32; 2];

impl Snapshot {
    /// This computer and all trusted ones, each in a cell of its own. The
    /// columns and rows start at 0, and none of them is empty.
    pub fn places(&self) -> Vec<(Id, Cell)> {
        let mut places = self.cells();
        pack(&mut places);
        places
    }

    /// From left to right, and down each column.
    pub(crate) fn by_place(&self) -> Vec<Id> {
        let mut places = self.cells();
        places.sort_unstable_by_key(|(_, cell)| *cell);
        places.into_iter().map(|(id, _)| id).collect()
    }

    /// Move a computer to one `side` of another, or swap them in the middle.
    /// None if that changes nothing or the cell is taken.
    pub fn arranged(&self, id: Id, beside: Id, side: [i8; 2]) -> Option<Layout> {
        let mut places = self.cells();
        let find = |who| places.iter().position(|(id, _)| *id == who);
        let (moved, other) = (find(id)?, find(beside)?);
        if moved == other || side.iter().any(|step| step.abs() > 1) {
            return None;
        }
        // Other computers know some that this one doesn't.
        let mut unseen: Vec<_> = (self.layout.places.iter())
            .filter(|(id, _)| find(*id).is_none())
            .map(|(id, at)| (*id, at.map(i32::from)))
            .collect();
        if side == [0, 0] {
            let cell = places[moved].1;
            places[moved].1 = std::mem::replace(&mut places[other].1, cell);
        } else {
            let from = places[other].1;
            let cell = std::array::from_fn(|axis| {
                let lines = lines(&places, axis);
                let at = lines.binary_search(&from[axis]).unwrap() as i32 + i32::from(side[axis]);
                match usize::try_from(at) {
                    Ok(at) => lines.get(at).map_or(from[axis] + 1, |line| *line),
                    Err(_) => from[axis] - 1,
                }
            });
            if places.iter().any(|(_, taken)| *taken == cell) {
                return None;
            }
            places[moved].1 = cell;
        }
        // One that is out of sight makes room.
        places.truncate(MOST_PLACES);
        unseen.truncate(MOST_PLACES - places.len());
        for (id, cell) in unseen {
            let free = (0..).map(|step| [cell[0], cell[1] + step]);
            let taken = |cell: &Cell| places.iter().any(|(_, other)| other == cell);
            let cell = free.into_iter().find(|cell| !taken(cell)).unwrap();
            places.push((id, cell));
        }
        Some(self.changed(places, self.layout.margin))
    }

    /// Change the space between the tiles. None if that changes nothing.
    pub fn spaced(&self, margin: u8) -> Option<Layout> {
        if margin == self.layout.margin || margin > Layout::MOST_MARGIN {
            return None;
        }
        // Everyone else needs the places too.
        let mut places = self.cells();
        let unseen = (self.layout.places.iter())
            .filter(|(id, _)| !places.iter().any(|(who, _)| who == id))
            .map(|(id, at)| (*id, at.map(i32::from)))
            .collect::<Vec<_>>();
        places.extend(unseen);
        places.truncate(MOST_PLACES);
        Some(self.changed(places, margin))
    }

    fn changed(&self, mut places: Vec<(Id, Cell)>, margin: u8) -> Layout {
        pack(&mut places);
        let [a, b, c, d, e, f, g, h, ..] = self.local;
        Layout {
            version: (
                self.layout.version.0.saturating_add(1),
                u64::from_be_bytes([a, b, c, d, e, f, g, h]),
            ),
            places: (places.into_iter())
                .map(|(id, cell)| (id, cell.map(|line| line as i8)))
                .collect(),
            margin,
        }
    }

    /// The cells of the layout. New computers are on the right, in the same
    /// order everywhere.
    fn cells(&self) -> Vec<(Id, Cell)> {
        let mut known = vec![(self.preferences.name.to_lowercase(), self.local)];
        let trusted = self.peers.iter().filter(|peer| peer.trusted);
        known.extend(trusted.map(|peer| (peer.name.to_lowercase(), peer.id)));
        known.sort_unstable();
        let order = &self.preferences.controls.order;
        if self.layout.places.is_empty() && !order.is_empty() {
            // Someone sorted the shortcut before there was a layout.
            known.sort_by_key(|(_, id)| match order.iter().position(|who| who == id) {
                _ if *id == self.local => 0,
                Some(i) => i + 1,
                None => usize::MAX,
            });
        }
        let last = self.layout.places.iter().map(|(_, at)| *at).max();
        let [mut column, row] = last.map_or([-1, 0], |at| at.map(i32::from));
        let place = |(_, id): (String, Id)| {
            let cell = self.layout.place(id).map(|at| at.map(i32::from));
            let cell = cell.unwrap_or_else(|| {
                column += 1;
                [column, row]
            });
            (id, cell)
        };
        known.into_iter().map(place).collect()
    }
}

/// The columns or the rows that have a computer.
fn lines(places: &[(Id, Cell)], axis: usize) -> Vec<i32> {
    let mut lines: Vec<_> = places.iter().map(|(_, cell)| cell[axis]).collect();
    lines.sort_unstable();
    lines.dedup();
    lines
}

/// Close the gaps.
fn pack(places: &mut [(Id, Cell)]) {
    for axis in 0..2 {
        let lines = lines(places, axis);
        for (_, cell) in places.iter_mut() {
            cell[axis] = lines.binary_search(&cell[axis]).unwrap() as i32;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Computer, Preferences};

    const DESK: Id = [5; 32];
    const ORION: Id = [1; 32];
    const STUDIO: Id = [2; 32];
    const ZENITH: Id = [3; 32];

    fn snapshot(local: Id, layout: Layout) -> Snapshot {
        let all = [
            (DESK, "Desk"),
            (ORION, "Orion"),
            (STUDIO, "Studio"),
            (ZENITH, "Zenith"),
        ];
        let name = |id| all.iter().find(|(who, _)| *who == id).unwrap().1;
        Snapshot {
            local,
            target: local,
            preferences: Preferences::new(name(local).into()),
            announced_name: String::new(),
            peers: (all.iter().filter(|(id, _)| *id != local))
                .map(|(id, name)| Computer {
                    id: *id,
                    name: (*name).into(),
                    os: None,
                    trusted: true,
                    online: true,
                    ready: true,
                })
                .collect(),
            notice: None,
            layout,
            runtime: Default::default(),
        }
    }

    fn cell(state: &Snapshot, id: Id) -> Cell {
        let places = state.places();
        places.iter().find(|(who, _)| *who == id).unwrap().1
    }

    #[test]
    fn every_computer_shows_the_same_places_from_the_start() {
        for layout in [
            Layout::default(),
            Layout {
                version: (1, 1),
                places: vec![(STUDIO, [0, 0]), (DESK, [1, 1])],
                ..Layout::default()
            },
        ] {
            let mut first = snapshot(DESK, layout.clone()).places();
            first.sort_unstable();
            for local in [ORION, STUDIO, ZENITH] {
                let mut places = snapshot(local, layout.clone()).places();
                places.sort_unstable();
                assert_eq!(places, first);
            }
        }
        let mut state = snapshot(DESK, Layout::default());
        assert_eq!(state.by_place(), [DESK, ORION, STUDIO, ZENITH]);
        state.preferences.controls.order = vec![ZENITH, ORION];
        assert_eq!(state.by_place(), [DESK, ZENITH, ORION, STUDIO]);
    }

    #[test]
    fn a_computer_moves_to_every_free_side_of_another() {
        let state = snapshot(DESK, Layout::default());
        for (side, order) in [
            ([-1, 0], [ZENITH, DESK, ORION, STUDIO]),
            ([-1, 1], [ZENITH, DESK, ORION, STUDIO]),
            ([0, -1], [ZENITH, DESK, ORION, STUDIO]),
            ([0, 1], [DESK, ZENITH, ORION, STUDIO]),
            ([1, 1], [DESK, ORION, ZENITH, STUDIO]),
        ] {
            let layout = state.arranged(ZENITH, DESK, side).unwrap();
            assert_eq!(layout.version, (1, u64::from_be_bytes([5; 8])));
            let next = snapshot(DESK, layout);
            assert_eq!(next.by_place(), order, "{side:?}");
            let (desk, zenith) = (cell(&next, DESK), cell(&next, ZENITH));
            assert_eq!(
                [zenith[0] - desk[0], zenith[1] - desk[1]],
                side.map(i32::from)
            );
        }
        assert_eq!(state.arranged(ZENITH, DESK, [1, 0]), None, "taken");
        assert_eq!(
            state.arranged(ZENITH, STUDIO, [1, 0]),
            None,
            "already there"
        );
        assert_eq!(state.arranged(ZENITH, ZENITH, [0, 0]), None);
        assert_eq!(state.arranged(ZENITH, [9; 32], [0, 0]), None);
    }

    #[test]
    fn the_middle_swaps_two_computers() {
        let state = snapshot(DESK, Layout::default());
        let layout = state.arranged(ZENITH, DESK, [0, 0]).unwrap();
        let next = snapshot(STUDIO, layout);
        assert_eq!(next.by_place(), [ZENITH, ORION, STUDIO, DESK]);
    }

    #[test]
    fn computers_that_this_one_does_not_know_keep_a_place() {
        let far: Id = [9; 32];
        let layout = Layout {
            version: (7, 1),
            places: vec![
                (DESK, [0, 0]),
                (far, [1, 0]),
                (ORION, [2, 0]),
                (STUDIO, [3, 0]),
                (ZENITH, [4, 0]),
            ],
            ..Layout::default()
        };
        let state = snapshot(DESK, layout);
        // Nothing shows that it is there.
        assert_eq!(cell(&state, ORION), [1, 0]);
        let next = state.arranged(ZENITH, DESK, [1, 1]).unwrap();
        assert_eq!(next.version.0, 8);
        assert_eq!(next.place(far), Some([1, 0]));
        assert_eq!(next.place(ZENITH), Some([2, 1]), "below Orion, as shown");

        // Another margin moves nobody.
        let wide = state.spaced(60).unwrap();
        assert_eq!((wide.version.0, wide.margin), (8, 60));
        assert_eq!(wide.place(far), Some([1, 0]));
        assert_eq!(snapshot(DESK, wide.clone()).places(), state.places());
        assert_eq!(snapshot(DESK, wide).spaced(60), None);
        assert_eq!(state.spaced(200), None);
        let first = snapshot(DESK, Layout::default()).spaced(0).unwrap();
        assert_eq!(first.places.len(), 4, "the others get the places too");

        // It makes room at the edge.
        let mut state = state;
        state.layout.places[1].1 = [5, 0];
        let next = state.arranged(DESK, ZENITH, [1, 0]).unwrap();
        let (desk, far) = (next.place(DESK).unwrap(), next.place(far).unwrap());
        assert_ne!(desk, far);
        assert_eq!(snapshot(DESK, next).by_place().last(), Some(&DESK));
    }
}
