//! The feeds the reader reads: RSS 2.0, Atom 1.0 and RSS 1.0, their entries' addresses
//! held to what the reader keeps, their text written as safe Markdown, at most 100 of
//! them, and no feed that declares a document type.

use std::fmt::Write as _;
use std::time::{Duration, Instant};

use fvoci_model::reader::FEED_ENTRIES_PER_REFRESH;
use reqwest::Url;

use super::super::feed::{NotFeed, parse};
use super::pages::assert_safe;

fn base() -> Url {
    Url::parse("https://blog.example/feed.xml").expect("a URL")
}

const RSS: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0" xmlns:content="http://purl.org/rss/1.0/modules/content/" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:atom="http://www.w3.org/2005/Atom">
<channel>
  <title>A &amp; B Blog</title>
  <link>https://blog.example/</link>
  <atom:link href="https://blog.example/feed.xml" rel="self" type="application/rss+xml"/>
  <image><title>Logo</title><url>https://blog.example/logo.png</url></image>
  <item>
    <title>Newest &lt;b&gt;post&lt;/b&gt;</title>
    <link>/posts/3</link>
    <description>A summary of the newest.</description>
    <content:encoded><![CDATA[<p>Full <b>text</b> with <a href="javascript:alert(1)">a trap</a>.</p><script>alert(2)</script>]]></content:encoded>
    <pubDate>Tue, 01 Dec 2026 17:30:00 +0900</pubDate>
    <dc:creator>Lee Writer</dc:creator>
  </item>
  <item>
    <title>By guid</title>
    <guid isPermaLink="true">https://blog.example/posts/2</guid>
    <description>&lt;p&gt;Escaped &lt;i&gt;HTML&lt;/i&gt; &amp;amp; entities&lt;/p&gt;</description>
  </item>
  <item>
    <title>A trap</title>
    <link>javascript:alert(3)</link>
  </item>
  <item>
    <link>https://blog.example/posts/1</link>
    <description>Untitled entry that has a summary for its title.</description>
  </item>
</channel>
</rss>"#;

#[test]
fn an_rss_feed_is_read_entry_by_entry() {
    let feed = parse(RSS, &base()).expect("a feed");
    assert_eq!(feed.title, "A & B Blog");
    assert_eq!(feed.site_url, "https://blog.example/");
    let urls: Vec<&str> = feed
        .entries
        .iter()
        .map(|entry| entry.url.as_str())
        .collect();
    assert_eq!(
        urls,
        [
            "https://blog.example/posts/3",
            "https://blog.example/posts/2",
            "https://blog.example/posts/1"
        ],
        "the trap is passed over"
    );
    let newest = &feed.entries[0];
    assert_eq!(newest.title, "Newest post");
    assert_eq!(newest.author, "Lee Writer");
    assert_eq!(newest.excerpt, "A summary of the newest.");
    assert_eq!(newest.published_at, Some(1_796_113_800_000));
    assert_eq!(newest.content_markdown, "Full **text** with a trap.");
    assert_eq!(newest.site_name, "A & B Blog");
    let by_guid = &feed.entries[1];
    assert_eq!(by_guid.content_markdown, "Escaped *HTML* \\& entities");
    assert_eq!(
        feed.entries[2].title,
        "Untitled entry that has a summary for its title."
    );
    for entry in &feed.entries {
        assert_safe(&entry.content_markdown);
    }
}

#[test]
fn an_atom_feed_is_read_by_its_links() {
    let atom = r#"<?xml version="1.0" encoding="utf-8"?>
<feed xmlns="http://www.w3.org/2005/Atom">
  <title type="text">Atom Notes</title>
  <link rel="self" href="https://notes.example/atom.xml"/>
  <link rel="alternate" href="https://notes.example/"/>
  <entry>
    <title type="html">Two &amp;lt; three</title>
    <link rel="replies" href="https://notes.example/1/comments"/>
    <link rel="alternate" type="text/html" href="https://notes.example/1"/>
    <id>tag:notes.example,2026:1</id>
    <published>2026-12-02T09:00:00+09:00</published>
    <author><name>Park Author</name></author>
    <summary type="html">&lt;p&gt;Short &lt;em&gt;summary&lt;/em&gt;&lt;/p&gt;</summary>
    <content type="xhtml"><div xmlns="http://www.w3.org/1999/xhtml"><p>Body text</p></div></content>
  </entry>
  <entry>
    <title>No address</title>
    <id>tag:notes.example,2026:2</id>
  </entry>
</feed>"#;
    let feed = parse(atom, &base()).expect("a feed");
    assert_eq!(feed.title, "Atom Notes");
    assert_eq!(feed.site_url, "https://notes.example/");
    assert_eq!(
        feed.entries.len(),
        1,
        "an entry without an address is passed over"
    );
    let entry = &feed.entries[0];
    assert_eq!(entry.url, "https://notes.example/1");
    assert_eq!(entry.title, "Two < three");
    assert_eq!(entry.author, "Park Author");
    assert_eq!(entry.excerpt, "Short summary");
    assert_eq!(entry.published_at, Some(1_796_169_600_000));
    assert_eq!(entry.content_markdown, "Body text");
}

#[test]
fn atom_author_source_and_xhtml_content_are_parsed_cleanly() {
    let atom = r#"<?xml version="1.0" encoding="utf-8"?>
<feed xmlns="http://www.w3.org/2005/Atom">
  <title>Real Feed</title>
  <link rel="alternate" href="https://notes.example/"/>
  <entry>
    <source>
      <title>Origin Feed</title>
      <link rel="alternate" href="https://origin.example/wrong"/>
      <author><name>Origin Author</name></author>
    </source>
    <title>Entry Title</title>
    <link rel="alternate" href="https://notes.example/real"/>
    <author>
      <name>Jane Doe</name>
      <email>jane@example.org</email>
      <uri>https://jane.example</uri>
    </author>
    <content type="xhtml"><div xmlns="http://www.w3.org/1999/xhtml"><p>One &lt;script&gt;.</p><p>Two <a href="https://ref.example/a">link</a>.</p></div></content>
  </entry>
</feed>"#;
    let feed = parse(atom, &base()).expect("a feed");
    assert_eq!(feed.entries.len(), 1);
    let entry = &feed.entries[0];
    assert_eq!(entry.title, "Entry Title");
    assert_eq!(entry.url, "https://notes.example/real");
    assert_eq!(entry.author, "Jane Doe");
    assert_eq!(
        entry.content_markdown,
        "One \\<script\\>.\n\nTwo [link](https://ref.example/a)."
    );
    assert_safe(&entry.content_markdown);

    let rss = r#"<?xml version="1.0"?>
<rss version="2.0"><channel><image><title>Logo</title></image><title>Chan</title>
<item><title>T</title><link>https://a.example/1</link><author>RSS Author</author></item>
</channel></rss>"#;
    let feed = parse(rss, &base()).expect("rss");
    assert_eq!(feed.title, "Chan");
    assert_eq!(feed.entries[0].author, "RSS Author");
}

#[test]
fn an_rdf_feed_is_read_too() {
    let rdf = r#"<?xml version="1.0"?>
<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns="http://purl.org/rss/1.0/">
  <channel rdf:about="https://old.example/"><title>Old</title><link>https://old.example/</link></channel>
  <item rdf:about="https://old.example/a"><title>A</title><link>https://old.example/a</link></item>
</rdf:RDF>"#;
    let feed = parse(rdf, &base()).expect("a feed");
    assert_eq!(feed.title, "Old");
    assert_eq!(feed.entries.len(), 1);
    assert_eq!(feed.entries[0].url, "https://old.example/a");
}

#[test]
fn what_is_no_feed_is_refused() {
    let laughs = r#"<?xml version="1.0"?>
<!DOCTYPE lolz [<!ENTITY lol "lol"><!ENTITY lol2 "&lol;&lol;&lol;&lol;">]>
<rss><channel><title>&lol2;</title></channel></rss>"#;
    assert_eq!(
        parse(laughs, &base()).map(|_| ()),
        Err(NotFeed::DocumentType)
    );
    let page = "<html><head><title>A page</title></head><body></body></html>";
    assert_eq!(parse(page, &base()).map(|_| ()), Err(NotFeed::Root));
    let broken = parse("not xml at all <", &base()).map(|_| ());
    assert!(
        matches!(broken, Err(NotFeed::Root | NotFeed::Malformed)),
        "{broken:?}"
    );
    let unknown = "<rss><channel><item><title>&unknown; kept</title><link>https://a.example/</link></item></channel></rss>";
    let feed = parse(unknown, &base()).expect("an entity of its own is left out");
    assert_eq!(feed.entries[0].title, "kept");
}

#[test]
fn at_most_a_hundred_entries_are_read() {
    let items = (0..150).fold(String::new(), |mut items, n| {
        write!(
            items,
            "<item><title>{n}</title><link>https://many.example/{n}</link></item>"
        )
        .expect("a String is written");
        items
    });
    let rss = format!("<rss><channel><title>Many</title>{items}</channel></rss>");
    let feed = parse(&rss, &base()).expect("a feed");
    assert_eq!(feed.entries.len(), FEED_ENTRIES_PER_REFRESH);
    assert_eq!(feed.entries[0].title, "0", "in the order of the feed");
}

/// Each entry's text holds a tag of ever more attributes, which costs the parser the
/// square of its size: read each for a time of its own, a hundred would take minutes.
#[test]
fn the_entries_of_a_feed_are_read_within_one_time_together() {
    let tag = (0..10_000).fold(String::new(), |mut tag, i| {
        write!(tag, " a{i}=1").expect("a String is written");
        tag
    });
    let items = (0..100).fold(String::new(), |mut items, n| {
        write!(
            items,
            "<item><title>{n}</title><link>https://heavy.example/{n}</link>\
             <description>&lt;p{tag}&gt;words&lt;/p&gt;</description></item>"
        )
        .expect("a String is written");
        items
    });
    let rss = format!("<rss><channel><title>Heavy</title>{items}</channel></rss>");
    let started = Instant::now();
    let feed = parse(&rss, &base()).expect("a feed");
    let took = started.elapsed();
    assert!(took < Duration::from_secs(10), "read in {took:?}");
    assert_eq!(
        feed.entries.len(),
        FEED_ENTRIES_PER_REFRESH,
        "every entry is kept, read or not"
    );
}
