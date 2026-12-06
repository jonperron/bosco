//! Turns a fetched body into a feed title and items with `feed-rs` (RSS 0.9 to 2.0, Atom, JSON
//! Feed). Feed content is untrusted: every text is reduced to plain text (tags dropped, entities
//! decoded, control characters removed) and capped, and a link is kept only when it resolves to
//! an absolute http or https URL, so the page can render it as a link without a `javascript:`.

use feed_rs::model::{Entry, Text};
use time::OffsetDateTime;
use url::Url;

/// The longest summary kept, in characters.
pub const SUMMARY_MAX: usize = 2000;
/// The longest feed title kept (the title a manager may also set).
pub const TITLE_MAX: usize = 200;
/// The longest item title and guid kept.
const ITEM_TITLE_MAX: usize = 500;
const GUID_MAX: usize = 2000;
const LINK_MAX: usize = 2000;
/// Items kept per feed: a body holding more keeps its newest.
pub const ITEMS_MAX: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedItem {
    pub guid: String,
    pub title: String,
    pub link: Option<String>,
    pub published_at: Option<OffsetDateTime>,
    pub summary: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedFeed {
    pub title: Option<String>,
    pub items: Vec<ParsedItem>,
}

/// The body is no feed `feed-rs` reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NotAFeed;

/// Parses `body`, fetched from `base` (relative links resolve against it). Entries without a
/// guid or a link are skipped: nothing would tell them apart on the next fetch.
pub fn parse(body: &[u8], base: &str) -> Result<ParsedFeed, NotAFeed> {
    let base = Url::parse(base).ok();
    let feed = feed_rs::parser::Builder::new()
        // The spec's guid: the entry's own id, else its link; `feed-rs` would invent one.
        .id_generator(|links, _title, _uri| {
            links
                .first()
                .map(|link| link.href.clone())
                .unwrap_or_default()
        })
        .build()
        .parse(body)
        .map_err(|_| NotAFeed)?;
    let mut items: Vec<ParsedItem> = feed
        .entries
        .iter()
        .filter_map(|entry| item(entry, base.as_ref()))
        .collect();
    // Newest first, undated last, as the list shows them; then keep the cap.
    items.sort_by(|a, b| b.published_at.cmp(&a.published_at));
    items.truncate(ITEMS_MAX);
    Ok(ParsedFeed {
        title: feed
            .title
            .as_ref()
            .map(|title| capped(&text(title), TITLE_MAX))
            .filter(|title| !title.is_empty()),
        items,
    })
}

fn item(entry: &Entry, base: Option<&Url>) -> Option<ParsedItem> {
    let guid = capped(&plain(&entry.id), GUID_MAX);
    if guid.is_empty() {
        return None;
    }
    // The article is the `alternate` link (Atom's default relation); `self` points at the feed.
    let alternate =
        |link: &&feed_rs::model::Link| link.rel.as_deref().is_none_or(|rel| rel == "alternate");
    let link = entry
        .links
        .iter()
        .filter(alternate)
        .find_map(|link| web_link(&link.href, base))
        .or_else(|| {
            let other = |link: &&feed_rs::model::Link| link.rel.as_deref() != Some("self");
            entry
                .links
                .iter()
                .filter(other)
                .find_map(|link| web_link(&link.href, base))
        });
    let summary = entry
        .summary
        .as_ref()
        .map(text)
        .filter(|summary| !summary.is_empty())
        .or_else(|| {
            let content = entry.content.as_ref()?.body.as_deref()?;
            Some(plain(&strip_html(content)))
        })
        .unwrap_or_default();
    let title = entry
        .title
        .as_ref()
        .map(text)
        .filter(|title| !title.is_empty())
        .unwrap_or_else(|| guid.clone());
    Some(ParsedItem {
        guid,
        title: capped(&title, ITEM_TITLE_MAX),
        link,
        published_at: entry
            .published
            .as_ref()
            .or(entry.updated.as_ref())
            .and_then(|at| OffsetDateTime::from_unix_timestamp(at.timestamp().as_second()).ok()),
        summary: capped(&summary, SUMMARY_MAX),
    })
}

/// An absolute http or https URL, at most [`LINK_MAX`] long, or nothing.
fn web_link(href: &str, base: Option<&Url>) -> Option<String> {
    let url = match base {
        Some(base) => base.join(href.trim()).ok()?,
        None => Url::parse(href.trim()).ok()?,
    };
    let kept = matches!(url.scheme(), "http" | "https") && url.as_str().len() <= LINK_MAX;
    kept.then(|| url.to_string())
}

/// A feed text as plain text: HTML ones lose their markup.
fn text(text: &Text) -> String {
    match text.content_type.subty().as_str().contains("html") {
        true => plain(&strip_html(&text.content)),
        false => plain(&text.content),
    }
}

/// Whitespace runs folded to one space, control characters (NUL included, which Postgres text
/// refuses) dropped, trimmed.
fn plain(raw: &str) -> String {
    raw.split(|c: char| c.is_whitespace() || c.is_control())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn capped(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

/// The text of an HTML fragment: tags, comments and the content of `script` and `style`
/// dropped, block tags turned into spaces, entities decoded. Not a sanitizer: the result is
/// shown as text, never as HTML.
pub fn strip_html(html: &str) -> String {
    // Lowercased once (ASCII keeps the offsets): searching it per tag would be quadratic.
    let lower = html.to_ascii_lowercase();
    let mut out = String::with_capacity(html.len());
    let mut at = 0;
    while let Some(start) = lower
        .get(at..)
        .and_then(|rest| rest.find('<'))
        .map(|i| at + i)
    {
        out.push_str(&decode_entities(html.get(at..start).unwrap_or_default()));
        let tag = lower.get(start..).unwrap_or_default();
        let end = if tag.starts_with("<!--") {
            tag.find("-->").map(|end| end + 3)
        } else if let Some(name) = ["<script", "<style"]
            .into_iter()
            .find(|name| tag.starts_with(name))
        {
            let close = format!("</{}", name.trim_start_matches('<'));
            tag.find(&close)
                .and_then(|close| Some(close + tag.get(close..)?.find('>')? + 1))
        } else {
            tag.find('>').map(|end| end + 1)
        };
        // An unclosed tag runs to the end: nothing after it is text.
        let Some(end) = end else {
            return out;
        };
        out.push(' ');
        at = start + end;
    }
    out.push_str(&decode_entities(html.get(at..).unwrap_or_default()));
    out
}

/// Named entities common in feeds, and numeric ones; an unknown one stays as written.
fn decode_entities(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('&') {
        out.push_str(rest.get(..start).unwrap_or_default());
        let entity = rest.get(start..).unwrap_or_default();
        let decoded = entity
            // Looked for in the next bytes only, so a run of bare `&` stays linear.
            .get(
                1..entity
                    .bytes()
                    .take(11)
                    .position(|byte| byte == b';')
                    .unwrap_or(0),
            )
            .and_then(|name| {
                let char = match name {
                    "amp" => '&',
                    "lt" => '<',
                    "gt" => '>',
                    "quot" => '"',
                    "apos" => '\'',
                    "nbsp" => ' ',
                    _ => {
                        let code = match name.strip_prefix("#x").or(name.strip_prefix("#X")) {
                            Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                            None => name.strip_prefix('#')?.parse().ok()?,
                        };
                        char::from_u32(code)?
                    }
                };
                Some((char, name.len() + 2))
            });
        match decoded {
            Some((char, length)) => {
                out.push(char);
                rest = entity.get(length..).unwrap_or_default();
            }
            None => {
                out.push('&');
                rest = entity.get(1..).unwrap_or_default();
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const RSS: &str = r#"<?xml version="1.0"?>
<rss version="2.0"><channel><title>Example &amp; Co</title>
<item><guid>a-1</guid><title>First</title><link>/posts/1</link>
<pubDate>Mon, 30 Nov 2026 10:00:00 GMT</pubDate>
<description>&lt;p&gt;Hello &lt;b&gt;world&lt;/b&gt;&lt;script&gt;alert(1)&lt;/script&gt;&amp;amp; more&lt;/p&gt;</description></item>
<item><title>No guid</title><link>https://example.test/2</link></item>
<item><title>Nothing to key on</title></item>
<item><guid>js</guid><title>Bad link</title><link>javascript:alert(1)</link></item>
</channel></rss>"#;

    #[test]
    fn an_rss_feed_gives_plain_text_items_keyed_by_guid_or_link() {
        let feed = parse(RSS.as_bytes(), "https://example.test/feed.xml").unwrap();
        assert_eq!(feed.title.as_deref(), Some("Example & Co"), "feed title");
        let guids: Vec<&str> = feed.items.iter().map(|item| item.guid.as_str()).collect();
        assert_eq!(
            guids,
            ["a-1", "https://example.test/2", "js"],
            "dated first, the link as guid, unkeyed skipped"
        );
        let first = &feed.items[0];
        assert_eq!(first.summary, "Hello world & more", "summary stripped");
        assert_eq!(
            first.link.as_deref(),
            Some("https://example.test/posts/1"),
            "relative link resolved"
        );
        assert!(first.published_at.is_some(), "published");
        assert_eq!(feed.items[2].link, None, "a javascript: link is dropped");
    }

    #[test]
    fn an_atom_entry_links_to_its_alternate_not_to_self() {
        let atom = r#"<feed xmlns="http://www.w3.org/2005/Atom"><title>A</title>
<entry><id>urn:1</id><title>T</title><updated>2026-12-01T00:00:00Z</updated>
<link rel="self" href="https://example.test/api/1"/>
<link rel="alternate" href="https://example.test/posts/1"/></entry></feed>"#;
        let feed = parse(atom.as_bytes(), "https://example.test/").unwrap();
        assert_eq!(
            feed.items[0].link.as_deref(),
            Some("https://example.test/posts/1")
        );
    }

    #[test]
    fn atom_and_json_feeds_parse_and_garbage_does_not() {
        let atom = r#"<feed xmlns="http://www.w3.org/2005/Atom"><title type="html">A &lt;i&gt;b&lt;/i&gt;</title>
<entry><id>urn:1</id><title>T</title><updated>2026-12-01T00:00:00Z</updated>
<content type="html">&lt;div&gt;Body&lt;/div&gt;</content></entry></feed>"#;
        let feed = parse(atom.as_bytes(), "https://example.test/").unwrap();
        assert_eq!(feed.title.as_deref(), Some("A b"), "atom html title");
        assert_eq!(feed.items[0].summary, "Body", "content when no summary");
        let json = r#"{"version":"https://jsonfeed.org/version/1.1","title":"J",
            "items":[{"id":"j1","content_text":"x","url":"https://example.test/j1"}]}"#;
        assert_eq!(
            parse(json.as_bytes(), "https://example.test/")
                .unwrap()
                .items
                .len(),
            1
        );
        assert_eq!(
            parse(b"<html><body>hi</body></html>", "https://e.test/"),
            Err(NotAFeed)
        );
    }

    #[test]
    fn texts_are_capped_and_cleaned() {
        let long = format!("<p>{}</p>", "a".repeat(SUMMARY_MAX + 50));
        assert_eq!(strip_html(&long).trim().chars().count(), SUMMARY_MAX + 50);
        assert_eq!(
            capped(&plain(&strip_html(&long)), SUMMARY_MAX).len(),
            SUMMARY_MAX
        );
        assert_eq!(plain("a\u{0}\n\t b"), "a b", "control characters and runs");
        assert_eq!(
            plain(&strip_html(
                "x<style>p{}</style>y<!-- c -->z<br/>&#65;&#x42;&bogus; &"
            )),
            "x y z AB&bogus; &"
        );
        assert_eq!(strip_html("before<a href="), "before", "unclosed tag");
        assert_eq!(
            plain(&strip_html("a<SCRIPT>x</Script>b")),
            "a b",
            "any case"
        );
    }

    #[test]
    fn hostile_markup_under_the_fetch_cap_strips_in_linear_time() {
        let cap = 2 * 1024 * 1024;
        let started = std::time::Instant::now();
        for unit in ["<script></script>", "&&&&&&&&", "<style>", "<!--", "<b>"] {
            let body = unit.repeat(cap / unit.len());
            strip_html(&body);
        }
        assert!(started.elapsed().as_secs() < 10, "{:?}", started.elapsed());
    }
}
