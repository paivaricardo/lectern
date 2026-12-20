// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What a push writes when Instapaper answers, and what it does after a pull.

use super::{
    account, content, folders, found, guarded, is_renamed_again, items, local_tag, queue, refuse,
    remote, settle_failure, tags, Action, Answer, ApiError, Bookmark, BookmarkId, Connection,
    Destination, Details, FolderId, Item, ItemId, LibraryError, NewItem, Notice, Origin, Pass,
    Place, Progress, QueuedTag, Refusal, Request, Residence, Sending, Stored, TagId, Then,
    Timestamp, Transaction,
};

// --- The answers ------------------------------------------------------------

/// Writes what an answer says.
pub(super) fn settle(
    transaction: &mut Transaction<'_>,
    pass: &mut Pass,
    sending: Sending,
    answer: Result<Answer, ApiError>,
    now: Timestamp,
    notices: &mut Vec<Notice>,
) -> Result<Then, LibraryError> {
    match answer {
        Ok(answer) => settle_answer(transaction, pass, &sending, answer, notices),
        Err(error) => settle_failure(transaction, pass, sending, &error, now, notices),
    }
}

pub(super) fn settle_answer(
    transaction: &mut Transaction<'_>,
    pass: &mut Pass,
    sending: &Sending,
    answer: Answer,
    notices: &mut Vec<Notice>,
) -> Result<Then, LibraryError> {
    let Some(row) = queue::get(transaction, sending.row)? else {
        return undone_meanwhile(transaction, pass, sending, &answer);
    };
    let Some(action) = row.action else {
        return Ok(Then::GoOn);
    };
    if is_renamed_again(transaction, sending, &action)? {
        return Ok(Then::Again);
    }
    match (&sending.request, answer) {
        (Request::Save(_) | Request::Upload(_), Answer::Bookmark(bookmark)) => {
            return saved(transaction, pass, sending, &action, &bookmark, notices);
        }
        (Request::Progress(_, sent), Answer::Bookmark(bookmark)) => {
            // Instapaper keeps the newer one, and no later pull would say so.
            let theirs = bookmark.progress;
            if let Some(item) = row.item_id.filter(|_| theirs.timestamp > sent.timestamp) {
                items::set_progress(transaction, item, as_ours(theirs))?;
            }
        }
        (Request::Tags(..), Answer::BookmarkTags(answer)) => {
            leave(transaction, pass, sending)?;
            if let Some(item) = row.item_id {
                take_tags(transaction, item, &sending.named, &answer.tags)?;
            }
            return Ok(Then::GoOn);
        }
        (Request::CreateTag(_), Answer::Tag(theirs)) => {
            if let Action::CreateTag { tag } = &action {
                link_tag(transaction, tag.id, &theirs)?;
            }
        }
        (Request::CreateFolder(_), Answer::Folder(theirs)) => {
            if let Action::CreateFolder { folder } = &action {
                link_folder(transaction, *folder, theirs.id)?;
            }
        }
        (Request::FindTags { refused }, Answer::Tags(theirs)) => {
            let refused = *refused;
            return found_tags(
                transaction,
                pass,
                sending,
                &action,
                refused,
                &theirs,
                notices,
            );
        }
        (Request::FindFolder { refused }, Answer::Folders(theirs)) => {
            let refused = *refused;
            return found_folders(
                transaction,
                pass,
                sending,
                &action,
                refused,
                &theirs,
                notices,
            );
        }
        _ => {}
    }
    leave(transaction, pass, sending)?;
    Ok(Then::GoOn)
}

/// The progress that Instapaper has, as the library keeps it: a percentage
/// outside 0 to 1 is not believed.
pub(super) fn as_ours(theirs: remote::Progress) -> Progress {
    Progress {
        percentage: theirs.percentage.clamp(0.0, 1.0),
        timestamp: theirs.timestamp,
    }
}

/// The rows that a request sent leave the queue, but for those that left it
/// meanwhile: one that took the place of another is still to be sent.
pub(super) fn leave(
    transaction: &Transaction<'_>,
    pass: &mut Pass,
    sending: &Sending,
) -> Result<(), LibraryError> {
    for row in sending.rows() {
        if queue::remove(transaction, row)? {
            pass.sent += 1;
        }
    }
    Ok(())
}

/// The answer to a row that is gone. Only the id of a new folder is of use: the
/// folder was deleted while its creation was on its way, and the delete waits
/// for it. And the other rows that went along did arrive.
pub(super) fn undone_meanwhile(
    transaction: &Transaction<'_>,
    pass: &mut Pass,
    sending: &Sending,
    answer: &Answer,
) -> Result<Then, LibraryError> {
    if let (Request::CreateFolder(title), Answer::Folder(theirs)) = (&sending.request, answer) {
        for row in queue::named(transaction, "delete_folder")? {
            if let Some(Action::DeleteFolder {
                folder,
                title: deleted,
                remote_id: None,
            }) = row.action
            {
                if deleted == *title {
                    let action = Action::DeleteFolder {
                        folder,
                        title: deleted,
                        remote_id: Some(theirs.id),
                    };
                    queue::rewrite(transaction, row.id, &action)?;
                }
            }
        }
    }
    if matches!(sending.request, Request::Tags(..)) {
        leave(transaction, pass, sending)?;
    }
    Ok(Then::GoOn)
}

/// The save of an item was answered with its bookmark.
pub(super) fn saved(
    transaction: &mut Transaction<'_>,
    pass: &mut Pass,
    sending: &Sending,
    action: &Action,
    bookmark: &Bookmark,
    notices: &mut Vec<Notice>,
) -> Result<Then, LibraryError> {
    let Some(item) = action.item() else {
        return Ok(Then::GoOn);
    };
    let kept = match items::set_on_instapaper(transaction, item, Some(bookmark.id)) {
        Ok(()) => {
            // Its text could not be had here, but Instapaper was not asked.
            content::unmark_unavailable(transaction, item)?;
            item
        }
        Err(LibraryError::Duplicate) => {
            let Some(kept) = items::find_by_remote_id(transaction, bookmark.id)? else {
                return Err(LibraryError::Duplicate);
            };
            // The save is later than any move of the other one.
            for row in queue::of_item(transaction, kept.id)? {
                if row.id < sending.row && matches!(row.action, Some(Action::Move { .. })) {
                    queue::remove(transaction, row.id)?;
                }
            }
            if sending.sent_at.is_some() && kept.id > item {
                // A pull brought it after the save first left.
                adopt(transaction, item, &kept, notices)?;
                item
            } else {
                join(transaction, item, kept.id, notices)?;
                kept.id
            }
        }
        Err(LibraryError::NotFound) => {
            leave(transaction, pass, sending)?;
            deleted_meanwhile(transaction, item, bookmark.id, false)?;
            return Ok(Then::GoOn);
        }
        Err(error) => return Err(error),
    };
    leave(transaction, pass, sending)?;
    drop_deletes_of_another(transaction, kept, bookmark.id)?;
    queue::set_bookmark(transaction, kept, bookmark.id)?;
    pass.named |= take_details(transaction, kept, bookmark)?;
    take_tags(transaction, kept, &sending.named, &bookmark.tags)?;
    Ok(Then::GoOn)
}

/// Gives an item what its bookmark says of the article, where the item has
/// nothing: an address that was just saved has no title, and the pull that
/// would bring it may be half an hour away, as the push that sent the save
/// asks for none. Returns whether there was anything to give.
fn take_details(
    transaction: &Transaction<'_>,
    item: ItemId,
    bookmark: &Bookmark,
) -> Result<bool, LibraryError> {
    let here = items::get(transaction, item)?;
    let missing = |here: Option<&String>, theirs: Option<&String>| {
        theirs
            .filter(|theirs| here.is_none() && !theirs.trim().is_empty())
            .cloned()
    };
    let details = Details {
        title: missing(here.title.as_ref(), bookmark.title.as_ref()),
        author: missing(here.author.as_ref(), bookmark.author.as_ref()),
        description: missing(here.description.as_ref(), bookmark.description.as_ref()),
        image_url: missing(here.image_url.as_ref(), bookmark.image.as_ref()),
        published_at: bookmark.pubtime.filter(|_| here.published_at.is_none()),
    };
    let any = details != Details::default();
    if any {
        items::set_details(transaction, item, &details)?;
    }
    Ok(any)
}

/// The article `item`, which is alive, has the bookmark: a delete of that
/// bookmark that belongs to another article, whenever it was queued, is not
/// sent. It would delete what the user has. The pull puts back what Instapaper
/// has.
pub(super) fn drop_deletes_of_another(
    transaction: &Transaction<'_>,
    item: ItemId,
    bookmark: BookmarkId,
) -> Result<(), LibraryError> {
    let mut dropped = false;
    for row in queue::named(transaction, "delete")? {
        if let Some(Action::Delete { item: deleted, .. }) = row.action {
            if deleted != item && row.remote_id == Some(bookmark) {
                queue::remove(transaction, row.id)?;
                dropped = true;
            }
        }
    }
    if dropped {
        account::request_complete_pull(transaction)?;
    }
    Ok(())
}

/// The item of a save that arrived is gone, and its delete waits for the id of
/// the bookmark.
///
/// A push never deletes an article of the library: if one has the bookmark, as
/// when a pull brought it under another address, the delete leaves the queue
/// and that article stays, though the user deleted another copy of it. The one
/// exception is the pull's own: `unseen` says that the article that has the
/// bookmark was brought by the pull that is ending, from the very address that
/// the user had deleted, so nobody has seen it.
pub(super) fn deleted_meanwhile(
    transaction: &Transaction<'_>,
    item: ItemId,
    bookmark: BookmarkId,
    unseen: bool,
) -> Result<(), LibraryError> {
    if let Some(other) = items::find_by_remote_id(transaction, bookmark)? {
        // The ids only grow: an older article was here before the save, which
        // did not make the bookmark. One that the user saved is wanted.
        if !unseen || other.id < item || other.origin != Origin::Instapaper {
            for row in queue::of_gone(transaction, item)? {
                queue::remove(transaction, row.id)?;
            }
            return account::request_complete_pull(transaction);
        }
        for row in queue::of_item(transaction, other.id)? {
            queue::remove(transaction, row.id)?;
        }
        items::delete(transaction, other.id)?;
    }
    queue::set_bookmark(transaction, item, bookmark)
}

/// Gives an item the bookmark that its own save made, and that a pull brought
/// as another item. The first one stays, with its id: the user knows it, it may
/// be open, and an undo may want it. What the bookmark is comes from the other.
pub(super) fn adopt(
    transaction: &Transaction<'_>,
    item: ItemId,
    brought: &Item,
    notices: &mut Vec<Notice>,
) -> Result<(), LibraryError> {
    let their_tags = tags::of_item(transaction, brought.id)?;
    transaction.execute(
        "UPDATE outbox SET item_id = ?2 WHERE item_id = ?1",
        [brought.id, item],
    )?;
    queue::relabel(transaction, brought.id, item)?;
    items::delete(transaction, brought.id)?;
    items::set_on_instapaper(transaction, item, brought.remote_id)?;
    content::unmark_unavailable(transaction, item)?;
    items::upsert(
        transaction,
        &NewItem {
            origin: brought.origin,
            residence: brought.residence,
            remote_id: brought.remote_id,
            url: brought.url.clone(),
            title: brought.title.clone(),
            author: brought.author.clone(),
            description: brought.description.clone(),
            image_url: brought.image_url.clone(),
            folder_id: brought.folder_id,
            archived: brought.archived,
            liked: brought.liked,
            progress: brought.progress,
            saved_at: brought.saved_at,
            published_at: brought.published_at,
        },
    )?;
    for tag in their_tags {
        tags::add_to_item(transaction, item, tag.id)?;
    }
    queue::join_again(transaction, item)?;
    apply_queue(transaction, item)?;
    // The screen that shows the one that the pull brought follows the first.
    notices.push(Notice::Merged {
        gone: brought.id,
        kept: item,
    });
    Ok(())
}

/// Makes the item `gone` one with `kept`, which has the bookmark, in the
/// library and in the queue.
pub(super) fn join(
    transaction: &mut Transaction<'_>,
    gone: ItemId,
    kept: ItemId,
    notices: &mut Vec<Notice>,
) -> Result<(), LibraryError> {
    items::merge(transaction, gone, kept)?;
    queue::relabel(transaction, gone, kept)?;
    queue::join_again(transaction, kept)?;
    apply_queue(transaction, kept)?;
    notices.push(Notice::Merged { gone, kept });
    Ok(())
}

/// Does again to an item what the queue still has for it: a merge, or taking
/// the bookmark's fields, may have undone it here. Not the progress, which the
/// later time keeps in both, nor a tag put on, which both only add.
pub(super) fn apply_queue(transaction: &Transaction<'_>, item: ItemId) -> Result<(), LibraryError> {
    for row in queue::of_item(transaction, item)? {
        let Some(action) = row.action else {
            continue;
        };
        match action {
            Action::Move { to, .. } => {
                let place = match to {
                    Destination::Folder(folder) => folder_place(transaction, folder)?,
                    to => to.place(),
                };
                items::set_place(transaction, item, place)?;
            }
            Action::Like { liked, .. } => items::set_liked(transaction, item, liked)?,
            Action::RemoveTag { tag, .. } => {
                if let Some(tag) = local_tag(transaction, &tag)? {
                    tags::remove_from_item(transaction, item, tag.id)?;
                }
            }
            _ => {}
        }
    }
    Ok(())
}

/// A folder for an article that lives on Instapaper, or To Read when it is gone
/// or only in Lectern.
pub(in crate::sync::outbox) fn folder_place(
    connection: &Connection,
    folder: FolderId,
) -> Result<Place, LibraryError> {
    let folder = found(folders::get(connection, folder))?
        .filter(|folder| folder.residence == Residence::Instapaper);
    Ok(Place {
        archived: false,
        folder_id: folder.map(|folder| folder.id),
    })
}

/// Gives an item the tags that Instapaper says its bookmark has, unless one of
/// its tags is still in the queue; and the tags that went by name, their ids.
pub(super) fn take_tags(
    transaction: &Transaction<'_>,
    item: ItemId,
    named: &[(TagId, String)],
    theirs: &[remote::Tag],
) -> Result<(), LibraryError> {
    for (tag, name) in named {
        if let Some(theirs) = theirs.iter().find(|theirs| same_name(&theirs.name, name)) {
            link_tag(transaction, *tag, theirs)?;
        }
    }
    let waits = queue::of_item(transaction, item)?.iter().any(|row| {
        matches!(
            row.action,
            Some(Action::AddTag { .. } | Action::RemoveTag { .. })
        )
    });
    if !waits {
        let tags = tags::mirror_bookmark(transaction, theirs)?;
        tags::set_for_item(transaction, item, &tags)?;
    }
    Ok(())
}

/// The names of tags and of folders, as the library compares them.
pub(in crate::sync::outbox) fn same_name(one: &str, other: &str) -> bool {
    one.trim().eq_ignore_ascii_case(other.trim())
}

/// Gives a tag the id it has on Instapaper. If another one has that id, they
/// are one tag, and the next pull joins them.
pub(super) fn link_tag(
    transaction: &Transaction<'_>,
    tag: TagId,
    theirs: &remote::Tag,
) -> Result<(), LibraryError> {
    let Some(known) = found(tags::get(transaction, tag))? else {
        return Ok(());
    };
    if known.remote_id.is_none() {
        match tags::set_remote_id(transaction, tag, theirs.id) {
            Ok(()) | Err(LibraryError::Duplicate) => {}
            Err(error) => return Err(error),
        }
        if known.name == theirs.name {
            forget_renames(transaction, tag)?;
        }
    }
    Ok(())
}

/// Removes the renames of a tag: a newer one takes their place, or Instapaper
/// already has the name.
pub(super) fn forget_renames(connection: &Connection, tag: TagId) -> Result<(), LibraryError> {
    for row in queue::named(connection, "rename_tag")? {
        if matches!(&row.action, Some(Action::RenameTag { tag: queued }) if queued.id == tag) {
            queue::remove(connection, row.id)?;
        }
    }
    Ok(())
}

/// Gives a folder the id it has on Instapaper. If another one has that id, they
/// are one folder: its articles go there, in the library and in the queue.
pub(super) fn link_folder(
    transaction: &Transaction<'_>,
    folder: FolderId,
    remote_id: remote::FolderId,
) -> Result<(), LibraryError> {
    match folders::link(transaction, folder, remote_id) {
        Ok(()) => Ok(()),
        Err(LibraryError::Duplicate) => {
            let Some(kept) = folders::by_remote_id(transaction, remote_id)? else {
                return Err(LibraryError::Duplicate);
            };
            transaction.execute(
                "UPDATE items SET folder_id = ?2 WHERE folder_id = ?1",
                [folder, kept.id],
            )?;
            for row in queue::named(transaction, "move")? {
                if let Some(Action::Move { item, to }) = row.action {
                    if to == Destination::Folder(folder) {
                        let to = Destination::Folder(kept.id);
                        queue::rewrite(transaction, row.id, &Action::Move { item, to })?;
                    }
                }
            }
            folders::delete(transaction, folder)?;
            Ok(())
        }
        Err(error) => Err(error),
    }
}

/// The list of the tags tells what became of a row that no answer tells.
pub(super) fn found_tags(
    transaction: &mut Transaction<'_>,
    pass: &mut Pass,
    sending: &Sending,
    action: &Action,
    refused: bool,
    theirs: &[remote::Tag],
    notices: &mut Vec<Notice>,
) -> Result<Then, LibraryError> {
    let by_name = |name: &str| theirs.iter().find(|theirs| same_name(&theirs.name, name));
    match action {
        Action::CreateTag { tag } => {
            if let Some(theirs) = by_name(&tag.name) {
                link_tag(transaction, tag.id, theirs)?;
                leave(transaction, pass, sending)?;
            } else if refused {
                refuse(transaction, sending, Refusal::NotAccepted, notices)?;
            } else {
                queue::set_sent(transaction, sending.row, None)?;
                return Ok(Then::Again);
            }
        }
        Action::RenameTag { tag } => {
            let known = local_tag(transaction, tag)?;
            let there = known.as_ref().and_then(|known| {
                theirs
                    .iter()
                    .find(|theirs| Some(theirs.id) == known.remote_id)
            });
            match (known.as_ref(), there) {
                (Some(known), Some(there)) if there.name == known.name => {
                    leave(transaction, pass, sending)?;
                }
                (Some(_), Some(_)) => {
                    refuse(transaction, sending, Refusal::NotAccepted, notices)?;
                }
                _ => refuse(transaction, sending, Refusal::Gone, notices)?,
            }
        }
        Action::RemoveTag { item, tag } if !refused => {
            if let Some(theirs) = by_name(&tag.name) {
                let tag = QueuedTag {
                    remote_id: Some(theirs.id),
                    ..tag.clone()
                };
                let action = Action::RemoveTag { item: *item, tag };
                queue::rewrite(transaction, sending.row, &action)?;
                return Ok(Then::Again);
            }
            // Instapaper has no such tag, so the bookmark has it not.
            queue::remove(transaction, sending.row)?;
            account::request_complete_pull(transaction)?;
        }
        _ => {
            // Which of the ids does the account not have?
            let mut missing = false;
            for id in sending.rows() {
                let Some(row) = queue::get(transaction, id)? else {
                    continue;
                };
                if let Some(Action::AddTag { tag, .. } | Action::RemoveTag { tag, .. }) = row.action
                {
                    let id = local_tag(transaction, &tag)?
                        .and_then(|known| known.remote_id)
                        .or(tag.remote_id);
                    if let Some(id) = id.filter(|id| !theirs.iter().any(|tag| tag.id == *id)) {
                        missing |= pass.gone_tags.insert(id);
                    }
                }
            }
            if missing {
                return Ok(Then::Again);
            }
            refuse(transaction, sending, Refusal::Gone, notices)?;
        }
    }
    Ok(Then::GoOn)
}

/// The same with the list of the folders.
pub(super) fn found_folders(
    transaction: &mut Transaction<'_>,
    pass: &mut Pass,
    sending: &Sending,
    action: &Action,
    refused: bool,
    theirs: &[remote::Folder],
    notices: &mut Vec<Notice>,
) -> Result<Then, LibraryError> {
    let by_title = |title: &str| theirs.iter().find(|theirs| same_name(&theirs.title, title));
    match action {
        Action::CreateFolder { folder } => {
            let Some(known) = found(folders::get(transaction, *folder))? else {
                return Ok(Then::GoOn);
            };
            if let Some(theirs) = by_title(&known.title) {
                link_folder(transaction, *folder, theirs.id)?;
                leave(transaction, pass, sending)?;
                // A folder that the library lost, and the user made again, has
                // articles there that only a complete pull puts back in it.
                if theirs.count > 0 {
                    account::request_complete_pull(transaction)?;
                }
            } else if refused {
                refuse(transaction, sending, Refusal::NotAccepted, notices)?;
            } else {
                queue::set_sent(transaction, sending.row, None)?;
                return Ok(Then::Again);
            }
        }
        Action::DeleteFolder {
            folder,
            title,
            remote_id: None,
        } => {
            // No article of ours ever went into it, since nobody knew its id:
            // one that has some is of another app.
            if let Some(theirs) = by_title(title).filter(|theirs| theirs.count == 0) {
                let action = Action::DeleteFolder {
                    folder: *folder,
                    title: title.clone(),
                    remote_id: Some(theirs.id),
                };
                queue::rewrite(transaction, sending.row, &action)?;
                return Ok(Then::Again);
            }
            queue::remove(transaction, sending.row)?;
            account::request_complete_pull(transaction)?;
        }
        _ => {}
    }
    Ok(Then::GoOn)
}

// --- After a pull -----------------------------------------------------------

/// Joins the articles that wait for their save with the bookmarks of the same
/// URL that a pull brought. The transaction that ends a whole pull calls it, or
/// such an article would be twice in To Read until the save goes; [`push`] does
/// it too.
///
/// - A save that left and was never answered made the bookmark, so it is done.
///   The article keeps its id. It is where the pull put it, as that is newer
///   than the save, unless the user moved it since.
/// - A save that never left is of a page that another app saved meanwhile. The
///   article is where the user saved it, and a move says so to Instapaper,
///   instead of the save. It becomes one with the item that the pull brought
///   ([`Notice::Merged`]), so that an undo of the save does not delete it.
pub fn after_pull(transaction: &mut Transaction<'_>) -> Result<Vec<Notice>, LibraryError> {
    meet_bookmarks(transaction, true)
}

/// [`after_pull`]; `fresh` says that it is the pull that ends, and so the
/// articles that it brought have not been seen.
pub(super) fn meet_bookmarks(
    transaction: &mut Transaction<'_>,
    fresh: bool,
) -> Result<Vec<Notice>, LibraryError> {
    let mut notices = Vec::new();
    for row in queue::named(transaction, "save")? {
        // One that the library refuses stays as it is, for the push.
        guarded(transaction, &mut notices, |transaction, notices| {
            meet_bookmark(transaction, &row, fresh, notices)
        })?;
    }
    Ok(notices)
}

/// Joins the article of one save with its bookmark, if a pull brought it.
pub(super) fn meet_bookmark(
    transaction: &mut Transaction<'_>,
    row: &Stored,
    unseen: bool,
    notices: &mut Vec<Notice>,
) -> Result<(), LibraryError> {
    let Some(Action::Save { item, url, .. }) = &row.action else {
        return Ok(());
    };
    let item = *item;
    let waiting = found(items::get(transaction, item))?;
    let url = waiting
        .as_ref()
        .and_then(|item| item.url.as_ref())
        .or(url.as_ref());
    let Some(url) = url else {
        return Ok(());
    };
    let Some(brought) = items::find_by_url(transaction, url)? else {
        return Ok(());
    };
    let Some(bookmark) = brought.remote_id.filter(|_| brought.id != item) else {
        return Ok(());
    };
    queue::remove(transaction, row.id)?;
    let Some(waiting) = waiting else {
        return deleted_meanwhile(transaction, item, bookmark, unseen);
    };
    if row.sent_at.is_some() {
        adopt(transaction, item, &brought, notices)?;
        return queue::set_bookmark(transaction, item, bookmark);
    }
    let to = Destination::of(Place::from(&waiting));
    let action = Action::Move { item, to };
    let created = Timestamp::from_second(row.created_at);
    let created = created.map_err(|_| LibraryError::InvalidData)?;
    // An older move of the item goes in the join below.
    queue::add(transaction, &action, Some((item, None)), created, None)?;
    account::request_complete_pull(transaction)?;
    // The merge gives the rows the bookmark's id.
    join(transaction, item, brought.id, notices)
}
