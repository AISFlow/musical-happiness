//! A bibliography through the hub: EndNote XML and `.enw` into the importer's library,
//! private to them, deduplicated by DOI on a second import; a document type refused with
//! nothing stored.

use serde_json::json;

use super::{commit, count_rows, inspect, upload};
use crate::common::{Setup, TEST_WS};

/// An EndNote 20 export: a journal article in `<style>` runs (DOI, volume, issue, pages,
/// abstract, keywords) and a book without them.
pub(crate) const ENDNOTE_XML: &str = r#"<?xml version="1.0" encoding="UTF-8" ?><xml><records><record><database name="My Library.enl" path="C:\My Library.enl">My Library.enl</database><source-app name="EndNote" version="20.6">EndNote</source-app><rec-number>1</rec-number><ref-type name="Journal Article">17</ref-type><contributors><authors><author><style face="normal" font="default" size="100%">LeCun, Yann</style></author><author><style face="normal" font="default" size="100%">Bengio, Yoshua</style></author></authors></contributors><titles><title><style face="normal" font="default" size="100%">Deep learning</style></title><secondary-title><style face="normal" font="default" size="100%">Nature</style></secondary-title></titles><periodical><full-title><style face="normal" font="default" size="100%">Nature</style></full-title></periodical><pages><style face="normal" font="default" size="100%">436-444</style></pages><volume><style face="normal" font="default" size="100%">521</style></volume><number><style face="normal" font="default" size="100%">7553</style></number><keywords><keyword><style face="normal" font="default" size="100%">neural networks</style></keyword></keywords><dates><year><style face="normal" font="default" size="100%">2015</style></year></dates><electronic-resource-num><style face="normal" font="default" size="100%">10.1038/nature14539</style></electronic-resource-num><abstract><style face="normal" font="default" size="100%">Deep learning allows computational models.</style></abstract></record><record><ref-type name="Book">6</ref-type><contributors><authors><author>김철수</author></authors></contributors><titles><title>한국어 정보 검색</title></titles><dates><year>2024</year></dates></record></records></xml>"#;

/// The same journal article as EndNote's tagged export writes it, and another.
pub(crate) const ENW: &str = "%0 Journal Article\n%A LeCun, Yann\n%T Deep learning\n%J Nature\n%V 521\n%D 2015\n%R 10.1038/nature14539\n\n%0 Conference Proceedings\n%A Vaswani, Ashish\n%T Attention Is All You Need\n%B NeurIPS\n%D 2017\n";

#[tokio::test]
async fn endnote_xml_lands_in_the_importers_library_and_a_second_import_merges_by_doi() {
    let ts = Setup::native().start().await.init_basic().await;
    let upload_id = upload(&ts.client, "My Library.xml", ENDNOTE_XML.as_bytes()).await;
    let inspected = inspect(&ts.client, &upload_id).await.value();
    assert_eq!(inspected["sourceProduct"], "EndNote (XML)");
    assert_eq!(inspected["targetModules"], json!(["library"]));
    assert_eq!(inspected["estimatedItems"], 2);
    let notices = inspected["warnings"].to_string();
    assert!(
        notices.contains("abstract") && notices.contains("keywords"),
        "{notices}"
    );

    let committed = commit(&ts.client, &json!({ "uploadId": upload_id }))
        .await
        .value();
    assert_eq!(
        committed["summary"]["imported"]["references"], 2,
        "{committed}"
    );
    assert_eq!(committed["createdContainers"], json!([]));
    let listed = ts
        .client
        .get(&format!("{TEST_WS}/library/items?scope=mine"))
        .await
        .value();
    let text = listed.to_string();
    assert!(
        text.contains("Deep learning") && text.contains("한국어 정보 검색"),
        "{text}"
    );
    assert!(text.contains("Nature, 521(7553), 436-444"), "{text}");
    let before = count_rows(&ts, "library_items").await;

    // The tagged export of the same article updates the item its DOI names.
    let again = upload(&ts.client, "again.enw", ENW.as_bytes()).await;
    let committed = commit(&ts.client, &json!({ "uploadId": again }))
        .await
        .value();
    assert_eq!(committed["summary"]["imported"]["references"], 2);
    assert_eq!(
        count_rows(&ts, "library_items").await,
        before + 1,
        "only the new record is added"
    );

    // A member of the workspace does not see the importer's own items.
    let peer = ts.add_user("peer").await;
    let theirs = peer
        .get(&format!("{TEST_WS}/library/items?scope=all"))
        .await;
    theirs.check_ok();
    let theirs = theirs.value();
    assert!(!theirs.to_string().contains("Deep learning"), "{theirs}");
    ts.teardown().await;
}

#[tokio::test]
async fn a_bibliography_with_a_document_type_is_refused_and_stores_nothing() {
    let ts = Setup::native().start().await.init_basic().await;
    let xxe = r#"<?xml version="1.0"?><!DOCTYPE xml [<!ENTITY e SYSTEM "file:///etc/passwd">]><xml><records><record><titles><title>&e;</title></titles></record></records></xml>"#;
    let before = count_rows(&ts, "library_items").await;
    let upload_id = upload(&ts.client, "evil.xml", xxe.as_bytes()).await;
    let refused = inspect(&ts.client, &upload_id).await;
    refused.check_bad_request();
    assert!(
        refused.error_message().contains("document type"),
        "{}",
        refused.error_message()
    );
    commit(&ts.client, &json!({ "uploadId": upload_id }))
        .await
        .check_bad_request();
    assert_eq!(count_rows(&ts, "library_items").await, before);
    ts.teardown().await;
}

#[tokio::test]
async fn the_library_import_reads_endnote_xml_and_enw_too() {
    let ts = Setup::native().start().await.init_basic().await;
    for (format, body) in [("endnote", ENDNOTE_XML), ("enw", ENW)] {
        let response = crate::common::Client::send(
            ts.client
                .request(
                    reqwest::Method::POST,
                    &format!("{TEST_WS}/library/import/bibliography?format={format}"),
                )
                .header("Content-Type", "text/plain")
                .body(body.to_owned()),
        )
        .await;
        let value = response.value();
        assert!(
            value["imported"].as_u64().unwrap_or(0) + value["updated"].as_u64().unwrap_or(0) >= 2,
            "{format}: {value}"
        );
    }
    ts.teardown().await;
}

#[tokio::test]
async fn two_enw_records_whose_generated_keys_meet_are_two_items_the_second_with_a_free_key() {
    let ts = Setup::native().start().await.init_basic().await;
    // One author, year and first title word: one generated key; two DOIs: two papers.
    let enw = "%0 Journal Article\n%A LeCun, Yann\n%T Deep learning\n%D 2015\n%R 10.1038/nature14539\n\n%0 Journal Article\n%A LeCun, Yann\n%T Deep networks revisited\n%D 2015\n%R 10.5555/deep-networks\n";
    let upload_id = upload(&ts.client, "lecun.enw", enw.as_bytes()).await;
    let committed = commit(&ts.client, &json!({ "uploadId": upload_id }))
        .await
        .value();
    assert_eq!(
        committed["summary"]["imported"]["references"], 2,
        "{committed}"
    );
    let listed = ts
        .client
        .get(&format!("{TEST_WS}/library/items?scope=mine"))
        .await
        .value();
    let mut keys: Vec<String> = listed["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| item["citekey"].as_str().map(str::to_owned))
        .collect();
    keys.sort();
    assert_eq!(keys, ["lecun2015deep", "lecun2015deep-b"], "{listed}");
    ts.teardown().await;
}

#[tokio::test]
async fn two_works_without_a_doi_whose_generated_keys_meet_are_two_items_from_enw_and_ris() {
    let ts = Setup::native().start().await.init_basic().await;
    // One author, year and first title word: one generated key; no DOI and no key of
    // the source's: only the title tells the two works apart.
    let enw = "%0 Journal Article\n%A LeCun, Yann\n%T Deep learning\n%D 2015\n\n%0 Journal Article\n%A LeCun, Yann\n%T Deep networks revisited\n%D 2015\n";
    let ris = "TY  - JOUR\nAU  - Hinton, Geoffrey\nTI  - Capsule networks\nPY  - 2017\nER  -\nTY  - JOUR\nAU  - Hinton, Geoffrey\nTI  - Capsule routing revisited\nPY  - 2017\nER  -\n";
    for (name, text) in [("lecun.enw", enw), ("hinton.ris", ris)] {
        let upload_id = upload(&ts.client, name, text.as_bytes()).await;
        let committed = commit(&ts.client, &json!({ "uploadId": upload_id }))
            .await
            .value();
        assert_eq!(
            committed["summary"]["imported"]["references"], 2,
            "{name}: {committed}"
        );
    }
    let before = items_of(&ts).await;
    let keys: Vec<&str> = before.iter().map(|(key, _)| key.as_str()).collect();
    assert_eq!(
        keys,
        [
            "hinton2017capsule",
            "hinton2017capsule-b",
            "lecun2015deep",
            "lecun2015deep-b"
        ],
        "a key of its own each"
    );
    let mut titles: Vec<&str> = before.iter().map(|(_, title)| title.as_str()).collect();
    titles.sort_unstable();
    assert_eq!(
        titles,
        [
            "Capsule networks",
            "Capsule routing revisited",
            "Deep learning",
            "Deep networks revisited"
        ]
    );
    // The same file again updates both works, adding none, each keeping its key.
    let upload_id = upload(&ts.client, "hinton.ris", ris.as_bytes()).await;
    commit(&ts.client, &json!({ "uploadId": upload_id })).await;
    assert_eq!(items_of(&ts).await, before);
    ts.teardown().await;
}

#[tokio::test]
async fn a_key_a_source_gives_never_takes_the_item_of_a_key_generated_from_enw_ris_or_bibtex() {
    let ts = Setup::native().start().await.init_basic().await;
    // Three works with no DOI and no key of their source's: each key is generated.
    let generated = "TY  - JOUR\nAU  - LeCun, Yann\nTI  - Deep learning\nPY  - 2015\nER  -\n\
                     TY  - JOUR\nAU  - Hinton, Geoffrey\nTI  - Capsule networks\nPY  - 2017\nER  -\n\
                     TY  - JOUR\nAU  - Bengio, Yoshua\nTI  - Learning deep architectures\nPY  - 2009\nER  -\n";
    let upload_id = upload(&ts.client, "generated.ris", generated.as_bytes()).await;
    commit(&ts.client, &json!({ "uploadId": upload_id })).await;
    // Other works, each giving one of those keys as its own: EndNote's `%F`, RIS's
    // `ID` and BibTeX's key.
    let given = [
        (
            "given.enw",
            "%0 Journal Article\n%A Schmidhuber, Jurgen\n%T Deep learning in neural networks\n%D 2015\n%F lecun2015deep\n",
        ),
        (
            "given.ris",
            "TY  - JOUR\nAU  - Sabour, Sara\nTI  - Dynamic routing between capsules\nPY  - 2017\nID  - hinton2017capsule\nER  -\n",
        ),
        (
            "given.bib",
            "@article{bengio2009learning,\n  title = {Greedy layer-wise training},\n  author = {Lamblin, Pascal},\n  year = {2009}\n}\n",
        ),
    ];
    for (name, text) in given {
        let upload_id = upload(&ts.client, name, text.as_bytes()).await;
        let committed = commit(&ts.client, &json!({ "uploadId": upload_id }))
            .await
            .value();
        assert_eq!(
            committed["summary"]["imported"]["references"], 1,
            "{name}: an item of its own: {committed}"
        );
    }
    let before = items_of(&ts).await;
    assert_eq!(
        before,
        [
            ("bengio2009learning", "Learning deep architectures"),
            ("bengio2009learning-b", "Greedy layer-wise training"),
            ("hinton2017capsule", "Capsule networks"),
            ("hinton2017capsule-b", "Dynamic routing between capsules"),
            ("lecun2015deep", "Deep learning"),
            ("lecun2015deep-b", "Deep learning in neural networks"),
        ]
        .map(|(key, title)| (key.to_owned(), title.to_owned())),
        "the generated keys' items keep their titles; the given keys, taken, are settled"
    );
    // Each file again updates its own item and adds none.
    for (name, text) in given {
        let upload_id = upload(&ts.client, name, text.as_bytes()).await;
        commit(&ts.client, &json!({ "uploadId": upload_id })).await;
    }
    assert_eq!(items_of(&ts).await, before, "the same files again");
    ts.teardown().await;
}

/// The member's library items as (citekey, title), by citekey.
async fn items_of(ts: &crate::common::TestServer) -> Vec<(String, String)> {
    let listed = ts
        .client
        .get(&format!("{TEST_WS}/library/items?scope=mine"))
        .await
        .value();
    let mut items: Vec<(String, String)> = listed["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| {
            Some((
                item["citekey"].as_str()?.to_owned(),
                item["title"].as_str()?.to_owned(),
            ))
        })
        .collect();
    items.sort();
    items
}
