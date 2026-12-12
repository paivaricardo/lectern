// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The addresses of a page. Every one that reaches the Markdown passes
//! here: resolved against the page's own address, and only on the web or,
//! for a link, by mail.

use url::Url;

pub(super) struct Links<'a> {
    /// The address the page came from, if it has one.
    pub(super) base: Option<&'a Url>,
}

impl Links<'_> {
    /// The absolute `http` or `https` address `written` stands for.
    pub(super) fn web(&self, written: &str) -> Option<Url> {
        self.resolve(written)
            .filter(|url| matches!(url.scheme(), "http" | "https"))
    }

    /// The same for a link, which may also be of mail.
    pub(super) fn link(&self, written: &str) -> Option<Url> {
        self.resolve(written)
            .filter(|url| matches!(url.scheme(), "http" | "https" | "mailto"))
    }

    fn resolve(&self, written: &str) -> Option<Url> {
        let written = written.trim();
        if written.is_empty() {
            return None;
        }
        match self.base {
            Some(base) => base.join(written).ok(),
            None if written.starts_with("//") => Url::parse(&format!("https:{written}")).ok(),
            None => Url::parse(written).ok(),
        }
    }

    /// The name of the place in this page that `written` points to, decoded,
    /// whether the page writes it alone (`#note`) or after its own address.
    pub(super) fn fragment(&self, written: &str) -> Option<String> {
        let written = written.trim();
        let fragment = if let Some(fragment) = written.strip_prefix('#') {
            fragment.to_owned()
        } else {
            let mut url = self.resolve(written)?;
            let fragment = url.fragment()?.to_owned();
            let mut base = self.base?.clone();
            url.set_fragment(None);
            base.set_fragment(None);
            (url == base).then_some(fragment)?
        };
        Some(percent_decoded(&fragment)).filter(|fragment| !fragment.is_empty())
    }
}

/// `text` with its `%xx` read, when they spell UTF-8; as it is otherwise.
pub(super) fn percent_decoded(text: &str) -> String {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let Some((&first, after)) = rest.split_first() {
        let digit = |at: usize| char::from(*after.get(at)?).to_digit(16);
        let escaped = || u8::try_from(digit(0)? * 16 + digit(1)?).ok();
        if let Some(byte) = (first == b'%').then(escaped).flatten() {
            bytes.push(byte);
            rest = &after[2..];
        } else {
            bytes.push(first);
            rest = after;
        }
    }
    String::from_utf8(bytes).unwrap_or_else(|_| text.to_owned())
}

#[cfg(test)]
mod tests {
    use super::{percent_decoded, Links};
    use url::Url;

    #[test]
    fn resolves_against_the_page() {
        let base = Url::parse("https://example.com/blog/post?id=1#top").unwrap();
        let links = Links { base: Some(&base) };
        for (written, url) in [
            ("../a b.png", "https://example.com/a%20b.png"),
            ("//cdn.example.com/a", "https://cdn.example.com/a"),
            ("?id=2", "https://example.com/blog/post?id=2"),
            (" http://example.org ", "http://example.org/"),
        ] {
            assert_eq!(links.web(written).unwrap().as_str(), url);
        }
        for written in ["", "  ", "javascript:a()", "data:,a", "blob:x", "http://[a"] {
            assert_eq!(links.web(written), None, "{written}");
            assert_eq!(links.link(written), None, "{written}");
        }
        assert_eq!(links.web("mailto:a@example.com"), None);
        assert!(links.link("mailto:a@example.com").is_some());
    }

    #[test]
    fn without_a_base_only_whole_addresses_resolve() {
        let links = Links { base: None };
        assert_eq!(links.web("/a"), None);
        assert_eq!(
            links.web("//example.com/a").unwrap().as_str(),
            "https://example.com/a"
        );
        assert!(links.web("https://example.com/").is_some());
        assert_eq!(links.fragment("#a"), Some("a".into()));
    }

    #[test]
    fn finds_the_places_of_the_same_page() {
        let base = Url::parse("https://example.com/post").unwrap();
        let links = Links { base: Some(&base) };
        for (written, fragment) in [
            ("#n-1", Some("n-1")),
            ("https://example.com/post#n%C3%A3o", Some("não")),
            ("/post#n:1", Some("n:1")),
            (" #n", Some("n")),
            ("#n ", Some("n")),
            ("#", None),
            ("/post", None),
            ("/other#n-1", None),
        ] {
            assert_eq!(links.fragment(written).as_deref(), fragment, "{written}");
        }
    }

    #[test]
    fn decodes_only_what_spells_utf_8() {
        assert_eq!(percent_decoded("a%20b%C3%A9"), "a bé");
        assert_eq!(percent_decoded("100%, %zz, %"), "100%, %zz, %");
        assert_eq!(percent_decoded("%ff"), "%ff");
        assert_eq!(percent_decoded("%+4 %4"), "%+4 %4");
    }
}
