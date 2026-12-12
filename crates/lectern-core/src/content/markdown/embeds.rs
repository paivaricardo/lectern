// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The videos a page shows in the player of another site. A frame is never
//! kept; when its address is that of a known player, what stays is the
//! address of the page where a person watches the same video.

use url::Url;

/// A video on another site.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Embed {
    /// The page to watch it on.
    pub(super) page: String,
    /// The site's own name.
    pub(super) site: &'static str,
}

/// The video that the player at `address` shows, if it is a player of
/// `YouTube` or Vimeo. Their hosts are matched whole: an address that only
/// looks like one of theirs is none.
pub(super) fn embed(address: &Url) -> Option<Embed> {
    if !matches!(address.scheme(), "http" | "https") || address.port().is_some() {
        return None;
    }
    let path: Vec<&str> = address
        .path_segments()?
        .filter(|segment| !segment.is_empty())
        .collect();
    match (address.host_str()?, path.as_slice()) {
        (
            "youtube.com" | "www.youtube.com" | "youtube-nocookie.com" | "www.youtube-nocookie.com",
            ["embed", id],
        ) => {
            // Players of a playlist and of a channel, not of a video.
            if matches!(*id, "videoseries" | "live_stream") || !is_name(id) {
                return None;
            }
            let start = parameter(address, "start")
                .and_then(|seconds| seconds.parse::<u32>().ok())
                .filter(|&seconds| seconds > 0)
                .map_or_else(String::new, |seconds| format!("&t={seconds}s"));
            Some(Embed {
                page: format!("https://www.youtube.com/watch?v={id}{start}"),
                site: "YouTube",
            })
        }
        ("player.vimeo.com", ["video", id]) if id.bytes().all(|byte| byte.is_ascii_digit()) => {
            // Without its hash, an unlisted video is not found.
            let hash = parameter(address, "h")
                .filter(|hash| is_name(hash))
                .map_or_else(String::new, |hash| format!("/{hash}"));
            Some(Embed {
                page: format!("https://vimeo.com/{id}{hash}"),
                site: "Vimeo",
            })
        }
        _ => None,
    }
}

fn parameter(address: &Url, name: &str) -> Option<String> {
    address
        .query_pairs()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.into_owned())
}

/// Whether `text` is made as the identifiers of these sites are.
fn is_name(text: &str) -> bool {
    !text.is_empty()
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(address: &str) -> Option<String> {
        embed(&Url::parse(address).unwrap()).map(|embed| embed.page)
    }

    #[test]
    fn a_player_gives_the_page_of_its_video() {
        for (player, expected) in [
            (
                "https://www.youtube.com/embed/aB3_-xYz012",
                "https://www.youtube.com/watch?v=aB3_-xYz012",
            ),
            (
                "http://youtube.com/embed/aB3_-xYz012/?rel=0&start=95&autoplay=1",
                "https://www.youtube.com/watch?v=aB3_-xYz012&t=95s",
            ),
            (
                "https://www.youtube-nocookie.com/embed/aB3_-xYz012?start=0",
                "https://www.youtube.com/watch?v=aB3_-xYz012",
            ),
            (
                "https://youtube-nocookie.com/embed/aB3_-xYz012?start=1m",
                "https://www.youtube.com/watch?v=aB3_-xYz012",
            ),
            (
                "https://player.vimeo.com/video/123456789?dnt=1",
                "https://vimeo.com/123456789",
            ),
            (
                "https://player.vimeo.com/video/123456789?h=0a1b2c3d4e&title=0",
                "https://vimeo.com/123456789/0a1b2c3d4e",
            ),
            (
                "https://player.vimeo.com/video/123456789?h=",
                "https://vimeo.com/123456789",
            ),
            (
                "https://player.vimeo.com/video/123456789?h=..%2Fa",
                "https://vimeo.com/123456789",
            ),
        ] {
            assert_eq!(page(player).as_deref(), Some(expected), "{player}");
        }
    }

    #[test]
    fn what_only_looks_like_a_player_is_none() {
        for address in [
            "https://www.youtube.com.example.com/embed/aB3_-xYz012",
            "https://www.youtube.com@example.com/embed/aB3_-xYz012",
            "https://example.com/www.youtube.com/embed/aB3_-xYz012",
            "https://example.com/embed/aB3_-xYz012?host=www.youtube.com",
            "https://notyoutube.com/embed/aB3_-xYz012",
            "https://evil.www.youtube.com/embed/aB3_-xYz012",
            "https://www.youtube.com./embed/aB3_-xYz012",
            "https://www.youtube.com:8443/embed/aB3_-xYz012",
            "https://www.y\u{43e}utube.com/embed/aB3_-xYz012",
            "https://www.youtube.co/embed/aB3_-xYz012",
            "https://vimeo.com.example.com/video/123456789",
            "https://player.vimeo.com.example.com/video/123456789",
            "https://playervimeo.com/video/123456789",
            "ftp://www.youtube.com/embed/aB3_-xYz012",
            // The right host, and no video.
            "https://www.youtube.com/embed/",
            "https://www.youtube.com/embed/videoseries?list=PL012",
            "https://www.youtube.com/embed/live_stream?channel=UC012",
            "https://www.youtube.com/embed/aB3%26list=x",
            "https://www.youtube.com/embed/aB3/more",
            "https://www.youtube.com/subscribe_embed?channel=UC012",
            "https://player.vimeo.com/video/12a",
            "https://player.vimeo.com/external/123456789.hd.mp4",
        ] {
            assert_eq!(page(address), None, "{address}");
        }
    }
}
