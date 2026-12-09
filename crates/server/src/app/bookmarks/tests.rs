//! The unit tests of the bookmark unfurl: what is fetched, and what is read of a page.

use super::*;

#[test]
fn validates_http_and_https_while_refusing_private_and_credentialed_urls() {
    assert!(parse_and_validate_url("https://example.com/docs#sec", Addresses::PublicOnly).is_ok());
    assert!(parse_and_validate_url("http://example.com/legacy", Addresses::PublicOnly).is_ok());
    for bad in [
        "ftp://example.com/",
        "javascript:alert(1)",
        "file:///etc/passwd",
        "https://user:pass@example.com/",
        "http://127.0.0.1/",
        "https://10.0.0.1/",
        "http://169.254.169.254/latest/meta-data/",
        "http://[::1]/",
        "https://[fe80::1]/",
        "http://0x7f.1/",
        "http://0177.0.0.1/",
    ] {
        assert!(
            matches!(
                parse_and_validate_url(bad, Addresses::PublicOnly),
                Err(UnfurlFailure::Refused(_))
            ),
            "expected refusal for {bad}"
        );
    }
}

#[test]
fn a_redirect_to_a_private_address_is_refused_before_it_is_followed() {
    let from = Url::parse("https://example.com/start").expect("a URL");
    for location in [
        "http://127.0.0.1/",
        "//10.0.0.1/internal",
        "http://169.254.169.254/latest/meta-data/",
        "https://[::ffff:127.0.0.1]/",
        "http://0x7f.1/",
        "http://user:pass@example.com/",
    ] {
        assert!(
            matches!(
                next_hop(&from, location, Addresses::PublicOnly),
                Err(UnfurlFailure::Refused(_))
            ),
            "a redirect to {location} must be refused"
        );
    }
    let next = next_hop(&from, "/elsewhere#part", Addresses::PublicOnly).expect("public");
    assert_eq!(next.as_str(), "https://example.com/elsewhere");
}

#[tokio::test]
async fn a_name_that_resolves_to_a_private_address_is_not_fetched() {
    // Every hop's name goes through the checked resolver: one whose answer holds a
    // non-public address is refused before any connection, the first hop or a later.
    for answer in ["10.0.0.5", "127.0.0.1", "169.254.169.254", "::1"] {
        let address: std::net::IpAddr = answer.parse().expect("an address");
        let resolver = CheckedResolver::answering(Addresses::PublicOnly, move |_| vec![address]);
        let client =
            BookmarkClient::resolving_with(resolver, Addresses::PublicOnly).expect("client");
        let url = Url::parse("http://intranet.example.com/").expect("a URL");
        let fetched = client.fetch_html(url).await;
        assert!(
            matches!(fetched, Err(UnfurlFailure::Refused(_))),
            "a name resolving to {answer} must be refused"
        );
    }
}

#[test]
fn a_blank_title_or_description_gives_the_next_source_its_turn() {
    let page = |head: &str| FetchedHtml {
        final_url: Url::parse("https://example.com/post").expect("a URL"),
        content_type: "text/html; charset=utf-8".to_owned(),
        body: format!("<html><head>{head}</head><body></body></html>").into_bytes(),
    };
    let read = extract_metadata(&page(
        "<meta property=\"og:title\" content=\"\"><title>The page</title>\
         <meta property=\"og:description\" content=\" \u{200b} \">\
         <meta name=\"description\" content=\"What it says\">",
    ));
    assert_eq!(read.title, "The page");
    assert_eq!(read.description, "What it says");
    let bare = extract_metadata(&page("<meta property=\"og:title\" content=\"  \">"));
    assert_eq!(bare.title, "example.com");
    assert_eq!(bare.description, "");
}
