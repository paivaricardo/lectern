// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The fake's own tests: the rules the sync engine's tests rely on.

use std::error::Error;

use super::account::{count, START};
use super::*;
use crate::instapaper::bookmarks::UPLOAD_LIMIT;
use crate::instapaper::types::{ArticleContent, Section, TagIdRef, TagName, TagRef, UserId};
use crate::instapaper::InstapaperApi;
use crate::net::RequestFailure;

type TestResult = Result<(), Box<dyn Error>>;

const URL: &str = "https://example.com/article";
const OTHER_TOKEN: &str = "fake-other-token";

/// `seconds` after the clock of a new fake.
fn at(seconds: i64) -> Result<Timestamp, jiff::Error> {
    Timestamp::from_second(START + seconds)
}

/// The `Date` of the answer that lists the folders.
async fn date(fake: &FakeInstapaper) -> Result<Option<Timestamp>, ApiError> {
    fake.list_folders_timed().await.map(|(_, date)| date)
}

fn list(section: Section) -> ListRequest {
    ListRequest {
        section,
        limit: 500,
        offset: 0,
    }
}

fn sync(since: Timestamp, limit: u16, offset: u64) -> SyncRequest {
    SyncRequest {
        since,
        limit,
        offset,
    }
}

fn save(url: &str) -> SaveRequest {
    SaveRequest {
        url: Some(url.to_owned()),
        ..SaveRequest::default()
    }
}

fn upload(file_name: &str, bytes: &[u8]) -> UploadRequest {
    UploadRequest {
        file_name: file_name.to_owned(),
        bytes: bytes.to_vec(),
        folder_id: None,
        archived: None,
        tags: Vec::new(),
    }
}

fn highlight(text: &str) -> HighlightRequest {
    HighlightRequest {
        text: text.to_owned(),
        note: None,
        position: None,
    }
}

fn ids(bookmarks: &[Bookmark]) -> Vec<BookmarkId> {
    bookmarks.iter().map(|bookmark| bookmark.id).collect()
}

fn names(tags: &[Tag]) -> Vec<&str> {
    tags.iter().map(|tag| tag.name.as_str()).collect()
}

fn is_bad_request<T>(result: &Result<T, ApiError>) -> bool {
    matches!(result, Err(ApiError::BadRequest { .. }))
}

fn make_premium(fake: &FakeInstapaper) {
    fake.set_user(User {
        premium: true,
        ..fake.user()
    });
}

/// Builds a client as the account and the facade do: through a
/// connector, generic over it.
fn connect<C>(connector: &C, token: &str) -> Result<C::Api, ApiError>
where
    C: ApiConnector,
    C::Api: InstapaperApi,
{
    connector.connect(Secret::new(token))
}

/// Reads the sync pages from `since` as the reference says: the offset
/// runs over the bookmarks and the deleted ids, and a page with fewer
/// than `limit` entries is the last.
async fn pull(
    fake: &FakeInstapaper,
    since: Timestamp,
    limit: u16,
) -> Result<Vec<SyncPage>, Box<dyn Error>> {
    let mut pages = Vec::new();
    let mut offset = 0;
    // Bounded, so a broken fake fails the test instead of hanging it.
    while pages.len() < 100 {
        let page = fake.sync_bookmarks(&sync(since, limit, offset)).await?;
        let size = page.bookmarks.len() + page.deleted_ids.len();
        offset += u64::try_from(size)?;
        pages.push(page);
        if size < usize::from(limit) {
            break;
        }
    }
    Ok(pages)
}

/// The time now, which the clock then leaves behind: a `since` for what the
/// test changes next.
fn mark(fake: &FakeInstapaper) -> Timestamp {
    let now = fake.now();
    fake.advance(Duration::from_secs(60));
    now
}

/// Sends one of the calls that change a bookmark.
async fn send(fake: &FakeInstapaper, call: &Call) -> Result<(), ApiError> {
    match call {
        Call::SaveBookmark(request) => fake.save_bookmark(request).await.map(drop),
        Call::UpdateBookmark(id, request) => fake.update_bookmark(*id, request).await.map(drop),
        Call::MoveBookmark(id, to) => fake.move_bookmark(*id, *to).await.map(drop),
        Call::LikeBookmark(id) => fake.like_bookmark(*id).await.map(drop),
        Call::TagBookmark(id, request) => fake.tag_bookmark(*id, request).await.map(drop),
        Call::DeleteFolder(id) => fake.delete_folder(*id).await,
        Call::RenameTag(id, name) => fake.rename_tag(*id, name).await.map(drop),
        _ => Err(ApiError::NotFound),
    }
}

fn sizes(pages: &[SyncPage]) -> Vec<usize> {
    pages
        .iter()
        .map(|page| page.bookmarks.len() + page.deleted_ids.len())
        .collect()
}

async fn count_folders<A: InstapaperApi + 'static>(api: Arc<A>) -> Result<usize, ApiError> {
    Ok(api.list_folders().await?.len())
}

// --- The account, the connector and the clock ---

#[tokio::test]
async fn me_answers_with_the_accounts_user() -> TestResult {
    let fake = FakeInstapaper::new();
    let reader = User {
        id: UserId(42),
        username: "reader@example.com".to_owned(),
        premium: false,
    };
    assert_eq!(fake.me().await?, reader);

    // Premium, or another address: the same account.
    let subscriber = User {
        premium: true,
        ..reader
    };
    fake.set_user(subscriber.clone());
    assert_eq!(fake.me().await?, subscriber);
    Ok(())
}

#[tokio::test]
async fn each_token_opens_its_own_account() -> TestResult {
    let fake = FakeInstapaper::new();
    let mine = fake.add_bookmark(NewBookmark::url(URL).tagged("Rust"));
    let gone = fake.add_bookmark(NewBookmark::url(format!("{URL}/gone")));
    let other = User {
        id: UserId(7),
        username: "other@example.com".to_owned(),
        premium: true,
    };
    let seeded = fake.add_account(other.clone(), Secret::new(OTHER_TOKEN));
    let theirs = seeded.add_bookmark(NewBookmark::url(URL));
    assert!(seeded.add_folder("Recipes").0 > theirs.0);
    fake.advance(Duration::from_secs(60));
    fake.delete_bookmark(gone).await?;

    let client = connect(&fake.connector(), OTHER_TOKEN)?;
    assert_eq!(client.me().await?, other);
    assert_eq!(fake.me().await?, fake.user());
    // One id sequence: an id of one account is never one of the other's.
    assert_ne!(mine, theirs);
    let page = client.sync_bookmarks(&sync(at(-1)?, 500, 0)).await?;
    assert_eq!(
        (ids(&page.bookmarks), page.deleted_ids, page.total),
        (vec![theirs], vec![], 1)
    );
    assert!(client.list_tags().await?.is_empty());
    assert_eq!(client.list_folders().await?.len(), 1);
    assert!(is_bad_request(&client.delete_bookmark(mine).await));
    assert_eq!(ids(&fake.bookmarks()), [mine]);
    assert!(fake.folders().is_empty());

    // One clock and one record.
    assert_eq!(client.now(), fake.now());
    assert_eq!(client.calls(), fake.calls());

    // A revoked token still says which account a test looks at.
    fake.revoke_token(&Secret::new(OTHER_TOKEN));
    assert_eq!(client.me().await, Err(ApiError::Unauthorized));
    assert_eq!(ids(&client.bookmarks()), [theirs]);
    Ok(())
}

#[tokio::test]
async fn connector_clients_share_the_account_and_the_record() -> TestResult {
    let fake = FakeInstapaper::new();
    let client = connect(&fake.connector(), FakeInstapaper::TOKEN)?;
    let saved = client.save_bookmark(&save(URL)).await?;
    assert_eq!(fake.bookmark(saved.id), Some(saved));
    assert_eq!(fake.calls(), [Call::SaveBookmark(save(URL))]);
    assert_eq!(fake.connections(), [Secret::new(FakeInstapaper::TOKEN)]);
    Ok(())
}

#[tokio::test]
async fn a_token_the_account_does_not_accept_gets_a_401() -> TestResult {
    let fake = FakeInstapaper::new();
    let stranger = connect(&fake.connector(), OTHER_TOKEN)?;
    assert_eq!(stranger.me().await, Err(ApiError::Unauthorized));
    assert_eq!(
        stranger.save_bookmark(&save(URL)).await,
        Err(ApiError::Unauthorized)
    );
    assert!(fake.bookmarks().is_empty());
    assert_eq!(fake.calls().len(), 2);

    fake.accept_token(Secret::new(OTHER_TOKEN));
    assert_eq!(stranger.me().await?, fake.user());
    fake.revoke_token(&Secret::new(FakeInstapaper::TOKEN));
    assert_eq!(fake.me().await, Err(ApiError::Unauthorized));
    Ok(())
}

#[test]
fn a_connect_fails_on_command() -> TestResult {
    let fake = FakeInstapaper::new();
    let connector = fake.connector();
    fake.fail_next_connect();
    assert!(matches!(
        connect(&connector, FakeInstapaper::TOKEN),
        Err(ApiError::Setup)
    ));
    connect(&connector, "fake-second-token")?;
    assert_eq!(fake.connections(), [Secret::new("fake-second-token")]);
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_client_serves_generic_code_on_another_thread() -> TestResult {
    let fake = FakeInstapaper::new();
    fake.add_folder("Recipes");
    let client = Arc::new(connect(&fake.connector(), FakeInstapaper::TOKEN)?);
    assert_eq!(tokio::spawn(count_folders(client)).await??, 1);
    Ok(())
}

#[test]
fn the_clock_moves_only_when_the_test_moves_it() -> TestResult {
    let fake = FakeInstapaper::new();
    assert_eq!(fake.now(), at(0)?);
    let id = fake.add_bookmark(NewBookmark::url(URL));
    assert_eq!(
        fake.bookmark(id).map(|bookmark| bookmark.time),
        Some(at(0)?)
    );

    // It reads whole seconds and loses no fraction of one.
    fake.advance(Duration::from_millis(90_500));
    assert_eq!(fake.now(), at(90)?);
    fake.advance(Duration::from_millis(500));
    assert_eq!(fake.now(), at(91)?);
    fake.set_now(Timestamp::new(START + 7, 999_999_999)?);
    assert_eq!(fake.now(), at(7)?);
    Ok(())
}

/// The list of the folders, the first answer of a pull, carries the server's
/// `Date`; a test may leave it out, freeze it or move it.
#[tokio::test]
async fn the_list_of_the_folders_carries_a_date_that_a_test_can_change() -> TestResult {
    let fake = FakeInstapaper::new();
    fake.add_folder("Recipes");
    assert_eq!(date(&fake).await, Ok(Some(at(0)?)));

    fake.advance(Duration::from_secs(90));
    assert_eq!(date(&fake).await, Ok(Some(at(90)?)));

    fake.set_date(DateHeader::Missing);
    assert_eq!(date(&fake).await, Ok(None));

    fake.set_date(DateHeader::Fixed(at(-3_600)?));
    fake.advance(Duration::from_secs(60));
    assert_eq!(date(&fake).await, Ok(Some(at(-3_600)?)));

    fake.set_date(DateHeader::Offset(-7_200));
    assert_eq!(date(&fake).await, Ok(Some(at(150 - 7_200)?)));

    fake.set_date(DateHeader::Server);
    let (folders, date) = fake.list_folders_timed().await?;
    assert_eq!((folders.len(), date), (1, Some(at(150)?)));
    assert_eq!(fake.calls_to(Endpoint::ListFolders).len(), 6);
    Ok(())
}

#[tokio::test]
async fn a_seed_has_an_image_and_a_publication_date() -> TestResult {
    let fake = FakeInstapaper::new();
    let image = "https://example.com/cover.jpg";
    let id = fake.add_bookmark(NewBookmark::url(URL).image(image).pubtime(at(-500)?));
    let seeded = fake.bookmark(id).ok_or("no bookmark")?;
    assert_eq!(
        (seeded.image.as_deref(), seeded.pubtime),
        (Some(image), Some(at(-500)?))
    );
    let parsed = fake.parse_bookmark(id, &ParseRequest::default()).await?;
    assert_eq!(
        (parsed.metadata.thumbnail, parsed.metadata.pubtime),
        (seeded.image, seeded.pubtime)
    );
    Ok(())
}

#[test]
fn a_seed_of_a_url_the_account_has_replaces_that_bookmark() -> TestResult {
    let fake = FakeInstapaper::new();
    let id = fake.add_bookmark(NewBookmark::url(URL).title("Old").tagged("Rust"));
    let again = fake.add_bookmark(NewBookmark::url(URL).title("New").archived());
    assert_eq!(again, id);
    let bookmark = fake.bookmark(id).ok_or("no bookmark")?;
    assert_eq!(
        (
            bookmark.title.as_deref(),
            bookmark.archived,
            bookmark.tags.len()
        ),
        (Some("New"), true, 0)
    );
    assert_eq!(fake.bookmarks().len(), 1);
    assert_eq!(fake.add_folder("Recipes"), fake.add_folder("recipes"));
    assert_eq!(fake.add_tag("Rust"), fake.add_tag("RUST"));
    Ok(())
}

// --- Bookmarks ---

#[tokio::test]
async fn a_sync_page_holds_bookmarks_and_deleted_ids_together() -> TestResult {
    let fake = FakeInstapaper::new();
    let since = mark(&fake);
    let added: Vec<BookmarkId> = (0..5)
        .map(|n| fake.add_bookmark(NewBookmark::url(format!("{URL}/{n}"))))
        .collect();
    let (gone, kept) = added.split_at(2);
    for &id in gone {
        fake.delete_bookmark(id).await?;
    }

    let pages = pull(&fake, since, 2).await?;
    assert_eq!(sizes(&pages), [2, 2, 1]);
    assert!(pages.iter().all(|page| page.total == 5));
    let mut bookmarks: Vec<BookmarkId> =
        pages.iter().flat_map(|page| ids(&page.bookmarks)).collect();
    let mut deleted: Vec<BookmarkId> = pages
        .iter()
        .flat_map(|page| page.deleted_ids.clone())
        .collect();
    bookmarks.sort();
    deleted.sort();
    assert_eq!((bookmarks.as_slice(), deleted.as_slice()), (kept, gone));

    // Five entries fill a page of five, so an empty page ends the pull.
    assert_eq!(sizes(&pull(&fake, since, 5).await?), [5, 0]);
    Ok(())
}

#[tokio::test]
async fn a_sync_brings_what_changed_since_in_every_section() -> TestResult {
    let fake = FakeInstapaper::new();
    let old = fake.add_bookmark(NewBookmark::url(format!("{URL}/old")));
    let since = mark(&fake);
    let mut changed = vec![
        fake.add_bookmark(NewBookmark::url(format!("{URL}/archived")).archived()),
        fake.add_bookmark(NewBookmark::url(format!("{URL}/liked")).liked()),
        fake.add_bookmark(NewBookmark::url(format!("{URL}/filed")).in_folder("Recipes")),
    ];
    let page = fake.sync_bookmarks(&sync(since, 500, 0)).await?;
    let mut got = ids(&page.bookmarks);
    got.sort();
    changed.sort();
    assert_eq!((got, page.total), (changed, 3));

    // Later, a change to the old one is all a sync brings; from the second
    // of the change, nothing.
    let since = mark(&fake);
    fake.like_bookmark(old).await?;
    let page = fake.sync_bookmarks(&sync(since, 500, 0)).await?;
    assert_eq!(ids(&page.bookmarks), [old]);
    assert!(page.deleted_ids.is_empty());
    let page = fake.sync_bookmarks(&sync(fake.now(), 500, 0)).await?;
    assert_eq!(page.total, 0);
    Ok(())
}

#[tokio::test]
async fn a_sync_comes_with_the_newest_change_first() -> TestResult {
    let fake = FakeInstapaper::new();
    let since = mark(&fake);
    let [a, b, c, d] = ["a", "b", "c", "d"]
        .map(|name| fake.add_bookmark(NewBookmark::url(format!("{URL}/{name}"))));
    mark(&fake);
    fake.delete_bookmark(c).await?;
    mark(&fake);
    fake.like_bookmark(a).await?;

    // One entry a page shows the order in which the two kinds mix: by the
    // last change, not by when it was saved, then by the larger id.
    let entries: Vec<(Vec<BookmarkId>, Vec<BookmarkId>)> = pull(&fake, since, 1)
        .await?
        .into_iter()
        .map(|page| (ids(&page.bookmarks), page.deleted_ids))
        .collect();
    let expected = [
        (vec![a], vec![]),
        (vec![], vec![c]),
        (vec![d], vec![]),
        (vec![b], vec![]),
        (vec![], vec![]),
    ];
    assert_eq!(entries, expected);
    Ok(())
}

#[tokio::test]
async fn a_sync_brings_every_kind_of_change() -> TestResult {
    let fake = FakeInstapaper::new();
    let recipes = fake.add_folder("Recipes");
    let rust = fake.add_tag("Rust");
    let id = fake.add_bookmark(NewBookmark::url(URL));
    // Whether `change` brings the bookmark to the next sync.
    let brings = |change: Call| {
        let fake = fake.clone();
        async move {
            let since = mark(&fake);
            send(&fake, &change).await?;
            let page = fake.sync_bookmarks(&sync(since, 25, 0)).await?;
            Ok::<bool, ApiError>(ids(&page.bookmarks) == [id])
        }
    };
    let tags = |add_tags, remove_tags| {
        Call::TagBookmark(
            id,
            TagsRequest {
                add_tags,
                remove_tags,
            },
        )
    };
    let titled = || {
        let request = UpdateRequest {
            title: Some("A title".to_owned()),
            ..UpdateRequest::default()
        };
        Call::UpdateBookmark(id, request)
    };
    let filed = Call::MoveBookmark(id, MoveTarget::Folder(recipes));

    for (change, expected) in [
        // A save always counts, even one that repeats the bookmark.
        (Call::SaveBookmark(save(URL)), true),
        (Call::SaveBookmark(save(URL)), true),
        (tags(vec![TagRef::Id(rust)], vec![]), true),
        (tags(vec![TagRef::Id(rust)], vec![]), false),
        (tags(vec![], vec![TagIdRef { id: rust }]), true),
        (tags(vec![], vec![TagIdRef { id: rust }]), false),
        (titled(), true),
        (titled(), false),
        (Call::LikeBookmark(id), true),
        (Call::LikeBookmark(id), false),
        (filed.clone(), true),
        (filed, false),
        (Call::RenameTag(rust, "Ferris".to_owned()), false),
        (Call::DeleteFolder(recipes), false),
    ] {
        let name = format!("{change:?}");
        assert_eq!(brings(change).await?, expected, "{name}");
    }
    Ok(())
}

#[tokio::test]
async fn since_leaves_out_its_own_second_unless_the_test_lets_it_in() -> TestResult {
    let fake = FakeInstapaper::new();
    let bookmark = |name: &str| NewBookmark::url(format!("{URL}/{name}"));
    let early_gone = fake.add_bookmark(bookmark("early-gone"));
    let gone = fake.add_bookmark(bookmark("gone"));
    let late_gone = fake.add_bookmark(bookmark("late-gone"));
    let early = fake.add_bookmark(bookmark("early"));
    fake.delete_bookmark(early_gone).await?;
    fake.set_now(at(10)?);
    let same = fake.add_bookmark(bookmark("same"));
    fake.delete_bookmark(gone).await?;
    fake.set_now(at(11)?);
    let late = fake.add_bookmark(bookmark("late"));
    fake.delete_bookmark(late_gone).await?;

    let request = sync(at(10)?, 500, 0);
    let after = fake.sync_bookmarks(&request).await?;
    assert_eq!(
        (ids(&after.bookmarks), after.deleted_ids, after.total),
        (vec![late], vec![late_gone], 2)
    );
    fake.set_since(Since::Inclusive);
    let from = fake.sync_bookmarks(&request).await?;
    assert_eq!(
        (ids(&from.bookmarks), from.deleted_ids, from.total),
        (vec![late, same], vec![late_gone, gone], 4)
    );
    fake.set_since(Since::Exclusive);
    assert_eq!(fake.sync_bookmarks(&request).await?.total, 2);
    assert!(fake.bookmark(early).is_some());
    Ok(())
}

#[tokio::test]
async fn the_lists_check_their_arguments() -> TestResult {
    let fake = FakeInstapaper::new();
    for limit in [0, 501] {
        let synced = fake.sync_bookmarks(&sync(fake.now(), limit, 0)).await;
        assert!(is_bad_request(&synced), "{limit}");
        let request = ListRequest {
            limit,
            ..list(Section::Home)
        };
        assert!(
            is_bad_request(&fake.list_bookmarks(&request).await),
            "{limit}"
        );
    }
    let epoch = sync(Timestamp::UNIX_EPOCH, 25, 0);
    assert!(is_bad_request(&fake.sync_bookmarks(&epoch).await));
    let unknown = list(Section::Folder(FolderId(999)));
    assert!(is_bad_request(&fake.list_bookmarks(&unknown).await));

    let page = fake
        .list_bookmarks(&list(Section::Tag("nothing".to_owned())))
        .await?;
    assert_eq!(
        page,
        BookmarkPage {
            bookmarks: Vec::new(),
            total: 0
        }
    );
    Ok(())
}

#[tokio::test]
async fn a_list_reads_one_section_newest_first() -> TestResult {
    let fake = FakeInstapaper::new();
    let bookmark = |name: &str| NewBookmark::url(format!("{URL}/{name}"));
    let first = fake.add_bookmark(bookmark("first").saved_at(at(1)?));
    let liked = fake.add_bookmark(bookmark("liked").liked().saved_at(at(2)?));
    let archived = fake.add_bookmark(bookmark("archived").archived().liked().saved_at(at(3)?));
    let filed = fake.add_bookmark(bookmark("filed").in_folder("Recipes").saved_at(at(4)?));
    let tagged = fake.add_bookmark(bookmark("tagged").tagged("Rust").saved_at(at(5)?));
    let recipes = fake.add_folder("Recipes");

    for (section, expected) in [
        (Section::Home, vec![tagged, liked, first]),
        (Section::Archive, vec![archived]),
        (Section::Liked, vec![archived, liked]),
        (Section::Folder(recipes), vec![filed]),
        (Section::Tag("rust".to_owned()), vec![tagged]),
    ] {
        let page = fake.list_bookmarks(&list(section.clone())).await?;
        assert_eq!(ids(&page.bookmarks), expected, "{section:?}");
        assert_eq!(page.total, count(expected.len()), "{section:?}");
    }

    let request = ListRequest {
        section: Section::Home,
        limit: 2,
        offset: 1,
    };
    let page = fake.list_bookmarks(&request).await?;
    assert_eq!((ids(&page.bookmarks), page.total), (vec![liked, first], 3));
    Ok(())
}

#[tokio::test]
async fn saving_a_url_again_returns_the_bookmark_the_account_has() -> TestResult {
    let fake = FakeInstapaper::new();
    let first = fake.save_bookmark(&save(URL)).await?;
    let second = fake.save_bookmark(&save(&format!("{URL}/2"))).await?;
    fake.advance(Duration::from_secs(60));
    let titled = SaveRequest {
        title: Some("A new title".to_owned()),
        ..save(URL)
    };
    let again = fake.save_bookmark(&titled).await?;
    assert_eq!(again.id, first.id);
    assert_eq!(again.title.as_deref(), Some("A new title"));
    assert_eq!(again.time, fake.now());
    let home = fake.list_bookmarks(&list(Section::Home)).await?;
    assert_eq!(
        (ids(&home.bookmarks), home.total),
        (vec![first.id, second.id], 2)
    );

    assert_eq!(fake.bookmarks().len(), 2);
    Ok(())
}

#[tokio::test]
async fn a_url_saved_again_goes_where_the_save_says_or_home() -> TestResult {
    let fake = FakeInstapaper::new();
    let recipes = fake.add_folder("Recipes");
    let travel = fake.add_folder("Travel");
    let id = fake.add_bookmark(NewBookmark::url(URL).liked().progress(0.5, at(-10)?));
    let where_is = |bookmark: &Bookmark| (bookmark.folder_id, bookmark.archived);
    let in_folder = |folder, archived| SaveRequest {
        folder_id: Some(folder),
        archived,
        ..save(URL)
    };
    let archived = |archived| SaveRequest {
        archived: Some(archived),
        ..save(URL)
    };

    for from in [
        MoveTarget::Home,
        MoveTarget::Archive,
        MoveTarget::Folder(travel),
    ] {
        for (request, expected) in [
            (save(URL), (None, false)),
            (archived(false), (None, false)),
            (archived(true), (None, true)),
            (in_folder(recipes, None), (Some(recipes), false)),
            (in_folder(recipes, Some(true)), (Some(recipes), false)),
        ] {
            fake.move_bookmark(id, from).await?;
            let saved = fake.save_bookmark(&request).await?;
            assert_eq!(saved.id, id);
            assert_eq!(where_is(&saved), expected, "{from:?}, {request:?}");
            // What the save does not name stays.
            assert!(saved.liked);
            assert!((saved.progress.percentage - 0.5).abs() < f64::EPSILON);
        }
    }
    Ok(())
}

#[tokio::test]
async fn a_url_saved_again_keeps_what_the_save_does_not_send() -> TestResult {
    let fake = FakeInstapaper::new();
    let tag = |name: &str| TagName {
        name: name.to_owned(),
    };
    let full = SaveRequest {
        title: Some("A title".to_owned()),
        description: Some("What it says".to_owned()),
        content: Some("<p>Sent text</p>".to_owned()),
        tags: vec![tag("Rust"), tag("Go")],
        ..save(URL)
    };
    let saved = fake.save_bookmark(&full).await?;
    assert_eq!(saved.description.as_deref(), Some("What it says"));
    let body = || async {
        let parsed = fake
            .parse_bookmark(saved.id, &ParseRequest::default())
            .await?;
        Ok::<Option<String>, ApiError>(parsed.content.body)
    };
    assert_eq!(body().await?.as_deref(), Some("<p>Sent text</p>"));

    // The tags it names join those the bookmark has.
    let tagged = SaveRequest {
        tags: vec![tag("rust"), tag("Cooking")],
        ..save(URL)
    };
    let again = fake.save_bookmark(&tagged).await?;
    assert_eq!(names(&again.tags), ["Rust", "Go", "Cooking"]);
    assert_eq!(
        (again.title.as_deref(), again.description.as_deref()),
        (Some("A title"), Some("What it says"))
    );
    assert_eq!(body().await?.as_deref(), Some("<p>Sent text</p>"));

    let rewritten = SaveRequest {
        description: Some("Something else".to_owned()),
        content: Some("<p>Newer text</p>".to_owned()),
        ..save(URL)
    };
    let again = fake.save_bookmark(&rewritten).await?;
    assert_eq!(again.description.as_deref(), Some("Something else"));
    assert_eq!(body().await?.as_deref(), Some("<p>Newer text</p>"));
    Ok(())
}

#[tokio::test]
async fn an_update_changes_only_what_it_sends() -> TestResult {
    let fake = FakeInstapaper::new();
    let seed = NewBookmark::url(URL).title("A title").description("Old");
    let id = fake.add_bookmark(seed);
    let described = UpdateRequest {
        description: Some("New".to_owned()),
        ..UpdateRequest::default()
    };
    let updated = fake.update_bookmark(id, &described).await?;
    assert_eq!(
        (updated.title.as_deref(), updated.description.as_deref()),
        (Some("A title"), Some("New"))
    );
    let titled = UpdateRequest {
        title: Some("Another".to_owned()),
        ..UpdateRequest::default()
    };
    let updated = fake.update_bookmark(id, &titled).await?;
    assert_eq!(
        (updated.title.as_deref(), updated.description.as_deref()),
        (Some("Another"), Some("New"))
    );
    Ok(())
}

#[tokio::test]
async fn a_save_follows_a_redirect_unless_told_not_to() -> TestResult {
    let fake = FakeInstapaper::new();
    let id = fake.add_bookmark(NewBookmark::url(URL));
    let short = "https://example.com/s/1";
    fake.redirect(short, URL);
    let save_short = |canonicalize| SaveRequest {
        canonicalize,
        ..save(short)
    };
    for canonicalize in [None, Some(true)] {
        let saved = fake.save_bookmark(&save_short(canonicalize)).await?;
        assert_eq!((saved.id, saved.url.as_deref()), (id, Some(URL)));
    }
    let literal = fake.save_bookmark(&save_short(Some(false))).await?;
    assert_ne!(literal.id, id);
    assert_eq!(literal.url.as_deref(), Some(short));

    // A new bookmark has the URL the redirect leads to as well.
    let target = format!("{URL}/new");
    fake.redirect(&format!("{target}?utm_source=feed"), &target);
    let tracked = save(&format!("{target}?utm_source=feed"));
    let saved = fake.save_bookmark(&tracked).await?;
    assert_eq!(saved.url, Some(target));
    Ok(())
}

#[tokio::test]
async fn a_refused_save_changes_nothing() -> TestResult {
    let fake = FakeInstapaper::new();
    let private = |content: Option<&str>| SaveRequest {
        private_source: Some("Lectern".to_owned()),
        content: content.map(str::to_owned),
        ..SaveRequest::default()
    };
    for request in [
        SaveRequest::default(),
        private(None),
        SaveRequest {
            url: Some(URL.to_owned()),
            ..private(Some("<p>Text</p>"))
        },
        save("not a url"),
        save("ftp://example.com/file"),
        SaveRequest {
            folder_id: Some(FolderId(999)),
            ..save(URL)
        },
        SaveRequest {
            tags: vec![TagName {
                name: " ".to_owned(),
            }],
            ..save(URL)
        },
    ] {
        assert!(
            is_bad_request(&fake.save_bookmark(&request).await),
            "{request:?}"
        );
    }
    assert!(fake.bookmarks().is_empty());
    assert!(fake.tags().is_empty());

    // Private content has no URL, so each save makes a bookmark.
    let one = fake.save_bookmark(&private(Some("<p>Text</p>"))).await?;
    let two = fake.save_bookmark(&private(Some("<p>Text</p>"))).await?;
    assert_ne!(one.id, two.id);
    assert_eq!(
        (one.url, one.private_source.as_deref()),
        (None, Some("Lectern"))
    );
    Ok(())
}

#[tokio::test]
async fn a_save_puts_the_bookmark_where_it_says_and_creates_its_tags() -> TestResult {
    let fake = FakeInstapaper::new();
    let recipes = fake.add_folder("Recipes");
    let rust = fake.add_tag("Rust");
    let request = SaveRequest {
        folder_id: Some(recipes),
        archived: Some(true),
        tags: vec![
            TagName {
                name: "rust".to_owned(),
            },
            TagName {
                name: "Cooking".to_owned(),
            },
        ],
        ..save(URL)
    };
    let filed = fake.save_bookmark(&request).await?;
    assert_eq!((filed.folder_id, filed.archived), (Some(recipes), false));
    assert_eq!(names(&filed.tags), ["Rust", "Cooking"]);
    assert_eq!(
        filed.tags.first().map(|tag| (tag.id, tag.count)),
        Some((rust, 1))
    );
    assert_eq!(fake.tags().len(), 2);

    let request = SaveRequest {
        archived: Some(true),
        ..save(&format!("{URL}/2"))
    };
    let archived = fake.save_bookmark(&request).await?;
    assert_eq!((archived.folder_id, archived.archived), (None, true));
    Ok(())
}

#[tokio::test]
async fn a_progress_older_than_the_stored_one_is_ignored() -> TestResult {
    let fake = FakeInstapaper::new();
    let id = fake.add_bookmark(NewBookmark::url(URL).progress(0.5, at(-100)?));
    let progress = |progress: Progress| UpdateRequest {
        progress: Some(progress),
        ..UpdateRequest::default()
    };
    let newer = Progress {
        percentage: 0.75,
        timestamp: at(-10)?,
    };
    assert_eq!(
        fake.update_bookmark(id, &progress(newer)).await?.progress,
        newer
    );

    let since = mark(&fake);
    let older = Progress {
        percentage: 0.25,
        timestamp: at(-50)?,
    };
    assert_eq!(
        fake.update_bookmark(id, &progress(older)).await?.progress,
        newer
    );
    // Nothing changed, so a sync has nothing.
    assert_eq!(fake.sync_bookmarks(&sync(since, 25, 0)).await?.total, 0);

    let titled = UpdateRequest {
        title: Some("A title".to_owned()),
        ..progress(older)
    };
    let updated = fake.update_bookmark(id, &titled).await?;
    assert_eq!(
        (updated.title.as_deref(), updated.progress),
        (Some("A title"), newer)
    );
    assert_eq!(fake.sync_bookmarks(&sync(since, 25, 0)).await?.total, 1);
    // One of the same time is not older.
    let same_time = Progress {
        percentage: 0.5,
        ..newer
    };
    assert_eq!(
        fake.update_bookmark(id, &progress(same_time))
            .await?
            .progress,
        same_time
    );
    let unknown = fake.update_bookmark(BookmarkId(999), &titled).await;
    assert!(is_bad_request(&unknown));
    Ok(())
}

#[tokio::test]
async fn a_progress_goes_from_zero_to_one() -> TestResult {
    let fake = FakeInstapaper::new();
    let id = fake.add_bookmark(NewBookmark::url(URL));
    let now = fake.now();
    let progress = |percentage| UpdateRequest {
        title: Some("A title".to_owned()),
        progress: Some(Progress {
            percentage,
            timestamp: now,
        }),
        ..UpdateRequest::default()
    };
    for percentage in [-0.01, 1.01, 42.0, f64::NAN, f64::INFINITY] {
        let refused = fake.update_bookmark(id, &progress(percentage)).await;
        assert!(is_bad_request(&refused), "{percentage}");
    }
    let untouched = fake.bookmark(id).ok_or("no bookmark")?;
    assert_eq!(untouched.title, None);
    for percentage in [0.0, 0.5, 1.0] {
        let updated = fake.update_bookmark(id, &progress(percentage)).await?;
        assert!((updated.progress.percentage - percentage).abs() < f64::EPSILON);
    }
    Ok(())
}

#[tokio::test]
async fn liked_and_archived_are_independent() -> TestResult {
    let fake = FakeInstapaper::new();
    let id = fake.add_bookmark(NewBookmark::url(URL));
    let state = |bookmark: Bookmark| (bookmark.liked, bookmark.archived);
    assert_eq!(state(fake.like_bookmark(id).await?), (true, false));
    let archived = fake.move_bookmark(id, MoveTarget::Archive).await?;
    assert_eq!(state(archived), (true, true));

    // Liking a liked bookmark is fine, and changes nothing.
    let since = mark(&fake);
    assert_eq!(state(fake.like_bookmark(id).await?), (true, true));
    assert_eq!(fake.sync_bookmarks(&sync(since, 25, 0)).await?.total, 0);

    assert_eq!(state(fake.unlike_bookmark(id).await?), (false, true));
    assert_eq!(state(fake.unlike_bookmark(id).await?), (false, true));
    let home = fake.move_bookmark(id, MoveTarget::Home).await?;
    assert_eq!(state(home), (false, false));
    Ok(())
}

#[tokio::test]
async fn a_move_puts_the_bookmark_in_one_place() -> TestResult {
    let fake = FakeInstapaper::new();
    let recipes = fake.add_folder("Recipes");
    let id = fake.add_bookmark(NewBookmark::url(URL).liked());
    let where_is = |bookmark: Bookmark| (bookmark.folder_id, bookmark.archived, bookmark.liked);

    let filed = fake.move_bookmark(id, MoveTarget::Folder(recipes)).await?;
    assert_eq!(where_is(filed), (Some(recipes), false, true));
    let archived = fake.move_bookmark(id, MoveTarget::Archive).await?;
    assert_eq!(where_is(archived), (None, true, true));
    let nowhere = fake
        .move_bookmark(id, MoveTarget::Folder(FolderId(999)))
        .await;
    assert!(is_bad_request(&nowhere));
    let unknown = fake.move_bookmark(BookmarkId(999), MoveTarget::Home).await;
    assert!(is_bad_request(&unknown));
    let home = fake.move_bookmark(id, MoveTarget::Home).await?;
    assert_eq!(where_is(home), (None, false, true));
    Ok(())
}

#[tokio::test]
async fn a_deleted_bookmark_is_gone_for_good() -> TestResult {
    let fake = FakeInstapaper::new();
    let id = fake.add_bookmark(NewBookmark::url(URL));
    let passage = fake.add_highlight(id, &highlight("A passage"))?;
    fake.delete_bookmark(id).await?;
    assert_eq!(fake.bookmark(id), None);
    assert_eq!(fake.deleted_ids(), [id]);
    assert!(is_bad_request(&fake.delete_bookmark(id).await));
    assert!(is_bad_request(&fake.like_bookmark(id).await));
    assert!(is_bad_request(&fake.list_highlights(id).await));
    // Its highlights went with it.
    assert!(is_bad_request(&fake.delete_highlight(passage.id).await));
    // Saved again, the URL is a new bookmark.
    assert_ne!(fake.save_bookmark(&save(URL)).await?.id, id);
    Ok(())
}

#[tokio::test]
async fn tagging_removes_then_adds_and_creates_new_tags() -> TestResult {
    let fake = FakeInstapaper::new();
    let rust = fake.add_tag("Rust");
    let go = fake.add_tag("Go");
    let id = fake.add_bookmark(NewBookmark::url(URL).tagged("Rust").tagged("Go"));
    let change = TagsRequest {
        add_tags: vec![TagRef::Name("Cooking".to_owned()), TagRef::Id(rust)],
        remove_tags: vec![TagIdRef { id: rust }, TagIdRef { id: go }],
    };
    let tagged = fake.tag_bookmark(id, &change).await?;
    assert_eq!(names(&tagged.tags), ["Cooking", "Rust"]);
    assert_eq!(names(&tagged.created_tags), ["Cooking"]);
    assert_eq!(tagged.created_tags.first().map(|tag| tag.count), Some(1));
    assert_eq!(
        fake.bookmark(id).map(|bookmark| bookmark.tags),
        Some(tagged.tags)
    );

    // A name the account has is that tag, not a new one.
    let by_name = TagsRequest {
        add_tags: vec![TagRef::Name("cooking".to_owned())],
        ..TagsRequest::default()
    };
    assert!(fake
        .tag_bookmark(id, &by_name)
        .await?
        .created_tags
        .is_empty());

    for request in [
        TagsRequest::default(),
        TagsRequest {
            remove_tags: vec![TagIdRef { id: TagId(999) }],
            ..TagsRequest::default()
        },
        TagsRequest {
            add_tags: vec![TagRef::Id(TagId(999))],
            ..TagsRequest::default()
        },
        TagsRequest {
            add_tags: vec![TagRef::Name(String::new())],
            ..TagsRequest::default()
        },
    ] {
        assert!(
            is_bad_request(&fake.tag_bookmark(id, &request).await),
            "{request:?}"
        );
    }
    assert!(is_bad_request(
        &fake.tag_bookmark(BookmarkId(999), &change).await
    ));
    Ok(())
}

#[tokio::test]
async fn an_upload_needs_premium_and_a_text_file() -> TestResult {
    let fake = FakeInstapaper::new();
    let notes = upload("notes.md", b"# Notes\n\nSome text.");
    assert_eq!(
        fake.upload_bookmark(&notes).await,
        Err(ApiError::PremiumRequired)
    );
    make_premium(&fake);

    let pdf = upload("paper.pdf", b"%PDF");
    assert_eq!(
        fake.upload_bookmark(&pdf).await,
        Err(ApiError::UnsupportedUpload)
    );
    let large = upload("large.txt", &vec![b'a'; usize::try_from(UPLOAD_LIMIT)? + 1]);
    assert_eq!(
        fake.upload_bookmark(&large).await,
        Err(ApiError::UploadTooLarge {
            limit: UPLOAD_LIMIT
        })
    );
    for bad in [
        upload("empty.txt", b" \n"),
        upload("binary.txt", &[0xff, 0xfe]),
    ] {
        assert!(is_bad_request(&fake.upload_bookmark(&bad).await), "{bad:?}");
    }

    let saved = fake.upload_bookmark(&notes).await?;
    assert_eq!(
        (saved.category, saved.url.as_deref(), saved.title.as_deref()),
        (Category::Markdown, None, Some("notes.md"))
    );
    let todo = fake.upload_bookmark(&upload("todo.TXT", b"Milk")).await?;
    assert_eq!(todo.category, Category::Text);

    // The same file again is the same bookmark, moved where the upload
    // says.
    let folder = fake.add_folder("Notes");
    let filed = UploadRequest {
        folder_id: Some(folder),
        ..notes
    };
    let again = fake.upload_bookmark(&filed).await?;
    assert_eq!((again.id, again.folder_id), (saved.id, Some(folder)));
    assert_eq!(fake.bookmarks().len(), 2);
    assert_eq!(fake.calls_to(Endpoint::UploadBookmark).len(), 8);
    Ok(())
}

#[tokio::test]
async fn an_upload_goes_where_it_says_or_home() -> TestResult {
    let fake = FakeInstapaper::new();
    make_premium(&fake);
    let folder = fake.add_folder("Notes");
    let notes = |folder_id, archived| UploadRequest {
        folder_id,
        archived,
        ..upload("notes.md", b"Some text.")
    };
    let mut first = None;
    for (request, expected) in [
        (notes(None, Some(true)), (None, true)),
        (notes(Some(folder), Some(true)), (Some(folder), false)),
        (notes(None, None), (None, false)),
        (notes(None, Some(true)), (None, true)),
        (notes(None, Some(false)), (None, false)),
    ] {
        let saved = fake.upload_bookmark(&request).await?;
        assert_eq!((saved.folder_id, saved.archived), expected, "{request:?}");
        // The same file each time, so the same bookmark.
        assert_eq!(*first.get_or_insert(saved.id), saved.id);
    }
    Ok(())
}

/// The client sends only the last part of a file's name.
#[tokio::test]
async fn an_upload_has_no_folder_of_its_file() -> TestResult {
    let fake = FakeInstapaper::new();
    make_premium(&fake);
    let mut first = None;
    for name in ["/home/reader/notes.md", r"C:\Texts\notes.md", "notes.md"] {
        let saved = fake.upload_bookmark(&upload(name, b"Some text.")).await?;
        assert_eq!(saved.title.as_deref(), Some("notes.md"), "{name}");
        // The same file to the server, so the same bookmark.
        assert_eq!(*first.get_or_insert(saved.id), saved.id, "{name}");
    }
    Ok(())
}

#[tokio::test]
async fn a_parse_returns_the_article_or_says_it_has_none() -> TestResult {
    let fake = FakeInstapaper::new();
    let plain = fake.add_bookmark(NewBookmark::url(URL).title("An Article").author("Jane Doe"));
    let parsed = fake.parse_bookmark(plain, &ParseRequest::default()).await?;
    assert_eq!(parsed.metadata.title.as_deref(), Some("An Article"));
    assert_eq!(
        parsed.metadata.author.map(|author| author.name).as_deref(),
        Some("Jane Doe")
    );
    assert_eq!(
        (parsed.content.body.as_deref(), parsed.content.words),
        (Some("<p>The text of An Article.</p>"), Some(5))
    );

    let given = NewBookmark::url(format!("{URL}/2")).content("<p>Given text</p>");
    let given = fake.add_bookmark(given);
    let parsed = fake.parse_bookmark(given, &ParseRequest::default()).await?;
    assert_eq!(parsed.content.body.as_deref(), Some("<p>Given text</p>"));
    let posted = ParseRequest {
        content: Some("<p>Posted</p>".to_owned()),
        ..ParseRequest::default()
    };
    let parsed_post = fake.parse_bookmark(given, &posted).await?;
    assert_eq!(parsed_post.content.body.as_deref(), Some("<p>Posted</p>"));

    let seeded = ParsedArticle {
        content: ArticleContent {
            paywalled: true,
            ..parsed.content
        },
        ..parsed
    };
    fake.set_parse(given, seeded.clone());
    let read = fake.parse_bookmark(given, &ParseRequest::default()).await?;
    assert_eq!(read, seeded);
    fake.set_parse_unavailable(given);
    let unavailable = fake.parse_bookmark(given, &ParseRequest::default()).await;
    assert_eq!(unavailable, Err(ApiError::ContentUnavailable));
    // The server answers a 400 to an unknown bookmark too, and the client
    // cannot tell one from the other.
    for request in [ParseRequest::default(), posted] {
        let unknown = fake.parse_bookmark(BookmarkId(999), &request).await;
        assert_eq!(unknown, Err(ApiError::ContentUnavailable));
    }
    Ok(())
}

// --- Folders, tags and highlights ---

#[tokio::test]
async fn a_deleted_folder_sends_its_bookmarks_home() -> TestResult {
    let fake = FakeInstapaper::new();
    let id = fake.add_bookmark(NewBookmark::url(URL).in_folder("Recipes"));
    let recipes = fake.add_folder("Recipes");
    assert_eq!(fake.folders().first().map(|folder| folder.count), Some(1));
    let since = mark(&fake);
    fake.delete_folder(recipes).await?;
    assert!(fake.folders().is_empty());
    let home = fake.list_bookmarks(&list(Section::Home)).await?;
    assert_eq!(ids(&home.bookmarks), [id]);
    // A sync does not bring it: only the list of folders tells.
    let page = fake.sync_bookmarks(&sync(since, 25, 0)).await?;
    assert!(page.bookmarks.is_empty());
    assert!(is_bad_request(&fake.delete_folder(recipes).await));
    Ok(())
}

#[tokio::test]
async fn folder_titles_are_unique_and_folders_keep_the_users_order() -> TestResult {
    let fake = FakeInstapaper::new();
    let recipes = fake.create_folder("Recipes").await?;
    assert_eq!(
        (recipes.slug.as_str(), recipes.count, recipes.public),
        ("recipes", 0, false)
    );
    for title in ["recipes", "  "] {
        assert!(
            is_bad_request(&fake.create_folder(title).await),
            "{title:?}"
        );
    }
    let travel = fake.create_folder("Travel Notes").await?;
    assert_eq!(travel.slug, "travel-notes");
    let work = fake.create_folder("Work").await?;
    let titles = |folders: Vec<Folder>| -> Vec<String> {
        folders.into_iter().map(|folder| folder.title).collect()
    };
    assert_eq!(
        titles(fake.list_folders().await?),
        ["Recipes", "Travel Notes", "Work"]
    );

    // A partial order, with a folder the account does not have.
    let order = [
        FolderPosition {
            folder_id: work.id,
            position: 1,
        },
        FolderPosition {
            folder_id: FolderId(999),
            position: 0,
        },
    ];
    let reordered = fake.reorder_folders(&order).await?;
    assert_eq!(titles(reordered), ["Work", "Recipes", "Travel Notes"]);
    assert_eq!(titles(fake.folders()), ["Work", "Recipes", "Travel Notes"]);
    Ok(())
}

#[tokio::test]
async fn tag_names_are_unique_and_a_rename_makes_a_new_slug() -> TestResult {
    let fake = FakeInstapaper::new();
    let rust = fake.create_tag("Rust").await?;
    assert_eq!((rust.slug.as_str(), rust.count), ("rust", 0));
    let go = fake.create_tag("Go").await?;
    for name in ["rust", " "] {
        assert!(is_bad_request(&fake.create_tag(name).await), "{name:?}");
    }
    assert!(is_bad_request(&fake.rename_tag(go.id, "RUST").await));
    assert!(is_bad_request(&fake.rename_tag(TagId(999), "Zig").await));

    let renamed = fake.rename_tag(go.id, "Go Notes").await?;
    assert_eq!(
        (renamed.id, renamed.name.as_str(), renamed.slug.as_str()),
        (go.id, "Go Notes", "go-notes")
    );
    // A tag may take its own name in another case.
    assert_eq!(fake.rename_tag(rust.id, "RUST").await?.name, "RUST");
    assert_eq!(names(&fake.list_tags().await?), ["RUST", "Go Notes"]);
    Ok(())
}

#[tokio::test]
async fn another_app_removes_a_tag_and_makes_it_again() -> TestResult {
    let fake = FakeInstapaper::new();
    let id = fake.add_bookmark(NewBookmark::url(URL).tagged("Rust").tagged("Go"));
    let rust = fake.add_tag("Rust");
    let since = mark(&fake);
    fake.remove_tag(rust)?;
    assert_eq!(names(&fake.list_tags().await?), ["Go"]);
    let left = fake.bookmark(id).ok_or("no bookmark")?;
    assert_eq!(names(&left.tags), ["Go"]);
    // The sync does not tell: only the list of tags does.
    assert_eq!(fake.sync_bookmarks(&sync(since, 25, 0)).await?.total, 0);
    assert!(is_bad_request(&fake.remove_tag(rust)));
    // The same name again is another tag, on no bookmark.
    assert_ne!(fake.add_tag("Rust"), rust);
    let left = fake.bookmark(id).ok_or("no bookmark")?;
    assert_eq!(names(&left.tags), ["Go"]);
    Ok(())
}

#[tokio::test]
async fn another_app_renames_a_folder() -> TestResult {
    let fake = FakeInstapaper::new();
    let id = fake.add_bookmark(NewBookmark::url(URL).in_folder("Recipes"));
    let recipes = fake.add_folder("Recipes");
    fake.add_folder("Travel");
    let since = mark(&fake);
    let renamed = fake.rename_folder(recipes, "Baking Bread")?;
    assert_eq!(
        (renamed.id, renamed.title.as_str(), renamed.slug.as_str()),
        (recipes, "Baking Bread", "baking-bread")
    );
    assert_eq!(fake.list_folders().await?.first(), Some(&renamed));
    let filed = fake.bookmark(id).ok_or("no bookmark")?;
    assert_eq!(filed.folder_id, Some(recipes));
    assert_eq!(fake.sync_bookmarks(&sync(since, 25, 0)).await?.total, 0);

    // Its own title in another case is fine; another folder's is not.
    fake.rename_folder(recipes, "BAKING bread")?;
    for title in ["travel", " "] {
        assert!(
            is_bad_request(&fake.rename_folder(recipes, title)),
            "{title:?}"
        );
    }
    assert!(is_bad_request(&fake.rename_folder(FolderId(999), "Zig")));
    Ok(())
}

#[tokio::test]
async fn raw_tags_and_folders_may_differ_only_by_case() -> TestResult {
    let fake = FakeInstapaper::new();
    let upper = fake.add_raw_tag("Rust");
    let lower = fake.add_raw_tag("rust");
    assert_eq!(names(&fake.list_tags().await?), ["Rust", "rust"]);
    // Where both fit, the exact name wins.
    assert_eq!((fake.add_tag("Rust"), fake.add_tag("rust")), (upper, lower));
    let id = fake.add_bookmark(NewBookmark::url(URL).tagged("rust"));
    let tagged = fake
        .list_bookmarks(&list(Section::Tag("rust".to_owned())))
        .await?;
    assert_eq!(ids(&tagged.bookmarks), [id]);
    assert!(is_bad_request(&fake.rename_tag(upper, "RUST").await));

    let upper = fake.add_raw_folder("Recipes");
    let lower = fake.add_raw_folder("recipes");
    assert_eq!(
        (fake.add_folder("Recipes"), fake.add_folder("recipes")),
        (upper, lower)
    );
    assert_eq!(fake.list_folders().await?.len(), 2);
    assert!(is_bad_request(&fake.create_folder("RECIPES").await));
    Ok(())
}

#[tokio::test]
async fn a_free_account_creates_five_highlights_a_month() -> TestResult {
    let fake = FakeInstapaper::new();
    let id = fake.add_bookmark(NewBookmark::url(URL));
    for n in 0..FREE_HIGHLIGHTS_PER_MONTH {
        fake.create_highlight(id, &highlight(&format!("Passage {n}")))
            .await?;
    }
    let sixth = highlight("Passage 5");
    let refused = fake.create_highlight(id, &sixth).await;
    assert_eq!(refused, Err(ApiError::HighlightLimit));

    // Deleting one does not give its place back.
    let first = fake.highlights(id).first().map(|h| h.id).ok_or("none")?;
    fake.delete_highlight(first).await?;
    let refused = fake.create_highlight(id, &sixth).await;
    assert_eq!(refused, Err(ApiError::HighlightLimit));

    // February has five more.
    fake.set_now(at(31 * 86_400)?);
    fake.create_highlight(id, &sixth).await?;
    // Premium has no limit.
    fake.set_now(at(0)?);
    make_premium(&fake);
    fake.create_highlight(id, &highlight("Passage 6")).await?;
    assert_eq!(fake.highlights(id).len(), 6);
    Ok(())
}

#[tokio::test]
async fn a_highlight_needs_text_and_is_unique_where_it_is() -> TestResult {
    let fake = FakeInstapaper::new();
    let id = fake.add_bookmark(NewBookmark::url(URL));
    let noted = HighlightRequest {
        note: Some("Worth it".to_owned()),
        ..highlight("  A passage  ")
    };
    let created = fake.create_highlight(id, &noted).await?;
    assert_eq!(
        (created.text.as_str(), created.position, created.bookmark_id),
        ("A passage", 0, id)
    );
    assert_eq!(
        (created.note.as_deref(), created.time),
        (Some("Worth it"), fake.now())
    );
    let repeated = fake.create_highlight(id, &highlight("A passage")).await;
    assert!(is_bad_request(&repeated));
    let second_place = HighlightRequest {
        position: Some(1),
        ..highlight("A passage")
    };
    let other = fake.create_highlight(id, &second_place).await?;
    assert!(is_bad_request(
        &fake.create_highlight(id, &highlight("   ")).await
    ));
    let unknown = fake
        .create_highlight(BookmarkId(999), &highlight("Text"))
        .await;
    assert!(is_bad_request(&unknown));

    assert_eq!(fake.list_highlights(id).await?, [created, other.clone()]);
    fake.delete_highlight(other.id).await?;
    assert!(is_bad_request(&fake.delete_highlight(other.id).await));
    Ok(())
}

// --- Failures on command and the record ---

#[tokio::test]
async fn a_failure_changes_nothing_and_the_next_call_answers() -> TestResult {
    let fake = FakeInstapaper::new();
    let limited = ApiError::RateLimited {
        retry_after: Some(Duration::from_secs(30)),
    };
    fake.fail_next(limited.clone());
    assert_eq!(fake.save_bookmark(&save(URL)).await, Err(limited));
    assert!(fake.bookmarks().is_empty());
    fake.save_bookmark(&save(URL)).await?;
    assert_eq!(fake.bookmarks().len(), 1);
    assert_eq!(fake.calls_to(Endpoint::SaveBookmark).len(), 2);
    Ok(())
}

#[tokio::test]
async fn a_script_runs_in_order_and_an_endpoints_own_comes_first() -> TestResult {
    let fake = FakeInstapaper::new();
    let unavailable = ApiError::Server {
        status: 503,
        retry_after: None,
    };
    let timeout = ApiError::Network(RequestFailure::Timeout);
    fake.script_on(
        Endpoint::SyncBookmarks,
        [Step::Answer, Step::Fail(unavailable.clone())],
    );
    fake.script([
        Step::Fail(ApiError::Unauthorized),
        Step::Answer,
        Step::Fail(timeout.clone()),
    ]);
    let request = sync(fake.now(), 25, 0);

    fake.sync_bookmarks(&request).await?;
    assert_eq!(fake.sync_bookmarks(&request).await, Err(unavailable));
    assert_eq!(fake.me().await, Err(ApiError::Unauthorized));
    fake.sync_bookmarks(&request).await?;
    assert_eq!(fake.list_tags().await, Err(timeout));
    fake.list_tags().await?;

    let failed = ApiError::Server {
        status: 500,
        retry_after: None,
    };
    fake.fail_next_on(Endpoint::ListTags, failed.clone());
    fake.list_folders().await?;
    assert_eq!(fake.list_tags().await, Err(failed));
    fake.list_tags().await?;
    Ok(())
}

#[tokio::test]
async fn an_outage_fails_every_call_until_it_ends() -> TestResult {
    let fake = FakeInstapaper::new();
    let down = ApiError::Network(RequestFailure::Connect(None));
    fake.fail_next(ApiError::Unauthorized);
    fake.fail_all(down.clone());
    assert_eq!(fake.me().await, Err(down.clone()));
    assert_eq!(fake.save_bookmark(&save(URL)).await, Err(down));
    assert!(fake.bookmarks().is_empty());

    // The script waited for the outage to end.
    fake.end_outage();
    assert_eq!(fake.me().await, Err(ApiError::Unauthorized));
    fake.me().await?;

    // Clearing the failures forgets the script too.
    fake.fail_next(ApiError::Unauthorized);
    fake.fail_all(ApiError::Server {
        status: 503,
        retry_after: None,
    });
    fake.clear_failures();
    fake.me().await?;
    Ok(())
}

#[tokio::test]
async fn a_test_sees_what_no_call_has_taken() -> TestResult {
    let fake = FakeInstapaper::new();
    assert_eq!(fake.unused_steps(), 0);
    fake.script([Step::Answer, Step::Fail(ApiError::NotFound)]);
    fake.script_on(Endpoint::Me, [Step::Answer]);
    fake.before_next(Endpoint::Me, |_| {});
    drop(fake.hold_next(Endpoint::Me));
    assert_eq!(fake.unused_steps(), 5);
    fake.me().await?;
    assert_eq!(fake.unused_steps(), 2);

    // An outage fails a call without a step, and another app takes none.
    fake.fail_all(ApiError::Server {
        status: 503,
        retry_after: None,
    });
    assert!(fake.list_tags().await.is_err());
    fake.other_app().list_tags().await?;
    assert_eq!(fake.unused_steps(), 2);
    fake.end_outage();
    fake.list_tags().await?;
    assert_eq!(fake.list_tags().await, Err(ApiError::NotFound));
    assert_eq!(fake.unused_steps(), 0);
    Ok(())
}

#[tokio::test]
async fn a_refused_change_of_another_app_counts_as_unused() -> TestResult {
    let fake = FakeInstapaper::new();
    let id = fake.add_bookmark(NewBookmark::url(URL));
    let missing = BookmarkId(999);
    fake.before_next(Endpoint::SyncBookmarks, move |app| {
        drop(app.delete_bookmark(missing));
    });
    fake.sync_bookmarks(&sync(fake.now(), 25, 0)).await?;
    // The hook ran, and deleted nothing.
    assert_eq!(fake.unused_steps(), 1);

    // So do the changes the API has no call for, and a refused upload.
    assert!(fake.remove_tag(TagId(999)).is_err());
    assert!(fake.rename_folder(FolderId(999), "A name").is_err());
    let app = fake.other_app();
    assert!(app
        .upload_bookmark(&upload("a.pdf", b"%PDF"))
        .await
        .is_err());
    assert_eq!(fake.unused_steps(), 4);

    // A change that happens does not, nor does a refused call of the client.
    app.delete_bookmark(id).await?;
    assert!(fake.delete_bookmark(id).await.is_err());
    assert_eq!(fake.unused_steps(), 4);
    Ok(())
}

#[tokio::test]
async fn a_lost_answer_still_applies_the_call() -> TestResult {
    let fake = FakeInstapaper::new();
    let timeout = ApiError::Network(RequestFailure::Timeout);
    fake.script_on(Endpoint::SaveBookmark, [Step::LoseAnswer(timeout.clone())]);
    assert_eq!(fake.save_bookmark(&save(URL)).await, Err(timeout));
    let saved = fake.bookmarks();
    assert_eq!(saved.len(), 1);
    // Sent again, the save finds the bookmark the lost one made.
    let again = fake.save_bookmark(&save(URL)).await?;
    assert_eq!(Some(again.id), saved.first().map(|bookmark| bookmark.id));
    Ok(())
}

#[tokio::test]
async fn another_apps_calls_are_neither_recorded_nor_failed() -> TestResult {
    let fake = FakeInstapaper::new();
    let app = fake.other_app();
    fake.fail_all(ApiError::Server {
        status: 503,
        retry_after: None,
    });
    fake.revoke_token(&Secret::new(FakeInstapaper::TOKEN));
    let saved = app.save_bookmark(&save(URL)).await?;
    assert_eq!(fake.bookmark(saved.id), Some(saved));
    // The rules hold for it too.
    assert!(is_bad_request(&app.like_bookmark(BookmarkId(999)).await));
    let notes = upload("notes.md", b"Text");
    let refused = app.upload_bookmark(&notes).await;
    assert_eq!(refused, Err(ApiError::PremiumRequired));
    let pdf = app.upload_bookmark(&upload("paper.pdf", b"%PDF")).await;
    assert_eq!(pdf, Err(ApiError::UnsupportedUpload));
    assert!(fake.calls().is_empty());
    Ok(())
}

#[tokio::test]
async fn a_hook_changes_the_account_between_two_pages() -> TestResult {
    let fake = FakeInstapaper::new();
    let since = mark(&fake);
    let [a, b, c] =
        ["a", "b", "c"].map(|name| fake.add_bookmark(NewBookmark::url(format!("{URL}/{name}"))));
    fake.script_on(Endpoint::LikeBookmark, [Step::Fail(ApiError::Unauthorized)]);

    // The first page is left alone; before the second, another app likes the
    // bookmark that would be in it.
    fake.before_next(Endpoint::SyncBookmarks, |_| {});
    fake.before_next(Endpoint::SyncBookmarks, move |app| {
        app.advance(Duration::from_secs(60));
        drop(app.like_bookmark(a));
    });
    let pages = pull(&fake, since, 2).await?;
    let read: Vec<Vec<BookmarkId>> = pages.iter().map(|page| ids(&page.bookmarks)).collect();
    // It went to the top, so this pull reads another one twice and misses it.
    assert_eq!(read, [vec![c, b], vec![b]]);
    assert_eq!(fake.calls().len(), 2);
    assert_eq!(fake.now(), at(120)?);

    // Each hook runs once, and the next pull, from the start of the last,
    // brings what that one missed.
    let next = pull(&fake, at(60)?, 2).await?;
    assert_eq!(next.first().map(|page| ids(&page.bookmarks)), Some(vec![a]));
    assert_eq!(fake.now(), at(120)?);
    Ok(())
}

#[tokio::test]
async fn a_hook_waits_for_its_own_endpoint() -> TestResult {
    let fake = FakeInstapaper::new();
    fake.before_next(Endpoint::ListTags, |app| {
        app.add_tag("Rust");
    });
    fake.list_folders().await?;
    assert!(fake.tags().is_empty());
    // It runs before the call it waits for is answered.
    assert_eq!(names(&fake.list_tags().await?), ["Rust"]);
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn a_held_answer_waits_for_the_test() -> TestResult {
    let fake = FakeInstapaper::new();
    let mut held = fake.hold_next(Endpoint::SaveBookmark);
    let client = fake.clone();
    let saving = tokio::spawn(async move { client.save_bookmark(&save(URL)).await });
    // Nothing ran the task yet, so the test waits for its call; asked again,
    // it answers at once.
    assert!(fake.calls().is_empty());
    held.arrived().await;
    held.arrived().await;
    // The server did the work, and other calls are answered meanwhile.
    assert_eq!(fake.list_bookmarks(&list(Section::Home)).await?.total, 1);
    assert!(!saving.is_finished());
    held.release();
    assert_eq!(
        fake.bookmark(saving.await??.id).map(|b| b.liked),
        Some(false)
    );

    // A caller may give up on it, and a hold that is dropped lets it go.
    let held = fake.hold_next(Endpoint::Me);
    let wait = Duration::from_secs(30);
    assert!(tokio::time::timeout(wait, fake.me()).await.is_err());
    drop(held);
    drop(fake.hold_next(Endpoint::Me));
    assert_eq!(tokio::time::timeout(wait, fake.me()).await??, fake.user());
    Ok(())
}

#[tokio::test]
async fn the_record_holds_every_call_in_order() -> TestResult {
    let fake = FakeInstapaper::new();
    let id = fake.add_bookmark(NewBookmark::url(URL));
    fake.add_folder("Recipes");
    assert!(fake.folders().len() == 1 && fake.bookmark(id).is_some());
    // Seeding and inspection are not calls.
    assert!(fake.calls().is_empty());

    fake.me().await?;
    fake.fail_next(ApiError::Server {
        status: 502,
        retry_after: None,
    });
    assert!(fake.list_tags().await.is_err());
    assert!(fake.like_bookmark(BookmarkId(999)).await.is_err());
    fake.move_bookmark(id, MoveTarget::Archive).await?;
    assert_eq!(
        fake.calls(),
        [
            Call::Me,
            Call::ListTags,
            Call::LikeBookmark(BookmarkId(999)),
            Call::MoveBookmark(id, MoveTarget::Archive),
        ]
    );
    assert_eq!(fake.calls_to(Endpoint::ListTags), [Call::ListTags]);
    fake.clear_calls();
    assert!(fake.calls().is_empty());
    Ok(())
}
