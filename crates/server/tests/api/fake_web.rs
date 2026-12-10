//! A web site on a loopback port for the reader: articles, a feed, and the pages that
//! try what the reader must refuse. It records every path it is asked for, so that a
//! test sees what was never fetched.
#![allow(
    dead_code,
    reason = "the parity tests of organizations use a part of it, the API tests all"
)]

use std::fmt::Write as _;
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::extract::State as Shared;
use axum::http::{StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

/// The site.
pub(crate) struct FakeWeb {
    /// Its address, `http://127.0.0.1:<port>`.
    pub(crate) url: String,
    asked: Arc<Mutex<Vec<String>>>,
    serving: JoinHandle<()>,
}

impl FakeWeb {
    pub(crate) async fn start() -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.expect("a port");
        let url = format!("http://{}", listener.local_addr().expect("its address"));
        let asked = Arc::new(Mutex::new(Vec::new()));
        let router = Router::new()
            .fallback(answer)
            .with_state((Arc::clone(&asked), url.clone()));
        let serving = tokio::spawn(async move {
            let _ = axum::serve(listener, router).await;
        });
        Self {
            url,
            asked,
            serving,
        }
    }

    /// The address of `path` on the site.
    pub(crate) fn at(&self, path: &str) -> String {
        format!("{}{path}", self.url)
    }

    /// The paths asked for, in order.
    pub(crate) fn asked(&self) -> Vec<String> {
        self.asked.lock().expect("the record").clone()
    }
}

impl Drop for FakeWeb {
    fn drop(&mut self) {
        self.serving.abort();
    }
}

/// An article titled `title`, with a script, a handler and a link that must not stay.
pub(crate) fn article(title: &str) -> String {
    format!(
        "<!doctype html><html><head><title>{title}</title>\
         <meta property=\"og:site_name\" content=\"Fake Web\">\
         <script>document.title = 'owned'</script></head><body>\
         <nav><a href=\"/\">Home</a></nav><article><h1>{title}</h1>\
         <p onclick=\"alert(1)\">A calm paragraph about {title}, long enough to be read, \
         with words, commas, and a <a href=\"javascript:alert(2)\">trap</a>.</p>\
         <p>Another paragraph that says more about {title}, so that the article is the \
         part of the page worth keeping.</p></article></body></html>"
    )
}

/// A feed of three entries, the newest first.
fn feed(url: &str) -> String {
    let entries = (1..=3).rev().fold(String::new(), |mut entries, n| {
        write!(
            entries,
            "<item><title>Entry {n}</title><link>{url}/posts/{n}</link>\
             <description>&lt;p&gt;Entry {n} says &lt;b&gt;hello&lt;/b&gt;&lt;/p&gt;</description>\
             <pubDate>Tue, 0{n} Dec 2026 09:00:00 +0900</pubDate></item>"
        )
        .expect("a String is written");
        entries
    });
    format!(
        "<?xml version=\"1.0\"?><rss version=\"2.0\"><channel><title>Fake Feed</title>\
         <link>{url}/</link>{entries}</channel></rss>"
    )
}

async fn answer(
    Shared((asked, url)): Shared<(Arc<Mutex<Vec<String>>>, String)>,
    uri: Uri,
) -> Response {
    let path = uri.path().to_owned();
    asked.lock().expect("the record").push(path.clone());
    let html =
        |body: String| ([(header::CONTENT_TYPE, "text/html; charset=utf-8")], body).into_response();
    match path.as_str() {
        "/feed.xml" => {
            ([(header::CONTENT_TYPE, "application/rss+xml")], feed(&url)).into_response()
        }
        "/slow-feed.xml" => {
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            ([(header::CONTENT_TYPE, "application/rss+xml")], feed(&url)).into_response()
        }
        path if path.starts_with("/feed-")
            && std::path::Path::new(path)
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("xml")) =>
        {
            ([(header::CONTENT_TYPE, "application/rss+xml")], feed(&url)).into_response()
        }
        "/to-private" => redirect("http://10.0.0.1/secret"),
        "/to-metadata" => redirect("http://169.254.169.254/latest/meta-data/"),
        "/to-credentials" => {
            redirect(&format!("{url}/article/x").replace("http://", "http://user:pass@"))
        }
        "/slow" => {
            tokio::time::sleep(std::time::Duration::from_secs(30)).await;
            html(article("Late"))
        }
        "/missing" => StatusCode::NOT_FOUND.into_response(),
        "/image.png" => ([(header::CONTENT_TYPE, "image/png")], vec![0_u8; 16]).into_response(),
        "/hop-0" => redirect(&format!("{url}/hop-1")),
        "/hop-1" => redirect(&format!("{url}/hop-2")),
        "/hop-2" => redirect(&format!("{url}/hop-3")),
        "/hop-3" => redirect(&format!("{url}/bookmark/rich")),
        "/too-big" => html(format!(
            "<!doctype html><html><head><title>Huge</title></head><body>{}</body></html>",
            "x".repeat(1_060_000)
        )),
        "/bookmark/rich" => html(
            "<!doctype html><html><head><title>Fallback Title</title>\
             <meta property=\"og:title\" content=\"  Rich   OG\nTitle\u{202E}  \">\
             <meta property=\"og:description\" content=\"Clean summary without tracking.\">\
             <meta property=\"og:site_name\" content=\"Example Docs\">\
             <meta property=\"og:image\" content=\"https://tracker.thirdparty.invalid/pixel.png\">\
             <link rel=\"icon\" href=\"https://tracker.thirdparty.invalid/favicon.ico\">\
             <link rel=\"canonical\" href=\"https://spoofed.bank.invalid/phish\">\
             </head><body><p>Hello</p></body></html>"
                .to_owned(),
        ),
        path if path.starts_with("/article/") || path.starts_with("/posts/") => {
            html(article(path.rsplit('/').next().unwrap_or("page")))
        }
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

fn redirect(to: &str) -> Response {
    (StatusCode::FOUND, [(header::LOCATION, to.to_owned())]).into_response()
}
