//! What the reader keeps of a page: its article and what it says of itself, and Markdown
//! that holds no HTML and no link but to `http` or `https`, however the page is written.

use pulldown_cmark::{Event, Options, Parser, Tag};
use reqwest::Url;

use super::super::article::{Article, article};
use super::super::dom;

/// Asserts that `markdown`, read by a CommonMark reader with every extension, has no
/// HTML in it and links or shows images only at `http` or `https` addresses.
pub(super) fn assert_safe(markdown: &str) {
    for event in Parser::new_ext(markdown, Options::all()) {
        match event {
            Event::Html(html) | Event::InlineHtml(html) => {
                panic!("HTML {html:?} in {markdown:?}");
            }
            Event::Start(Tag::Link { dest_url, .. } | Tag::Image { dest_url, .. }) => {
                let url = Url::parse(&dest_url).expect("an absolute address");
                assert!(matches!(url.scheme(), "http" | "https"), "{dest_url} in {markdown:?}");
            }
            _ => {}
        }
    }
}

fn read(html: &str) -> Article {
    let url = Url::parse("https://news.example/2026/story?id=1").expect("a URL");
    article(dom::parse(html), &url)
}

const STORY: &str = r#"<!doctype html><html><head>
<title>Fallback title | News</title>
<meta property="og:title" content="The calm reader">
<meta property="og:site_name" content="Example News">
<meta name="author" content="Kim Reader">
<meta name="description" content="Why a quiet page reads better.">
<meta property="article:published_time" content="2026-11-30T09:00:00+09:00">
<link rel="canonical" href="/2026/the-calm-reader#top">
<style>body { color: red }</style>
<script>window.evil = 1</script>
</head><body>
<nav class="menu"><a href="/">Home</a> <a href="/world">World</a></nav>
<div id="sidebar" class="sidebar"><p>Subscribe to our newsletter, it is great, really great.</p></div>
<article class="post-content">
<h1>The calm reader</h1>
<p>Reading is better without noise, without banners, and without anything that moves.</p>
<p>A second paragraph, long enough to score, with a <a href="https://ref.example/a">link</a>, and commas, too.</p>
<pre><code>let x = `tick`;</code></pre>
<ul><li>first point</li><li>second point</li></ul>
<blockquote><p>A quoted line that matters.</p></blockquote>
<img src="/pic.png" alt="A picture" onerror="alert(1)">
<iframe src="https://ads.example/frame"></iframe>
</article>
<div class="comments"><p>First comment! This is a comment that should not be in the article.</p></div>
<footer><p>Copyright notice that is long enough to be a paragraph of text.</p></footer>
</body></html>"#;

#[test]
fn the_article_and_what_the_page_says_of_itself_are_kept() {
    let kept = read(STORY);
    assert_eq!(kept.title, "The calm reader");
    assert_eq!(kept.site_name, "Example News");
    assert_eq!(kept.author, "Kim Reader");
    assert_eq!(kept.excerpt, "Why a quiet page reads better.");
    assert_eq!(kept.published_at, Some(1_795_996_800_000));
    assert_eq!(kept.canonical_url.as_deref(), Some("https://news.example/2026/the-calm-reader"));
    let markdown = &kept.markdown;
    assert!(markdown.contains("# The calm reader"), "{markdown}");
    assert!(markdown.contains("Reading is better without noise"), "{markdown}");
    assert!(markdown.contains("[link](https://ref.example/a)"), "{markdown}");
    assert!(markdown.contains("```\nlet x = `tick`;\n```"), "{markdown}");
    assert!(markdown.contains("- first point\n- second point"), "{markdown}");
    assert!(markdown.contains("> A quoted line that matters."), "{markdown}");
    assert!(markdown.contains("![A picture](https://news.example/pic.png)"), "{markdown}");
    for gone in ["Home", "newsletter", "First comment", "Copyright", "evil", "color: red", "ads.example"] {
        assert!(!markdown.contains(gone), "{gone} in {markdown}");
    }
    assert_safe(markdown);
    assert_eq!(kept.reading_minutes, 1);
}

#[test]
fn hostile_markup_is_text_and_hostile_links_are_not_links() {
    let hostile = r#"<html><body><article>
<p>Click <a href="JaVaScRiPt:alert(1)">here</a> and <a href="java&#x09;script:alert(2)">there</a>
and <a href="&#106;avascript:alert(3)">this</a> and <a href=" javascript:alert(4)">that</a>
and <a href="data:text/html,&lt;script&gt;alert(5)&lt;/script&gt;">data</a>,
and <a href="vbscript:msgbox(6)">vb</a>, long enough to be the article of the page.</p>
<p>Text that looks like Markdown: [x](javascript:alert(7)) and ![y](javascript:alert(8))
and &lt;script&gt;alert(9)&lt;/script&gt; and &lt;img src=x onerror=alert(10)&gt; too.</p>
<pre>[x](javascript:alert(11)) <img src=x onerror=alert(12)> ``` ```` </pre>
<p><img src="javascript:alert(13)" alt="bad"><img src="https://ok.example/a b)c.png" alt="ok"></p>
<p><a href="https://ok.example/a b)c(d">parens</a> <a href="https://ok.example/x">a [bracket] **star**</a></p>
<svg><script>alert(14)</script><a href="javascript:alert(15)">svg</a></svg>
<math><mi xlink:href="javascript:alert(16)">m</mi></math>
<object data="javascript:alert(17)"></object><embed src="javascript:alert(18)">
<form action="javascript:alert(19)"><input value="x"><button>go</button></form>
<p onclick="alert(20)" style="x">Handlers go with the element's other attributes.</p>
<table><tr><th>a|b</th><th>c</th></tr><tr><td><a href="javascript:alert(21)">cell</a></td><td>d</td></tr></table>
<p>1. not a list, - not an item, # not a heading</p>
<p>- a dash first</p><p>12) a number first</p><p>&gt; not a quote</p>
</article></body></html>"#;
    let markdown = read(hostile).markdown;
    assert_safe(&markdown);
    for word in ["here", "there", "this", "that", "data", "vb", "cell"] {
        assert!(markdown.contains(word), "{word} stays as text in {markdown}");
    }
    assert!(!markdown.contains("alert(14)") && !markdown.contains("svg"), "{markdown}");
    assert!(!markdown.contains("alert(17)") && !markdown.contains("go"), "{markdown}");
    assert!(markdown.contains("(https://ok.example/a%20b%29c%28d)"), "{markdown}");
    assert!(markdown.contains("![ok](https://ok.example/a%20b%29c.png)"), "{markdown}");
    assert!(markdown.contains("\\<script\\>"), "{markdown}");
    assert!(markdown.contains("`````"), "a fence longer than the runs of backticks: {markdown}");
    assert!(markdown.contains("| a\\|b | c |"), "{markdown}");
    assert!(markdown.contains("\n\\- a dash first"), "{markdown}");
    assert!(markdown.contains("\n12\\) a number first"), "{markdown}");
    let plain: String = Parser::new(&markdown)
        .filter_map(|event| match event {
            Event::Text(text) | Event::Code(text) => Some(text.into_string()),
            _ => None,
        })
        .collect();
    assert!(plain.contains("[x](javascript:alert(7))"), "the page's own text: {plain}");
    assert!(plain.contains("<script>alert(9)</script>"), "as text: {plain}");
}

#[test]
fn a_deep_or_large_page_costs_no_more_than_its_bytes() {
    let deep = format!("{}<p>deep text that is long enough to count</p>{}", "<div>".repeat(50_000), "</div>".repeat(50_000));
    let kept = read(&deep);
    assert!(kept.markdown.contains("deep text"), "{}", kept.markdown.len());
    let wide = "<p>x</p>".repeat(300_000);
    let kept = read(&wide);
    assert!(kept.markdown.chars().count() <= fvoci_model::reader::CONTENT_MAX_CHARS);
    assert_safe(&kept.markdown);
}

#[test]
fn a_page_without_an_article_keeps_its_body_and_its_host_as_title() {
    let kept = read("<html><body><div>Short.</div></body></html>");
    assert_eq!(kept.title, "news.example");
    assert_eq!(kept.site_name, "news.example");
    assert_eq!(kept.markdown, "Short.");
    assert_eq!(kept.canonical_url, None);
}
