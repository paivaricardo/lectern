// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! Move Up and Move Down (DEC-063): where a folder goes in the order, and
//! whether it can go there. No GTK: the screen asks and shows the answer.
//!
//! The core takes the whole order (`reorder_folders`), so the screen reads the
//! order as it is now and puts one folder past its neighbor. A folder at an end
//! cannot go further: its item in the menu is insensitive, and the action does
//! nothing if it comes all the same (a key, an old menu).

use crate::contract::FolderId;

/// Which way a folder moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Towards the top of the list.
    Up,
    /// Towards the end of the list.
    Down,
}

/// What a folder can do in the order it is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Room {
    pub up: bool,
    pub down: bool,
}

/// What `folder` can do in `order`. A folder that is not there can do nothing.
pub fn room(order: &[FolderId], folder: FolderId) -> Room {
    match order.iter().position(|&other| other == folder) {
        Some(at) => Room {
            up: at > 0,
            down: at + 1 < order.len(),
        },
        None => Room {
            up: false,
            down: false,
        },
    }
}

/// The order after `folder` moved one place, or `None` when it cannot (at the
/// end that way, or not in the list).
pub fn moved(order: &[FolderId], folder: FolderId, step: Step) -> Option<Vec<FolderId>> {
    let at = order.iter().position(|&other| other == folder)?;
    let to = match step {
        Step::Up => at.checked_sub(1)?,
        Step::Down => (at + 1 < order.len()).then_some(at + 1)?,
    };
    let mut next = order.to_vec();
    next.swap(at, to);
    Some(next)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(numbers: &[i64]) -> Vec<FolderId> {
        numbers.iter().copied().map(FolderId).collect()
    }

    #[test]
    fn up_puts_a_folder_before_its_neighbor_and_leaves_the_rest() {
        assert_eq!(
            moved(&ids(&[1, 2, 3, 4]), FolderId(3), Step::Up),
            Some(ids(&[1, 3, 2, 4]))
        );
    }

    #[test]
    fn down_puts_a_folder_after_its_neighbor_and_leaves_the_rest() {
        assert_eq!(
            moved(&ids(&[1, 2, 3, 4]), FolderId(2), Step::Down),
            Some(ids(&[1, 3, 2, 4]))
        );
    }

    #[test]
    fn the_first_folder_cannot_go_up_and_the_last_cannot_go_down() {
        let order = ids(&[1, 2, 3]);
        assert_eq!(moved(&order, FolderId(1), Step::Up), None);
        assert_eq!(moved(&order, FolderId(3), Step::Down), None);
        assert!(moved(&order, FolderId(1), Step::Down).is_some());
        assert!(moved(&order, FolderId(3), Step::Up).is_some());
    }

    #[test]
    fn a_folder_that_is_not_in_the_list_does_not_move() {
        let order = ids(&[1, 2]);
        assert_eq!(moved(&order, FolderId(9), Step::Up), None);
        assert_eq!(moved(&order, FolderId(9), Step::Down), None);
        assert_eq!(
            room(&order, FolderId(9)),
            Room {
                up: false,
                down: false
            }
        );
    }

    #[test]
    fn the_room_of_a_folder_is_what_the_menu_shows_sensitive() {
        let order = ids(&[1, 2, 3]);
        assert_eq!(
            room(&order, FolderId(1)),
            Room {
                up: false,
                down: true
            }
        );
        assert_eq!(
            room(&order, FolderId(2)),
            Room {
                up: true,
                down: true
            }
        );
        assert_eq!(
            room(&order, FolderId(3)),
            Room {
                up: true,
                down: false
            }
        );
    }

    #[test]
    fn a_single_folder_has_no_room_either_way() {
        let order = ids(&[7]);
        assert_eq!(
            room(&order, FolderId(7)),
            Room {
                up: false,
                down: false
            }
        );
        assert_eq!(moved(&order, FolderId(7), Step::Up), None);
        assert_eq!(moved(&order, FolderId(7), Step::Down), None);
    }
}
