// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What a cycle found that the user should know, or that a screen follows:
//! the notices of the outbox and of the pull, as the screens need them.
//!
//! They are the sync engine's [`outbox::Notice`] and [`outbox::Refusal`] in
//! the interface's own types: the engine's are being corrected, and its
//! [`Action`](crate::sync::outbox::Action) carries what a screen has no use
//! for. No notice has a sentence: the screen has one for each, and chooses
//! whether to say it in a toast, in Preferences or not at all.

use crate::library::types::{FolderId, ItemId, TagId};
use crate::sync::outbox::{self, Action};

/// Why Instapaper did not take a change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Reason {
    /// Instapaper does not accept it.
    NotAccepted,
    /// What it is about is no longer on Instapaper.
    Gone,
    /// An upload needs a Premium account.
    NeedsPremium,
    /// Only plain text and Markdown files can be uploaded.
    UnsupportedFile,
    /// The file is larger than `limit` bytes.
    FileTooLarge { limit: u64 },
    /// It failed ten times, while the rest went through.
    Failing,
}

impl From<outbox::Refusal> for Reason {
    fn from(refusal: outbox::Refusal) -> Self {
        match refusal {
            outbox::Refusal::NotAccepted => Self::NotAccepted,
            outbox::Refusal::Gone => Self::Gone,
            outbox::Refusal::NeedsPremium => Self::NeedsPremium,
            outbox::Refusal::UnsupportedFile => Self::UnsupportedFile,
            outbox::Refusal::FileTooLarge { limit } => Self::FileTooLarge { limit },
            outbox::Refusal::Failing => Self::Failing,
        }
    }
}

/// What a refused change was.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Change {
    Save,
    Upload,
    Move,
    Like,
    Progress,
    AddTag,
    RemoveTag,
    Delete,
    CreateTag,
    RenameTag,
    CreateFolder,
    DeleteFolder,
    ReorderFolders,
}

impl Change {
    /// What the action is, and the article it is about, if it is about one.
    pub fn of(action: &Action) -> (Self, Option<ItemId>) {
        match action {
            Action::Save { item, .. } => (Self::Save, Some(*item)),
            Action::Upload { item, .. } => (Self::Upload, Some(*item)),
            Action::Move { item, .. } => (Self::Move, Some(*item)),
            Action::Like { item, .. } => (Self::Like, Some(*item)),
            Action::Progress { item, .. } => (Self::Progress, Some(*item)),
            Action::AddTag { item, .. } => (Self::AddTag, Some(*item)),
            Action::RemoveTag { item, .. } => (Self::RemoveTag, Some(*item)),
            Action::Delete { item, .. } => (Self::Delete, Some(*item)),
            Action::CreateTag { .. } => (Self::CreateTag, None),
            Action::RenameTag { .. } => (Self::RenameTag, None),
            Action::CreateFolder { .. } => (Self::CreateFolder, None),
            Action::DeleteFolder { .. } => (Self::DeleteFolder, None),
            Action::ReorderFolders {} => (Self::ReorderFolders, None),
        }
    }
}

/// Something that the user should know, or that the screens follow. Each one
/// comes in [`Event::Notice`](super::Event) when the cycle finds it, once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Notice {
    /// Two articles were the same bookmark: `gone` is now `kept`. A screen
    /// that shows `gone` moves to `kept`.
    Merged { gone: ItemId, kept: ItemId },
    /// Instapaper did not take the article, which is now only in Lectern.
    /// Turning the switch off and on again asks whether to send it once more
    /// (the question of the articles that live only in Lectern).
    OnlyHere { item: ItemId, reason: Reason },
    /// The same for a folder. Its articles on Instapaper left it.
    FolderOnlyHere { folder: FolderId },
    /// The same for a tag.
    TagOnlyHere { tag: TagId },
    /// Instapaper did not take another change; the next pull puts back what it
    /// has, and the screen reloads.
    Refused {
        change: Change,
        item: Option<ItemId>,
        reason: Reason,
    },
    /// A change that waited could not be read, as it is damaged or of another
    /// version of Lectern, and was not sent: Lectern no longer knows what it
    /// was. The next pull puts back what Instapaper has, and the screen reloads.
    Unreadable,
}

impl From<outbox::Notice> for Notice {
    fn from(notice: outbox::Notice) -> Self {
        match notice {
            outbox::Notice::Merged { gone, kept } => Self::Merged { gone, kept },
            outbox::Notice::OnlyHere { item, reason } => Self::OnlyHere {
                item,
                reason: reason.into(),
            },
            outbox::Notice::FolderOnlyHere { folder } => Self::FolderOnlyHere { folder },
            outbox::Notice::TagOnlyHere { tag } => Self::TagOnlyHere { tag },
            outbox::Notice::Refused { action, reason } => {
                let (change, item) = Change::of(&action);
                Self::Refused {
                    change,
                    item,
                    reason: reason.into(),
                }
            }
            outbox::Notice::Unreadable { .. } => Self::Unreadable,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_refusal_keeps_its_cause() {
        let pairs = [
            (outbox::Refusal::NotAccepted, Reason::NotAccepted),
            (outbox::Refusal::Gone, Reason::Gone),
            (outbox::Refusal::NeedsPremium, Reason::NeedsPremium),
            (outbox::Refusal::UnsupportedFile, Reason::UnsupportedFile),
            (
                outbox::Refusal::FileTooLarge { limit: 5 },
                Reason::FileTooLarge { limit: 5 },
            ),
            (outbox::Refusal::Failing, Reason::Failing),
        ];
        for (refusal, reason) in pairs {
            assert_eq!(Reason::from(refusal), reason);
        }
    }

    #[test]
    fn a_notice_arrives_with_the_ids_the_screens_know() {
        let item = ItemId(4);
        let cases = [
            (
                outbox::Notice::Unreadable {
                    action: "fold".to_owned(),
                },
                Notice::Unreadable,
            ),
            (
                outbox::Notice::Merged {
                    gone: ItemId(1),
                    kept: ItemId(2),
                },
                Notice::Merged {
                    gone: ItemId(1),
                    kept: ItemId(2),
                },
            ),
            (
                outbox::Notice::OnlyHere {
                    item,
                    reason: outbox::Refusal::NeedsPremium,
                },
                Notice::OnlyHere {
                    item,
                    reason: Reason::NeedsPremium,
                },
            ),
            (
                outbox::Notice::FolderOnlyHere {
                    folder: FolderId(3),
                },
                Notice::FolderOnlyHere {
                    folder: FolderId(3),
                },
            ),
            (
                outbox::Notice::TagOnlyHere { tag: TagId(9) },
                Notice::TagOnlyHere { tag: TagId(9) },
            ),
            (
                outbox::Notice::Refused {
                    action: Action::Like { item, liked: true },
                    reason: outbox::Refusal::Gone,
                },
                Notice::Refused {
                    change: Change::Like,
                    item: Some(item),
                    reason: Reason::Gone,
                },
            ),
            (
                outbox::Notice::Refused {
                    action: Action::ReorderFolders {},
                    reason: outbox::Refusal::Failing,
                },
                Notice::Refused {
                    change: Change::ReorderFolders,
                    item: None,
                    reason: Reason::Failing,
                },
            ),
        ];
        for (engine, interface) in cases {
            assert_eq!(Notice::from(engine), interface);
        }
    }
}
