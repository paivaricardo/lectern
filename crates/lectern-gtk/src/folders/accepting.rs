// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! Which places take the article that is being dragged (`shell.md`,
//! "Folders"): while it moves, the folders that cannot take it are dimmed and
//! refuse the drop.
//!
//! This is the half that depends on where the article is, so it is this
//! screen's; the half that draws is the sidebar's. The list asks
//! [`accepting`] when a drag begins and hands the answer to the sidebar, which
//! dims what [`Accepting::refuses`] says and answers `drop-enter` with no
//! action for it; when the drag ends, both forget it.

use lectern_core::facade::row::MoveChoices;
use lectern_core::facade::FacadeError;

use crate::contract::{AppCore, Destination, FolderId, ItemId};

/// The places that take one article, as the core said when the drag began.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Accepting {
    /// Every folder there is, and whether this article may go in it.
    folders: Vec<(FolderId, bool)>,
}

impl Accepting {
    /// From the answer of `move_choices`.
    pub fn of(choices: &MoveChoices) -> Self {
        Self {
            folders: choices
                .folders
                .iter()
                .map(|choice| (choice.folder.id, choice.accepts))
                .collect(),
        }
    }

    /// Whether the drop is allowed on `to`. Inbox and the Archive take every
    /// article, and so does the place where it already is: dropping it there
    /// changes nothing and says nothing. A folder that the answer does not
    /// know (made since) is not offered until the next drag.
    pub fn takes(&self, to: Destination) -> bool {
        match to {
            Destination::Inbox | Destination::Archive => true,
            Destination::Folder(folder) => self
                .folders
                .iter()
                .any(|&(known, accepts)| known == folder && accepts),
        }
    }

    /// The opposite of [`takes`](Self::takes): what is dimmed and refuses.
    pub fn refuses(&self, to: Destination) -> bool {
        !self.takes(to)
    }
}

/// Asks the core where `item` may go. A drag that cannot know (the core does
/// not answer) dims nothing: the core refuses what it cannot take.
pub async fn accepting(core: AppCore, item: ItemId) -> Result<Accepting, FacadeError> {
    core.move_choices(item)
        .await
        .map(|choices| Accepting::of(&choices))
}

#[cfg(test)]
mod tests {
    use lectern_core::facade::row::FolderChoice;
    use lectern_core::library::types::{Folder, Residence};

    use super::*;

    fn folder(id: i64, accepts: bool) -> FolderChoice {
        FolderChoice {
            folder: Folder {
                id: FolderId(id),
                residence: if accepts {
                    Residence::Instapaper
                } else {
                    Residence::Local
                },
                remote_id: None,
                title: format!("Folder {id}"),
                position: id,
            },
            accepts,
        }
    }

    fn choices(folders: Vec<FolderChoice>) -> MoveChoices {
        MoveChoices {
            current: Destination::Inbox,
            folders,
        }
    }

    #[test]
    fn a_folder_that_cannot_take_the_article_refuses_and_the_others_accept() {
        let accepting = Accepting::of(&choices(vec![folder(1, true), folder(2, false)]));

        assert!(accepting.takes(Destination::Folder(FolderId(1))));
        assert!(accepting.refuses(Destination::Folder(FolderId(2))));
    }

    #[test]
    fn inbox_and_the_archive_take_every_article() {
        let accepting = Accepting::of(&choices(vec![folder(1, false)]));

        assert!(accepting.takes(Destination::Inbox));
        assert!(accepting.takes(Destination::Archive));
    }

    #[test]
    fn a_folder_that_the_answer_does_not_know_is_refused() {
        let accepting = Accepting::of(&choices(vec![folder(1, true)]));

        assert!(accepting.refuses(Destination::Folder(FolderId(99))));
    }

    mod with_a_library {
        use super::*;
        use crate::testing::fixture::{sample, Fixture};

        fn of(fixture: &Fixture, title: &str) -> Result<Accepting, FacadeError> {
            let item = fixture.row(title).item.id;
            fixture.run(accepting(fixture.core(), item))
        }

        #[test]
        fn an_article_on_instapaper_is_refused_by_the_folder_that_is_only_in_lectern() {
            let fixture = Fixture::with_library();
            let accepting = of(&fixture, sample::PLAIN).expect("the choices");

            assert!(accepting.refuses(Destination::Folder(fixture.folder(sample::KEPT_HERE).id)));
            assert!(accepting.takes(Destination::Folder(fixture.folder(sample::WORK).id)));
            assert!(accepting.takes(Destination::Inbox));
            assert!(accepting.takes(Destination::Archive));
        }

        #[test]
        fn an_article_only_in_lectern_is_taken_by_every_folder() {
            let fixture = Fixture::with_library();
            let accepting = of(&fixture, sample::DOCUMENT).expect("the choices");

            for title in [sample::WORK, sample::KEPT_HERE] {
                assert!(accepting.takes(Destination::Folder(fixture.folder(title).id)));
            }
        }

        #[test]
        fn the_folder_where_the_article_already_is_takes_it() {
            let fixture = Fixture::with_library();
            let accepting = of(&fixture, sample::IN_THE_WORK_FOLDER).expect("the choices");

            assert!(accepting.takes(Destination::Folder(fixture.folder(sample::WORK).id)));
        }

        #[test]
        fn an_article_that_is_gone_is_an_error_and_not_a_guess() {
            let fixture = Fixture::with_library();

            let answer = fixture.run(accepting(fixture.core(), ItemId(987_654)));

            assert!(answer.is_err());
        }
    }
}
