// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What the sidebar of To Read shows, as plain values: the groups, their rows
//! and what each row says. It knows no widget, so the rules of the sidebar
//! (zero is not shown, the tag on screen stays, the cloud is for an account)
//! are tested without a display; `sidebar.rs` turns the plan into widgets.

use gettextrs::gettext;
use lectern_core::facade::row::Sidebar;

use crate::actions::catalog::Id;
use crate::contract::{FolderId, View, INBOX};

/// How many tags the sidebar lists before "Show All Tags" (`shell.md`, "To
/// Read").
pub const TOP_TAGS: usize = 5;

/// What a row leads to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// A section of the list.
    View(View),
    /// "Show All Tags (N)": it opens the list of tags and is never the
    /// section on screen.
    ShowAll,
    /// "New Folder…", the only row of Folders while there is no folder: it is
    /// never the section on screen, and a click or Enter fires its action.
    NewFolder,
}

/// What kind of row it is, which decides its menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Inbox, Favorites, Archive: no menu.
    Section,
    /// A folder, and whether it lives only in Lectern.
    Folder {
        only_here: bool,
    },
    Tag,
    ShowAll,
    NewFolder,
}

/// A row of the sidebar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub target: Target,
    pub kind: Kind,
    /// Plain text, never markup: it is the name of a folder or a tag.
    pub title: String,
    /// `None` for "Show All Tags".
    pub icon: Option<&'static str>,
    /// Zero is not shown.
    pub count: u64,
    /// The crossed cloud: a folder that is only in Lectern, while an account
    /// is connected. Without an account everything is local and nothing is
    /// marked.
    pub cloud: bool,
}

/// A section of the sidebar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    pub title: Option<String>,
    /// The "+" of the title: New Folder…
    pub add: bool,
    pub rows: Vec<Row>,
}

/// What the sidebar of To Read shows now.
///
/// `view` is the section on screen: its tag stays in the list also when it is
/// not one of the most used, or when its last article has just left it
/// (`Sidebar::open_tag` came for it, and only for it). `all` says that `data`
/// has all the tags and not the five most used: the row at the end then closes
/// the rest again.
pub fn groups(data: &Sidebar, view: View, connected: bool, all: bool) -> Vec<Group> {
    let section = |view, title: String, icon, count| Row {
        target: Target::View(view),
        kind: Kind::Section,
        title,
        icon: Some(icon),
        count,
        cloud: false,
    };
    let mut groups = vec![Group {
        title: None,
        add: false,
        rows: vec![
            section(INBOX, gettext("Inbox"), "inbox-symbolic", data.inbox),
            section(
                View::Liked,
                gettext("Favorites"),
                "starred-symbolic",
                data.favorites,
            ),
            section(
                View::Archive,
                gettext("Archive"),
                "box-symbolic",
                data.archive,
            ),
        ],
    }];

    // `AdwSidebar` hides a section that has no row, with its title and its "+":
    // with no folder the section keeps its title by having one row, which makes
    // the first folder (it is the "+" of the title, so the title has no other),
    // and the first real folder takes its place.
    let new_folder = data.folders.is_empty().then(|| Row {
        target: Target::NewFolder,
        kind: Kind::NewFolder,
        title: Id::NewFolder.label(),
        icon: Some("list-add-symbolic"),
        count: 0,
        cloud: false,
    });
    groups.push(Group {
        title: Some(gettext("Folders")),
        add: !data.folders.is_empty(),
        rows: new_folder
            .into_iter()
            .chain(data.folders.iter().map(|entry| {
                let only_here =
                    entry.folder.residence == lectern_core::library::types::Residence::Local;
                Row {
                    target: Target::View(View::Folder(entry.folder.id)),
                    kind: Kind::Folder { only_here },
                    title: entry.folder.title.clone(),
                    icon: Some("folder-symbolic"),
                    count: entry.items,
                    cloud: only_here && connected,
                }
            }))
            .collect(),
    });

    let tag_row = |tag: &lectern_core::library::types::Tag, items: u64| Row {
        target: Target::View(View::Tag(tag.id)),
        kind: Kind::Tag,
        title: tag.name.clone(),
        icon: Some("tag-symbolic"),
        count: items,
        cloud: false,
    };
    let mut tags: Vec<Row> = data
        .tags
        .iter()
        .map(|count| tag_row(&count.tag, u64::from(count.items)))
        .collect();
    if let (View::Tag(open), Some(count)) = (view, &data.open_tag) {
        if count.tag.id == open && !data.tags.iter().any(|shown| shown.tag.id == open) {
            tags.push(tag_row(&count.tag, u64::from(count.items)));
        }
    }
    if data.tags_total > TOP_TAGS {
        tags.push(Row {
            target: Target::ShowAll,
            kind: Kind::ShowAll,
            title: if all {
                gettext("Show Fewer Tags")
            } else {
                gettext("Show All Tags ({})").replace("{}", &data.tags_total.to_string())
            },
            icon: None,
            count: 0,
            cloud: false,
        });
    }
    if !tags.is_empty() {
        groups.push(Group {
            title: Some(gettext("Tags")),
            add: false,
            rows: tags,
        });
    }
    groups
}

/// What the sidebar shows before the core has answered, or when it could not:
/// the three sections that every library has, with no counts, since none is
/// known.
pub fn fixed(view: View) -> Vec<Group> {
    let nothing = Sidebar {
        inbox: 0,
        favorites: 0,
        archive: 0,
        folders: Vec::new(),
        tags: Vec::new(),
        tags_total: 0,
        open_tag: None,
    };
    let mut groups = groups(&nothing, view, false, false);
    groups.truncate(1);
    groups
}

/// The name of `view` for the header of the list, if it exists: the three
/// sections always do; a folder or a tag only while the core still has it.
pub fn name_of(data: &Sidebar, view: View) -> Option<String> {
    match view {
        View::Inbox | View::Liked | View::Archive => Some(super::view_name(view)),
        View::Folder(id) => folder(data, id).map(|entry| entry.folder.title.clone()),
        View::Tag(id) => data
            .tags
            .iter()
            .chain(data.open_tag.iter())
            .find(|count| count.tag.id == id)
            .map(|count| count.tag.name.clone()),
    }
}

fn folder(data: &Sidebar, id: FolderId) -> Option<&lectern_core::facade::row::FolderEntry> {
    data.folders.iter().find(|entry| entry.folder.id == id)
}

/// The tag whose count the next question asks for: the one on screen, or the
/// one that is about to be.
pub fn open_tag(view: View) -> Option<crate::contract::TagId> {
    match view {
        View::Tag(tag) => Some(tag),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use lectern_core::facade::row::FolderEntry;
    use lectern_core::library::tags::TagCount;
    use lectern_core::library::types::{Folder, Residence, Tag};

    use crate::contract::TagId;

    use super::*;

    fn folder_entry(id: i64, title: &str, residence: Residence, items: u64) -> FolderEntry {
        FolderEntry {
            folder: Folder {
                id: FolderId(id),
                residence,
                remote_id: None,
                title: title.to_owned(),
                position: id,
            },
            items,
        }
    }

    fn tag_count(id: i64, name: &str, items: u32) -> TagCount {
        TagCount {
            tag: Tag {
                id: TagId(id),
                remote_id: None,
                name: name.to_owned(),
            },
            items,
        }
    }

    fn data() -> Sidebar {
        Sidebar {
            inbox: 12,
            favorites: 0,
            archive: 5,
            folders: vec![
                folder_entry(1, "Long Reads", Residence::Instapaper, 3),
                folder_entry(2, "Someday", Residence::Local, 0),
            ],
            tags: vec![tag_count(1, "history", 4), tag_count(2, "design", 2)],
            tags_total: 2,
            open_tag: None,
        }
    }

    fn rows(groups: &[Group]) -> Vec<(&str, u64)> {
        groups
            .iter()
            .flat_map(|group| &group.rows)
            .map(|row| (row.title.as_str(), row.count))
            .collect()
    }

    #[test]
    fn the_sections_folders_and_tags_come_in_that_order_with_their_counts() {
        let groups = groups(&data(), INBOX, true, false);

        assert_eq!(
            rows(&groups),
            [
                ("Inbox", 12),
                ("Favorites", 0),
                ("Archive", 5),
                ("Long Reads", 3),
                ("Someday", 0),
                ("history", 4),
                ("design", 2),
            ]
        );
        let titles: Vec<_> = groups.iter().map(|group| group.title.as_deref()).collect();
        assert_eq!(titles, [None, Some("Folders"), Some("Tags")]);
        assert!(groups[1].add, "Folders has its plus");
        assert!(!groups[0].add && !groups[2].add);
    }

    #[test]
    fn the_crossed_cloud_is_for_a_folder_only_in_lectern_and_only_with_an_account() {
        let with = groups(&data(), INBOX, true, false);
        let clouds: Vec<_> = with[1].rows.iter().map(|row| row.cloud).collect();
        assert_eq!(clouds, [false, true]);

        let without = groups(&data(), INBOX, false, false);
        assert!(without[1].rows.iter().all(|row| !row.cloud));
        // The kind still says what it is: the menu has Rename Folder… for it.
        assert_eq!(without[1].rows[1].kind, Kind::Folder { only_here: true });
    }

    #[test]
    fn show_all_tags_says_how_many_and_only_comes_when_there_are_more_than_five() {
        let mut data = data();
        assert!(groups(&data, INBOX, true, false)[2]
            .rows
            .iter()
            .all(|row| row.target != Target::ShowAll));

        // Five tags are all of them: nothing more to show. Six are not.
        data.tags_total = TOP_TAGS;
        assert!(groups(&data, INBOX, true, false)[2]
            .rows
            .iter()
            .all(|row| row.target != Target::ShowAll));
        data.tags_total = TOP_TAGS + 1;
        assert!(groups(&data, INBOX, true, false)[2]
            .rows
            .iter()
            .any(|row| row.target == Target::ShowAll));

        data.tags_total = 17;
        let groups = groups(&data, INBOX, true, false);
        let last = groups[2].rows.last().expect("a last row");
        assert_eq!(last.target, Target::ShowAll);
        assert_eq!(last.title, "Show All Tags (17)");
        assert_eq!(last.icon, None);
    }

    #[test]
    fn the_tag_on_screen_stays_in_the_list_with_its_count_even_with_none() {
        let mut data = data();
        data.tags_total = 40;
        data.open_tag = Some(tag_count(30, "obscure", 0));

        // Not on screen: it is not there.
        let other = groups(&data, INBOX, true, false);
        assert!(rows(&other).iter().all(|(title, _)| *title != "obscure"));

        // On screen: after the most used, before "Show All Tags".
        let open = groups(&data, View::Tag(TagId(30)), true, false);
        let tags: Vec<_> = open[2].rows.iter().map(|row| row.title.as_str()).collect();
        assert_eq!(tags, ["history", "design", "obscure", "Show All Tags (40)"]);

        // The answer of a question about another tag does not put it there.
        let stale = groups(&data, View::Tag(TagId(31)), true, false);
        assert!(rows(&stale).iter().all(|(title, _)| *title != "obscure"));
    }

    #[test]
    fn a_tag_that_is_among_the_most_used_is_not_listed_twice_when_it_is_open() {
        let mut data = data();
        data.open_tag = Some(tag_count(1, "history", 4));

        let groups = groups(&data, View::Tag(TagId(1)), true, false);

        let history = rows(&groups)
            .iter()
            .filter(|(title, _)| *title == "history")
            .count();
        assert_eq!(history, 1);
    }

    #[test]
    fn a_library_with_no_tag_has_no_tags_section_and_a_folders_one_with_a_row_to_make_a_folder() {
        let mut data = data();
        data.tags.clear();
        data.tags_total = 0;
        data.folders.clear();

        let groups = groups(&data, INBOX, true, false);

        let titles: Vec<_> = groups.iter().map(|group| group.title.as_deref()).collect();
        assert_eq!(titles, [None, Some("Folders")]);
        // The row is the "+" of the title, and stands for it.
        assert!(!groups[1].add);
        assert_eq!(rows(&groups[1..]), [("New Folder…", 0)]);
        assert_eq!(groups[1].rows[0].target, Target::NewFolder);

        // The first real folder takes its place, and the "+" comes back.
        data.folders = vec![folder_entry(1, "Work", Residence::Instapaper, 1)];
        let groups = super::groups(&data, INBOX, true, false);
        assert!(groups[1].add);
        assert!(groups[1]
            .rows
            .iter()
            .all(|row| row.target != Target::NewFolder));
    }

    #[test]
    fn a_name_exists_while_the_core_has_the_folder_or_the_tag() {
        let mut data = data();
        data.open_tag = Some(tag_count(30, "obscure", 0));

        assert_eq!(name_of(&data, View::Liked).as_deref(), Some("Favorites"));
        assert_eq!(
            name_of(&data, View::Folder(FolderId(2))).as_deref(),
            Some("Someday")
        );
        assert_eq!(name_of(&data, View::Folder(FolderId(9))), None);
        assert_eq!(
            name_of(&data, View::Tag(TagId(30))).as_deref(),
            Some("obscure")
        );
        assert_eq!(name_of(&data, View::Tag(TagId(31))), None);
    }
}
