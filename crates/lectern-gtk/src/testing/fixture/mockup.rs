// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The library of the approved mockup (`design/mockups/shell.html`): the same
//! twenty-five articles, four folders and seventeen tags, so that a picture of
//! the window can be put beside the approved one and differ only where the app
//! differs. Made up, like everything in the mockup.
//!
//! What cannot be the same: the source of a row is the domain of the address
//! (the library keeps no site name), and its tile color comes from a hash of
//! that domain, not from the color that the mockup chose by hand.

#![allow(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    reason = "a table of the mockup's articles, written as the mockup wrote it"
)]

use jiff::civil::date;
use jiff::{SignedDuration, Timestamp};
use lectern_core::library::types::{Content, ContentSource, Progress};

use super::{
    content, folders, items, row_of, tags, BookmarkId, Filled, Library, LibraryError, NewItem,
    Origin, Residence,
};

/// When an article was saved, as the mockup writes it.
#[derive(Clone, Copy)]
enum Day {
    /// This many minutes ago: "Today".
    Minutes(i64),
    /// A day ago: "Yesterday".
    Yesterday(i64),
    /// A day of this year (or of the last one, if it has not come yet).
    On(i8, i8),
}

/// Where an article is kept.
#[derive(Clone, Copy, PartialEq)]
enum Place {
    Inbox,
    Archive,
    Folder(&'static str),
}

struct Article {
    title: &'static str,
    /// The domain that the address of the article has.
    site: &'static str,
    author: &'static str,
    minutes: u32,
    progress: f64,
    tags: &'static [&'static str],
    fav: bool,
    day: Day,
    art: Option<&'static str>,
    dek: &'static str,
    body: &'static [&'static str],
    place: Place,
    /// Only in Lectern.
    local: bool,
    /// The text was never downloaded.
    pending: bool,
}

/// The first article, which the pictures open: the same essay as the mockup.
pub const OPEN: &str = "In Praise of the Reading Stand";

pub const LONG_READS: &str = "Long Reads";
pub const PROGRAMMING: &str = "Programming";
pub const COOKING: &str = "Cooking";
/// The folder that was made in Lectern.
pub const SOMEDAY: &str = "Someday";

const STAND: &[&str] = &[
    "Every reading room I have loved had one piece of furniture in common. It was not the chair, nor the lamp, but the stand: a slanted board at the height of the chest, with a lip at the bottom to stop the book from sliding away. You stood at it, or pulled a stool close, and the text came up to meet you.",
    "Monks copied manuscripts at desks like these, and preachers read from them in cold stone halls. Later the same shape turned up in libraries, where heavy atlases and dictionaries rested open for anyone who passed. The stand did one thing well. It held the page still, so that the reader could stop holding it.",
    "## Holding still",
    "That small mercy matters more than it seems. A book in the hands asks for constant, tiny negotiations: a thumb to keep the page down, a wrist that tires, an elbow that looks for a table. None of it is hard, yet all of it competes with the sentence you are trying to follow. Take the work of holding away and something opens up. The eyes slow down. The mind follows.",
    "> A good reading stand is a kind of silence you can put in a room.",
    "Screens have made us forget the lesson. We read on devices built for everything at once, where the page is never quite still: a banner slides in, a counter ticks, a sidebar offers ten other things to read. The text is there, but so is the room around it, and the room is loud.",
    "The answer is not to throw the screen away. It is to ask the screen to behave like good furniture. Hold the text still. Get out of the way. Make the type large enough and the line short enough that the eye does not have to hunt for the next sentence. Keep your notes close to the passage that prompted them, the way a ledge under the book rest once kept a pencil within reach.",
    "None of this is new. Typesetters knew it, librarians knew it, carpenters knew it. A comfortable page is a set of old, patient decisions about margins, measure and light. When they are made well, nobody notices them, and that is the point. The reader notices only the reading.",
];

const fn article(
    title: &'static str,
    site: &'static str,
    author: &'static str,
    minutes: u32,
    progress: f64,
    tags: &'static [&'static str],
    day: Day,
    art: Option<&'static str>,
    dek: &'static str,
    body: &'static [&'static str],
) -> Article {
    Article {
        title,
        site,
        author,
        minutes,
        progress,
        tags,
        fav: false,
        day,
        art,
        dek,
        body,
        place: Place::Inbox,
        local: false,
        pending: false,
    }
}

impl Article {
    const fn liked(mut self) -> Self {
        self.fav = true;
        self
    }

    const fn in_folder(mut self, folder: &'static str) -> Self {
        self.place = Place::Folder(folder);
        self
    }

    const fn archived(mut self) -> Self {
        self.place = Place::Archive;
        self
    }

    const fn only_here(mut self) -> Self {
        self.local = true;
        self
    }

    const fn not_downloaded(mut self) -> Self {
        self.pending = true;
        self
    }
}

const FIELD: &str = "fieldnotes.example";
const LOWTECH: &str = "lowtechreview.example";
const KERNEL: &str = "kernelnotes.example";
const SLOW: &str = "slowlens.example";
const TRAIL: &str = "trailandledger.example";
const BENCH: &str = "workbenchweekly.example";
const CRUMB: &str = "crumbjournal.example";
const SPECIMEN: &str = "specimen.example";
const PANEL: &str = "panelandpixel.example";
const LONGEAR: &str = "thelongear.example";

#[rustfmt::skip]
const ARTICLES: [Article; 25] = [
    article(OPEN, FIELD, "Ines Carvalho", 4, 0.0, &["design", "history"], Day::Minutes(2), Some("stand"),
        "Long before screens, readers built furniture to hold a text still. What the humble lectern teaches about attention.", STAND),
    article("The Small Web Is Having a Moment", LOWTECH, "Tomás Reyes", 9, 0.45, &["web", "culture"], Day::Minutes(30), Some("web"),
        "Personal sites, webrings and hand-made newsletters are back, and their readers stay longer.",
        &[
            "A few years ago a personal website felt like a museum piece. Today a growing crowd of writers is leaving the big platforms for pages they own.",
            "The appeal is not nostalgia. A page you host yourself has no feed to climb, no counter to watch and no algorithm to please. It can be slow, odd and small, and nobody will ask it to be anything else. Readers notice, and they stay.",
            "## Small on purpose",
            "Webrings, link pages and hand-made newsletters are the new old way to find things. You follow a person, not a topic, and the next recommendation comes from someone who has read the same pages you have. It is a slower kind of discovery, and it rewards patience on both sides.",
            "Nothing here needs a company to keep it alive. A folder of files, a modest server and an afternoon of care are enough, and the result can last for decades. That, more than any feature, is what makes the small web feel like a place and not a product.",
        ]).liked(),
    article("What Compilers Taught Me About Patience", KERNEL, "Priya Raman", 15, 0.8, &["programming", "rust"], Day::Yesterday(0), Some("code"),
        "Error messages used to feel like scolding. Then I started reading them as a conversation.",
        &["The first time the borrow checker refused my code, I took it personally."]),
    article("A Field Guide to Winter Light", SLOW, "Henrik Lund", 6, 1.0, &["photography"], Day::Yesterday(1), Some("winter"),
        "Short days, a low sun and long shadows: how to photograph the season instead of fighting it.",
        &["In December the sun never climbs very high, and that is a gift."]).liked(),
    article("Why Paper Maps Still Win in the Mountains", TRAIL, "Mira Okafor", 11, 0.0, &["outdoors"], Day::On(12, 8), None,
        "Batteries die in the cold. Contour lines do not.",
        &["A phone is a wonderful map until the temperature drops below freezing."]),
    article("Maintenance Is a Feature", BENCH, "Jonah Whitfield", 8, 0.15, &["programming", "software"], Day::On(12, 8), Some("bricks"),
        "The most valuable work on a mature project rarely makes the release notes.",
        &["Nobody writes a launch post about a dependency upgrade."]),
    article("Sourdough at Altitude: Notes from a Mountain Kitchen", CRUMB, "Lucía Ferrer", 7, 0.0, &["cooking"], Day::On(12, 7), Some("bread"),
        "At two thousand meters, bread rises faster and dries out sooner. A baker’s notes on adjusting.",
        &["The first loaves I baked after moving up the mountain collapsed in the oven."]),
    article("How Typefaces Get Their Names", SPECIMEN, "Ada Lindqvist", 10, 0.2, &["typography", "design", "history"], Day::On(12, 6), Some("type"),
        "From founders and cities to inside jokes, the stories behind the words on the font menu.",
        &["Some typefaces are named after the people who cut them."]).liked(),
    article("Notes on a Quiet Desktop", PANEL, "Kenji Moriyama", 5, 0.0, &["linux", "gnome"], Day::On(12, 5), Some("desktop"),
        "Turning off badges, sounds and counters for a month changed how I work.",
        &["The experiment was simple: for thirty days, nothing on my screen was allowed to ask for my attention."]).only_here(),
    article("The Forgotten Science of Margins", SPECIMEN, "Ada Lindqvist", 13, 0.0, &["typography"], Day::On(12, 4), None,
        "Why the white space around a page was once worked out with compasses, and what we lost.",
        &["Medieval scribes and early printers did not guess their margins."]),
    article("Learning to Read Rivers", FIELD, "Ines Carvalho", 14, 0.6, &["science", "outdoors"], Day::On(12, 2), Some("river"),
        "Every bend, riffle and eddy tells you how the water moves beneath the surface.",
        &["A river writes its own handwriting on the surface."]),
    article("Ten Thousand Hours of Listening", LONGEAR, "Samuel Okoro", 9, 0.0, &["music"], Day::On(11, 30), Some("sound"),
        "What a piano tuner hears that the rest of us miss.",
        &["To most of us a piano is in tune or it is not."]),
    article("The Lighthouse Keeper’s Library", FIELD, "Ines Carvalho", 22, 0.3, &[], Day::On(11, 29), Some("lamp"),
        "A box of books went from one light to the next, and came back with notes in the margins.",
        &["The box was made of oak, with brass corners, and it held about forty books."]).in_folder(LONG_READS),
    article("The Joy of Unfinished Notebooks", FIELD, "Ines Carvalho", 7, 1.0, &["writing"], Day::On(11, 28), None,
        "A shelf of half-filled notebooks is not a failure. It is a record of attention.",
        &["I used to feel guilty about every notebook I abandoned halfway."]).archived(),
    article("Reading Other People’s Code", BENCH, "Jonah Whitfield", 12, 0.0, &[], Day::On(11, 27), None,
        "Start from a question, not from the first file.",
        &["Nobody reads a city by walking every street in order."]).in_folder(PROGRAMMING),
    article("One Pot, Five Winters", CRUMB, "Lucía Ferrer", 9, 0.0, &[], Day::On(11, 26), Some("jar"),
        "The same bean stew, five years in a row, with what changed each time.",
        &["The first winter I followed the recipe. The second, I followed the pot."]).in_folder(COOKING),
    article("A Short History of the Index", SPECIMEN, "Ada Lindqvist", 11, 1.0, &["history", "books"], Day::On(11, 25), Some("paper"),
        "The humble list at the back of a book changed how people read.",
        &["Before the index, a book had to be read from the start. After it, a reader could walk straight to the page that mattered, and come back later for the rest."]).liked().archived(),
    article("The Bug That Only Came on Tuesdays", KERNEL, "Priya Raman", 16, 0.5, &[], Day::On(11, 24), Some("code"),
        "A weekly backup, a slow disk and a timeout that looked generous.",
        &["For a month the report was the same: it fails on Tuesdays."]).in_folder(PROGRAMMING),
    article("How a Valley Learned to Share Its Water", LOWTECH, "Tomás Reyes", 31, 0.0, &[], Day::On(11, 23), None,
        "No pumps and no meters: a channel, a clock and nine centuries of neighbors.",
        &["On Thursdays the water belongs to the upper fields."]).in_folder(LONG_READS),
    article("Fermentation for the Impatient", CRUMB, "Lucía Ferrer", 6, 1.0, &["cooking"], Day::On(11, 21), Some("jar"),
        "Quick pickles, three-day krauts and other gateways to slow food.",
        &["Not every ferment needs months."]).archived(),
    article("A Parser in an Afternoon", BENCH, "Jonah Whitfield", 14, 0.0, &[], Day::On(11, 20), None,
        "Small enough to finish, and large enough to learn from.",
        &["Pick a format you already know by heart."]).in_folder(PROGRAMMING),
    article("Rust Without the Fear", KERNEL, "Priya Raman", 18, 1.0, &["programming", "rust"], Day::On(11, 19), None,
        "A gentle path through ownership, for people who bounced off it once.",
        &["Ownership is easier to learn as a habit than as a rule."]).liked().archived(),
    article("Forty Years of the Same Walk", TRAIL, "Mira Okafor", 26, 0.0, &[], Day::On(11, 18), None,
        "What changes on a path when the walker is the one thing that comes back.",
        &["I first walked it because it was the only path I knew."]).in_folder(LONG_READS),
    article("The Pantry, Read Aloud", CRUMB, "Lucía Ferrer", 5, 0.0, &[], Day::On(11, 17), None,
        "Say what is on each shelf, and dinner plans itself.",
        &["Start at the top shelf and say the names."]).in_folder(COOKING),
    article("Walking the Old Post Roads", TRAIL, "Mira Okafor", 10, 1.0, &["outdoors", "history"], Day::On(11, 12), None,
        "The routes that once carried letters now carry walkers.",
        &["The old post roads were laid out for horses that had to arrive before nightfall."]).archived().not_downloaded(),
];

/// The address of the lead image of an article: what the thumbnails ask for.
pub fn image_address(art: &str) -> String {
    format!("https://images.example/{art}.png")
}

/// The names of the lead images, to answer for.
pub fn arts() -> impl Iterator<Item = &'static str> {
    ARTICLES.iter().filter_map(|article| article.art)
}

fn saved_at(day: Day, now: Timestamp) -> Timestamp {
    match day {
        Day::Minutes(minutes) => now - SignedDuration::from_mins(minutes),
        Day::Yesterday(hours) => now - SignedDuration::from_hours(24 + hours),
        Day::On(month, day) => {
            let utc = jiff::tz::TimeZone::UTC;
            let year = utc.to_datetime(now).year();
            let at = |year| {
                utc.to_timestamp(date(year, month, day).at(12, 0, 0, 0))
                    .expect("a day")
            };
            let this_year = at(year);
            if this_year > now {
                at(year - 1)
            } else {
                this_year
            }
        }
    }
}

fn markdown_of(article: &Article) -> String {
    article.body.join("\n\n")
}

pub(super) async fn fill(library: &Library) -> Result<Filled, LibraryError> {
    let now = Timestamp::now();
    let (folder_list, tag_list) = library
        .call(|connection| {
            let mut folder_list = Vec::new();
            for (name, residence) in [
                (LONG_READS, Residence::Instapaper),
                (PROGRAMMING, Residence::Instapaper),
                (COOKING, Residence::Instapaper),
                (SOMEDAY, Residence::Local),
            ] {
                folder_list.push(folders::create(connection, name, residence)?);
            }
            let mut tag_list = Vec::new();
            for article in &ARTICLES {
                for name in article.tags {
                    if !tag_list
                        .iter()
                        .any(|tag: &lectern_core::library::types::Tag| tag.name == *name)
                    {
                        let id = tags::create(connection, name)?;
                        tag_list.push(tags::get(connection, id)?);
                    }
                }
            }
            Ok((folder_list, tag_list))
        })
        .await?;

    let mut rows = Vec::new();
    // Oldest first, so that the ids follow the dates, as a real library's do.
    for (index, article) in ARTICLES.iter().enumerate().rev() {
        let number = i64::try_from(index).expect("a small number") + 1;
        let saved = saved_at(article.day, now);
        let folder = match article.place {
            Place::Folder(name) => folder_list
                .iter()
                .find(|folder| folder.title == name)
                .map(|folder| folder.id),
            _ => None,
        };
        let tag_ids: Vec<_> = article
            .tags
            .iter()
            .map(|name| {
                tag_list
                    .iter()
                    .find(|tag| tag.name == *name)
                    .expect("a tag")
                    .id
            })
            .collect();
        let id = library
            .call(move |connection| {
                let (residence, origin) = if article.local {
                    (Residence::Local, Origin::Url)
                } else {
                    (Residence::Instapaper, Origin::Instapaper)
                };
                let mut new = NewItem::new(origin, residence, saved);
                new.remote_id = (!article.local).then_some(BookmarkId(1_000 + number));
                new.url = Some(format!("https://{}/{number}", article.site));
                new.title = Some(article.title.to_owned());
                new.author = Some(article.author.to_owned());
                new.description = Some(article.dek.to_owned());
                new.image_url = article.art.map(image_address);
                let (id, _) = items::upsert(connection, &new)?;
                items::set_liked(connection, id, article.fav)?;
                if article.place == Place::Archive {
                    items::set_archived(connection, id, true)?;
                }
                if folder.is_some() {
                    items::set_folder(connection, id, folder)?;
                }
                for tag in tag_ids {
                    tags::add_to_item(connection, id, tag)?;
                }
                if !article.pending {
                    content::store(
                        connection,
                        id,
                        &Content {
                            plain_text: article.body.join("\n\n"),
                            markdown: markdown_of(article),
                            words: Some(article.minutes * 238),
                            paywalled: false,
                            direction: None,
                            language: Some("en".to_owned()),
                            images: Vec::new(),
                            source: ContentSource::Instapaper,
                            fetched_at: saved,
                        },
                    )?;
                }
                if article.progress > 0.0 {
                    items::set_progress(
                        connection,
                        id,
                        Progress {
                            percentage: article.progress,
                            timestamp: saved,
                        },
                    )?;
                    items::set_seen(connection, id, article.progress)?;
                }
                Ok(id)
            })
            .await?;
        rows.push(row_of(library, id).await?);
    }
    // `rows` is newest first: the last one made is the first of the list.
    rows.reverse();
    Ok((rows, folder_list, tag_list))
}
