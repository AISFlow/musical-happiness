//! Positive parity for Wave 25B Paper RAG library, search, page reads, DOI/arXiv ingest,
//! bibliography import, visibility, card/block citations, and Lab Citation Backlinks.

use axum::Router;
use axum::http::header::CONTENT_TYPE;
use axum::routing::get;
use fvoci_server::app::PaperRemoteOverride;
use fvoci_server::egress::Addresses;
use serde_json::json;
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

use super::{Case, with_query};
use crate::common::TestServer;

fn minimal_pdf_one_page(text: &str) -> Vec<u8> {
    let escaped = text
        .replace('\\', "\\\\")
        .replace('(', "\\(")
        .replace(')', "\\)");
    let content = format!("BT /F1 12 Tf 72 720 Td ({escaped}) Tj ET\n");
    let mut pdf = b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n".to_vec();
    let objects: Vec<Vec<u8>> = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [4 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>"
            .to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 3 0 R >> >> /Contents 5 0 R >>".to_vec(),
        format!(
            "<< /Length {} >>\nstream\n{}\nendstream",
            content.len(),
            content
        )
        .into_bytes(),
    ];
    let mut offsets = vec![0_usize];
    for (idx, body) in objects.iter().enumerate() {
        offsets.push(pdf.len());
        pdf.extend_from_slice(format!("{} 0 obj\n", idx + 1).as_bytes());
        pdf.extend_from_slice(body);
        pdf.extend_from_slice(b"\nendobj\n");
    }
    let xref = pdf.len();
    pdf.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", offsets.len()).as_bytes());
    for off in offsets.iter().skip(1) {
        pdf.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
    }
    pdf.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            offsets.len()
        )
        .as_bytes(),
    );
    pdf
}

async fn start_mock_arxiv() -> (String, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind mock");
    let addr = listener.local_addr().expect("mock addr");
    let base = format!("http://{addr}");
    let pdf_url = format!("{base}/pdf/2401.00001.pdf");
    let atom = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<feed xmlns="http://www.w3.org/2005/Atom">
  <entry>
    <id>http://arxiv.org/abs/2401.00001v1</id>
    <published>2026-01-15T00:00:00Z</published>
    <title>Parity Arxiv secret Quantum Retrieval</title>
    <author><name>Minsoo Kim</name></author>
    <link title="pdf" href="{pdf_url}" rel="related" type="application/pdf"/>
  </entry>
</feed>"#
    );
    let pdf_bytes = minimal_pdf_one_page("Parity secret Quantum Retrieval Page One");
    let router = Router::new()
        .route(
            "/api/query",
            get(move || {
                let body = atom.clone();
                async move { ([(CONTENT_TYPE, "application/atom+xml")], body) }
            }),
        )
        .route(
            "/pdf/2401.00001.pdf",
            get(move || {
                let bytes = pdf_bytes.clone();
                async move { ([(CONTENT_TYPE, "application/pdf")], bytes) }
            }),
        );
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    (base, handle)
}

pub(super) async fn exercise(case: &mut Case, server: &TestServer) {
    let (mock_base, mock_handle) = start_mock_arxiv().await;
    server
        .app
        .set_paper_remote_override(Some(PaperRemoteOverride {
            crossref_base: mock_base.clone(),
            arxiv_api_base: mock_base.clone(),
            arxiv_pdf_base: mock_base,
            allowed_hosts: vec!["127.0.0.1".to_owned()],
            addresses: Addresses::Any,
        }));

    let ingested = case
        .run(
            "ingestPaperIdentifier",
            &[],
            json!({"identifier": "arXiv:2401.00001", "visibility": "owner"}),
        )
        .await
        .value();
    server.app.set_paper_remote_override(None);
    mock_handle.abort();

    let item_key = ingested["item"]["itemKey"]
        .as_str()
        .expect("ingested itemKey")
        .to_owned();
    let _ = case.remember(&ingested["item"], "davNodeId");

    for _ in 0..80 {
        let _ = fvoci_server::app::tend_paper_ingest(&server.app, &CancellationToken::new()).await;
        let detail = case
            .send(
                "getLibraryItemDetail",
                case.request("getLibraryItemDetail", &[("itemKey", &item_key)]),
            )
            .await
            .value();
        if detail["item"]["ingestStatus"].as_str() == Some("done") {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }

    let bib = format!(
        "@article{{paritybib2026,\n  title = {{{} Bibliography Paper}},\n  author = {{Park, Jiyoon}},\n  year = {{2026}},\n  doi = {{10.1000/parity-bib}}\n}}\n",
        case.label
    );
    let bib_req = with_query(
        case.request("importBibliography", &[])
            .header("Content-Type", "text/plain; charset=utf-8")
            .body(bib),
        "format",
        "bibtex",
    );
    case.send("importBibliography", bib_req).await;

    case.present("listLibraryItems", &[], &item_key).await;
    case.run(
        "batchUpdateLibraryVisibility",
        &[],
        json!({
            "items": [{"libraryId": "users/1", "itemKey": item_key}],
            "visibility": "workspace"
        }),
    )
    .await;

    let detail = case
        .present("getLibraryItemDetail", &[("itemKey", &item_key)], &item_key)
        .await
        .value();
    let dav_node_id = case.remember(&detail["item"], "davNodeId");

    let search_resp = case.present("searchLibraryPapers", &[], "Quantum").await;
    assert!(
        search_resp.text().contains("Parity secret Quantum"),
        "paper search must hit indexed page: {}",
        search_resp.text()
    );

    let pages_req = with_query(
        with_query(
            with_query(case.request("readLibraryPages", &[]), "itemKey", &item_key),
            "fromPage",
            "1",
        ),
        "toPage",
        "1",
    );
    let pages_resp = case.send("readLibraryPages", pages_req).await;
    assert!(
        pages_resp
            .text()
            .contains("Parity secret Quantum Retrieval"),
        "readLibraryPages must return extracted text: {}",
        pages_resp.text()
    );

    exercise_similar(case, &item_key).await;

    case.run(
        "downloadLibraryFile",
        &[("davNodeId", &dav_node_id)],
        json!({}),
    )
    .await;
    exercise_citations(case, &item_key, &detail["item"]).await;
}

/// The papers like the item `item_key`, asked by it.
async fn exercise_similar(case: &mut Case, item_key: &str) {
    let similar_req = with_query(
        case.request("listSimilarLibraryPapers", &[]),
        "itemKey",
        item_key,
    );
    let similar_resp = case.send("listSimilarLibraryPapers", similar_req).await;
    assert!(
        similar_resp.text().contains("\"vectors\""),
        "listSimilarLibraryPapers must say of its vectors: {}",
        similar_resp.text()
    );
}

async fn exercise_citations(case: &mut Case, item_key: &str, item: &serde_json::Value) {
    let citekey = item["citekey"].as_str().expect("every item has a key");
    let board_val = case
        .run(
            "createBoard",
            &[],
            json!({"title": format!("{} citation board", case.label), "visibility": "open"}),
        )
        .await
        .value();
    let board_id = case.remember(&board_val, "id");
    let card_val = case
        .run(
            "createCard",
            &[("boardId", &board_id)],
            json!({"title": format!("{} cited card", case.label), "body": {"type": "doc",
                "content": [{"type": "paragraph", "content": [
                    {"type": "text", "text": format!("As shown [@{citekey}, p. 1].")}]}]}}),
        )
        .await
        .value();
    let card_id = case.remember(&card_val, "id");

    let card_cite = case
        .run(
            "createCardCitation",
            &[("cardId", &card_id)],
            json!({"itemKey": item_key, "page": 1, "quote": "parity card quote"}),
        )
        .await
        .value();
    let card_cite_id = case.remember(&card_cite, "id");
    case.present("listCardCitations", &[("cardId", &card_id)], &card_cite_id)
        .await;

    let block_cite = case
        .run(
            "createBlockCitation",
            &[("containerId", &board_id), ("blockId", &card_id)],
            json!({"itemKey": item_key, "page": 1, "quote": "parity block quote"}),
        )
        .await
        .value();
    let block_cite_id = case.remember(&block_cite, "id");
    case.present(
        "listBlockCitations",
        &[("containerId", &board_id), ("blockId", &card_id)],
        &block_cite_id,
    )
    .await;

    let backlinks_req = with_query(case.request("listPaperBacklinks", &[]), "itemKey", item_key);
    let backlinks_resp = case.send("listPaperBacklinks", backlinks_req).await;
    assert!(
        backlinks_resp.text().contains(&card_id),
        "backlinks must include cited card: {}",
        backlinks_resp.text()
    );

    exercise_inline_citations(case, item_key, citekey, (&board_id, &card_id)).await;

    case.run(
        "deleteCardCitation",
        &[("cardId", &card_id), ("citationId", &card_cite_id)],
        json!({}),
    )
    .await;
    case.run(
        "deleteBlockCitation",
        &[
            ("containerId", &board_id),
            ("blockId", &card_id),
            ("citationId", &block_cite_id),
        ],
        json!({}),
    )
    .await;
}

/// `[@key]` in the card's body: what the key names, and the bibliographies.
async fn exercise_inline_citations(
    case: &mut Case,
    item_key: &str,
    citekey: &str,
    (board_id, card_id): (&str, &str),
) {
    let resolve = with_query(case.request("resolveCitekeys", &[]), "keys", citekey);
    let resolved = case.send("resolveCitekeys", resolve).await;
    assert!(resolved.text().contains(item_key), "{}", resolved.text());

    let library = with_query(
        case.request("exportLibraryBibliography", &[]),
        "format",
        "bibtex",
    );
    let library = case.send("exportLibraryBibliography", library).await;
    assert!(
        library.text().contains(&format!("{{{citekey},")),
        "{}",
        library.text()
    );

    let block = [("containerId", board_id), ("blockId", card_id)];
    let cited = with_query(
        case.request("exportBlockBibliography", &block),
        "format",
        "ris",
    );
    let cited = case.send("exportBlockBibliography", cited).await;
    assert!(
        cited.text().contains(&format!("ID  - {citekey}")),
        "{}",
        cited.text()
    );

    let bundle = case.run("exportBlockOverleaf", &block, json!({})).await;
    assert!(bundle.body.starts_with(b"PK"), "a ZIP");
}
