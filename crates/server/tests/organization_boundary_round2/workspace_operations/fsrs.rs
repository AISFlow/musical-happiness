//! Positive parity for personal FSRS flashcards, source-jump verification, and Anki TSV I/O.

use serde_json::json;

use super::Case;

pub(super) async fn exercise(case: &mut Case) {
    let created = case
        .run(
            "createFsrsCard",
            &[],
            json!({
                "cardKind": "cloze",
                "front": format!("{} remembers {{{{c1::FSRS-5}}}}.", case.label),
                "back": "Pure Rust scheduler",
                "clozeIndex": 1,
                "tags": ["parity"],
            }),
        )
        .await
        .value();
    let card_id = case.remember(&created, "id");
    let at_card = &[("fsrsCardId", card_id.as_str())];

    case.present("listFsrsCards", &[], &card_id).await;
    case.run("resolveFsrsCardSource", at_card, json!({})).await;
    case.run(
        "patchFsrsCard",
        at_card,
        json!({"tags": ["parity", "updated"]}),
    )
    .await;
    case.run("reviewFsrsCard", at_card, json!({"rating": "good"}))
        .await;
    case.run("exportAnkiTsv", &[], json!({})).await;
    case.run(
        "importAnkiTsv",
        &[],
        json!({"content": format!("{} Q\t{} A\tparity\n", case.label, case.label)}),
    )
    .await;
    case.run("deleteFsrsCard", at_card, json!({})).await;
}
