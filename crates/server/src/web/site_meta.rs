//! The page that starts the web app, and that page for a published site (`/s/{slug}`,
//! `/s/{slug}/{pageId}`) with the site's title and description in its head, so that
//! link previews and search engines read them without running the app.
//!
//! What the site says goes into the page escaped, as text and as attribute values. A
//! site that does not let search engines index it is `noindex, nofollow` in the page
//! and in `X-Robots-Tag`; one that does says `index, follow`, which the server's
//! default `noindex` (`send_robots_tag`) leaves as it is. An address that opens no site
//! is the page as any other path gets it, with 404, and counts against the client's
//! address as a public link's reads do; a page that is not the site's is the site's
//! page with 404, where the app says so, and one that could not be read, with 503.

use std::sync::Arc;

use axum::Router;
use axum::extract::rejection::PathRejection;
use axum::extract::{Extension, Path, State};
use axum::http::header::{
    CACHE_CONTROL, CONTENT_SECURITY_POLICY, CONTENT_TYPE, X_CONTENT_TYPE_OPTIONS, X_FRAME_OPTIONS,
};
use axum::http::{HeaderName, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;

use super::{BASE_URL_PLACEHOLDER, WebRoot};
use crate::app::{App, OpenedSite};
use crate::client_address::ClientAddress;

/// The `X-Robots-Tag` response header.
const X_ROBOTS_TAG: HeaderName = HeaderName::from_static("x-robots-tag");

/// What a site that is not indexed says to search engines.
const NOT_INDEXED: &str = "noindex, nofollow";

/// What a site that is indexed says to search engines.
const INDEXED: &str = "index, follow";

/// What the head of a site's page says of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct SiteHead {
    /// The page's title: the page's or the card's, then the site's.
    title: String,
    /// What the site says of itself.
    description: String,
    /// Whether search engines may index it.
    indexed: bool,
}

/// The routes of a site's page, for the web app's router.
pub(super) fn routes(app: &App) -> Router<Arc<WebRoot>> {
    Router::new()
        .route("/s/{slug}", get(handle_site))
        .route("/s/{slug}/{pageId}", get(handle_site))
        .layer(Extension(app.clone()))
}

/// The page of a site, or of a page of it, with its head.
async fn handle_site(
    State(web): State<Arc<WebRoot>>,
    Extension(app): Extension<App>,
    params: Result<Path<Vec<(String, String)>>, PathRejection>,
    client: Option<Extension<ClientAddress>>,
) -> Response {
    let address = client.and_then(|Extension(address)| address.0);
    // A path that is no text names no site.
    let params = params.map_or_default(|Path(params)| params);
    let param = |name: &str| {
        params
            .iter()
            .find(|(key, _)| key == name)
            .map_or("", |(_, value)| value.as_str())
    };
    if app.shared_reads().admit(address).is_err() {
        return web.render_index(None, StatusCode::TOO_MANY_REQUESTS).await;
    }
    let opened = match app.enter_public_site(param("slug")).await {
        Ok(Some(opened)) => opened,
        Ok(None) => {
            app.shared_reads().failed(address);
            return web.render_index(None, StatusCode::NOT_FOUND).await;
        }
        Err(error) => {
            tracing::error!(%error, "the site of a page could not be looked up");
            return web
                .render_index(None, StatusCode::SERVICE_UNAVAILABLE)
                .await;
        }
    };
    let (head, status) = head_of(&opened, param("pageId")).await;
    web.render_index(Some(&head), status).await
}

/// What the head of the page of `opened` says, for the page or the card `page_id` of
/// it if there is one, and the status it is answered with: 404 for a page that is not
/// the site's, 503 where that could not be read.
async fn head_of(opened: &OpenedSite, page_id: &str) -> (SiteHead, StatusCode) {
    let site_title = opened.title().await.unwrap_or_else(|error| {
        tracing::warn!(%error, "the title of a site could not be read");
        opened.site.site_title.clone()
    });
    let mut status = StatusCode::OK;
    let page_title = match page_id {
        "" => None,
        page_id => match opened.page_title(page_id).await {
            Ok(title) => Some(title),
            // A page that is not the site's has no title here: the app tells the reader so.
            Err(error) if error.status() == StatusCode::NOT_FOUND.as_u16() => {
                status = StatusCode::NOT_FOUND;
                None
            }
            // Whether it is the site's is not known: not a page to keep as it is.
            Err(error) => {
                tracing::warn!(%error, "the title of a page of a site could not be read");
                status = StatusCode::SERVICE_UNAVAILABLE;
                None
            }
        },
    };
    let head = SiteHead {
        title: match page_title {
            Some(page) if !page.trim().is_empty() => format!("{page} · {site_title}"),
            _ => site_title,
        },
        description: opened.site.site_description.clone(),
        indexed: opened.site.allow_indexing,
    };
    (head, status)
}

impl WebRoot {
    /// `index.html` with the base URL filled in, and with `head` in its head when it is
    /// a site's, answered with `status`.
    ///
    /// The file and `csp.json` are read on every request, so a new build of the web app
    /// is picked up without a restart, and the response must be revalidated by caches.
    pub(super) async fn render_index(
        &self,
        head: Option<&SiteHead>,
        status: StatusCode,
    ) -> Response {
        let template = match tokio::fs::read_to_string(self.root.join("index.html")).await {
            Ok(template) => template,
            Err(error) => {
                tracing::error!(%error, root = %self.root.display(), "unable to serve the index.html file");
                return StatusCode::INTERNAL_SERVER_ERROR.into_response();
            }
        };
        let csp = self.index_csp_header().await;
        let mut html = template.replace(BASE_URL_PLACEHOLDER, &self.base_url);
        if let Some(head) = head {
            html = with_head(&html, head);
        }
        let mut response = (
            status,
            [
                (
                    CONTENT_TYPE,
                    HeaderValue::from_static("text/html; charset=utf-8"),
                ),
                (CACHE_CONTROL, HeaderValue::from_static("no-cache")),
                (X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff")),
                (X_FRAME_OPTIONS, HeaderValue::from_static("DENY")),
                (CONTENT_SECURITY_POLICY, csp),
            ],
            html,
        )
            .into_response();
        if let Some(head) = head {
            let robots = if head.indexed { INDEXED } else { NOT_INDEXED };
            response
                .headers_mut()
                .insert(X_ROBOTS_TAG, HeaderValue::from_static(robots));
        }
        response
    }
}

/// `html` with its title as `head` says, and the site's description, its Open Graph
/// title and description, and its robots rule before the end of its head.
fn with_head(html: &str, head: &SiteHead) -> String {
    let title = escaped(&head.title);
    let description = escaped(&head.description);
    let robots = if head.indexed { INDEXED } else { NOT_INDEXED };
    let described = if description.is_empty() {
        String::new()
    } else {
        format!(
            "<meta name=\"description\" content=\"{description}\" />\
             <meta property=\"og:description\" content=\"{description}\" />"
        )
    };
    let tags = format!(
        "<meta property=\"og:type\" content=\"website\" />\
         <meta property=\"og:title\" content=\"{title}\" />\
         <meta name=\"robots\" content=\"{robots}\" />{described}"
    );
    let titled = match (html.find("<title>"), html.find("</title>")) {
        (Some(start), Some(end)) if start < end => format!(
            "{}<title>{title}</title>{}",
            &html[..start],
            &html[end + "</title>".len()..]
        ),
        _ => html.replacen("</head>", &format!("<title>{title}</title></head>"), 1),
    };
    titled.replacen("</head>", &format!("{tags}</head>"), 1)
}

/// `text` as HTML text and as the value of a quoted attribute.
fn escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c if c.is_control() => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHELL: &str = "<html><head><meta charset=\"UTF-8\" /><title>fvoci</title></head>\
                         <body></body></html>";

    #[test]
    fn what_a_site_says_goes_into_the_head_escaped() {
        let head = SiteHead {
            title: "\"><script>alert(1)</script>".to_owned(),
            description: "Tom & Jerry's <b>notes</b>".to_owned(),
            indexed: false,
        };
        let html = with_head(SHELL, &head);
        assert!(!html.contains("<script>"), "{html}");
        assert!(!html.contains("<b>"), "{html}");
        assert_eq!(html.matches("<title>").count(), 1, "one title: {html}");
        assert!(
            html.contains("<title>&quot;&gt;&lt;script&gt;alert(1)&lt;/script&gt;</title>"),
            "{html}"
        );
        assert!(
            html.contains("content=\"Tom &amp; Jerry&#39;s &lt;b&gt;notes&lt;/b&gt;\""),
            "{html}"
        );
        assert!(html.contains("<meta name=\"robots\" content=\"noindex, nofollow\" />"));
        assert!(html.ends_with("</head><body></body></html>"), "{html}");
    }

    #[test]
    fn an_indexed_site_without_a_description_says_so() {
        let head = SiteHead {
            title: "Handbook".to_owned(),
            description: String::new(),
            indexed: true,
        };
        let html = with_head(SHELL, &head);
        assert!(html.contains("<meta name=\"robots\" content=\"index, follow\" />"));
        assert!(!html.contains("name=\"description\""), "{html}");
        assert!(html.contains("<title>Handbook</title>"), "{html}");
    }
}
