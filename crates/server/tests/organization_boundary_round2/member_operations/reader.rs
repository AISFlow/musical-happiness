//! What the member keeps in the reader of their workspace, from a site on a loopback
//! port: two clipped pages, the second for the sweep to delete, the site's feed, and a
//! highlight of the first page, whose routes come after the second's in the contract.

use serde_json::{Value, json};

use super::super::common::Client;
use super::text;

/// The member's reader.
pub(super) struct ReaderFixtures {
    site: String,
    pub(super) feed: String,
    /// The page whose highlight the routes of highlights name.
    item: String,
    /// The page the other routes of an item name, which the sweep deletes.
    spare: String,
    pub(super) highlight: String,
}

impl ReaderFixtures {
    /// The member clips two pages of `site`, subscribes to its feed, and highlights the
    /// first page.
    pub(super) async fn kept_by(member: &Client, at: &str, site: &str, name: &str) -> Self {
        let clip = |page: &str| {
            let url = format!("{site}/article/{name}-{page}");
            async move {
                let clipped = member
                    .post(&format!("{at}/reader/clips"), &json!({"url": url}))
                    .await
                    .value();
                text(&clipped["item"], "id")
            }
        };
        let item = clip("kept").await;
        let spare = clip("spare").await;
        let feed = member
            .post(
                &format!("{at}/reader/feeds"),
                &json!({"url": format!("{site}/feed.xml")}),
            )
            .await
            .value();
        let highlight = member
            .post(
                &format!("{at}/reader/items/{item}/highlights"),
                &json!({"quoteText": "A calm paragraph", "startOffset": 0, "endOffset": 16}),
            )
            .await
            .value();
        Self {
            site: site.to_owned(),
            feed: text(&feed, "id"),
            item,
            spare,
            highlight: text(&highlight, "id"),
        }
    }

    /// The item `template` names.
    pub(super) fn item_of(&self, template: &str) -> &str {
        if template.contains("/highlights") {
            &self.item
        } else {
            &self.spare
        }
    }

    /// The body the member sends `operation` of the reader, and `{}` for any other.
    pub(super) fn body(&self, operation: &str) -> Value {
        match operation {
            "clipReaderUrl" | "unfurlBookmark" => {
                json!({"url": format!("{}/article/swept", self.site)})
            }
            "createReaderFeed" => json!({"url": format!("{}/feed.xml", self.site)}),
            "patchReaderFeed" => json!({"title": "A renamed feed"}),
            "patchReaderItem" => json!({"isRead": true, "tags": ["swept"]}),
            "createReaderHighlight" => {
                json!({"quoteText": "Another", "startOffset": 20, "endOffset": 27})
            }
            "patchReaderHighlight" => json!({"note": "a note", "color": "green"}),
            "createReaderHighlightCard" => json!({"cardKind": "qa"}),
            _ => json!({}),
        }
    }
}
