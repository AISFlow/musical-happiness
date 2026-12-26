//! Store tests of what an agent's write asks of the rows it holds: that a catalog is of
//! the category the entry is meant for, and that an expense is in the currency its
//! amount was read in, when another change of either is committed while it waits.

use fvoci_model::catalog::{CatalogCategory, CatalogEntry, CatalogEntryChange, CatalogEntryFilter};
use fvoci_model::{
    Container, ContainerKind, ContainerVisibility, NewTripExpense, NewTripTraveler,
    TripExpensePatch, TripExpenseSplitInput, TripExpenseSplitMode, new_id,
};
use fvoci_store::StoreError;
use fvoci_store::trips::TripExpensePatched;

use crate::boards::new_board;
use crate::catalogs::{draft, new_catalog};
use crate::common;
use crate::lock_gate::{Gate, ended};

const T0: i64 = 1_760_000_000_000;

#[tokio::test]
async fn an_entry_is_meant_for_the_category_its_catalog_has_when_it_is_written() {
    let test = common::setup().await;
    let user = common::user(&test, "taster").await;
    let workspace = common::workspace_of(&test, &[&user]).await;
    let meant = Some(CatalogCategory::Dining);
    let renamed = CatalogEntryChange {
        title: Some("Changed".to_owned()),
        ..CatalogEntryChange::default()
    };
    for changes in [false, true] {
        let catalog = test
            .create_catalog(&workspace, &user, &new_catalog("Shelf"), T0)
            .await
            .expect("a catalog")
            .id;
        let place = (workspace.as_str(), catalog.as_str(), meant);
        let first = test
            .create_catalog_entry_in(place, &user, &draft("Noodles", "", None), T0)
            .await
            .expect("an entry of the category it is meant for");

        let row = format!("SELECT id FROM catalogs WHERE id = '{catalog}' FOR NO KEY UPDATE");
        let mut gate = Gate::holding(&test, &row).await;
        let (store, ids) = (
            test.store.clone(),
            (workspace.clone(), catalog.clone(), user.clone(), first.id),
        );
        let change = renamed.clone();
        let write = tokio::spawn(async move {
            let (workspace, catalog, user, entry) = &ids;
            let place = (workspace.as_str(), catalog.as_str(), meant);
            if changes {
                store
                    .update_catalog_entry_in(place, entry, user, &change, T0 + 1)
                    .await
            } else {
                let soup = draft("Soup", "", None);
                store
                    .create_catalog_entry_in(place, user, &soup, T0 + 1)
                    .await
            }
        });
        gate.stopped(&write).await;
        gate.commit_after(&format!(
            "UPDATE catalogs SET category = 'book' WHERE id = '{catalog}'"
        ))
        .await;
        let refused = ended(write).await;
        assert!(
            matches!(&refused, Err(StoreError::Refused(refused))
                if refused.to_string().contains("another category")),
            "{refused:?}"
        );

        let filter = CatalogEntryFilter {
            catalog_id: Some(catalog.clone()),
            limit: 10,
            ..CatalogEntryFilter::default()
        };
        let of = async |category| -> Vec<String> {
            let page = test.catalog_entries_of(&workspace, category, &filter).await;
            let entries: Vec<CatalogEntry> = page.expect("a page").entries;
            entries.into_iter().map(|entry| entry.title).collect()
        };
        assert_eq!(of(None).await, ["Noodles"], "nothing was written");
        assert_eq!(of(Some(CatalogCategory::Book)).await, ["Noodles"]);
        assert!(of(meant).await.is_empty(), "it is of another one now");
    }
    test.teardown().await;
}

#[tokio::test]
async fn an_amount_is_written_only_in_the_currency_it_was_read_in() {
    let test = common::setup().await;
    let user = common::user(&test, "traveler").await;
    let workspace = common::workspace_of(&test, &[&user]).await;
    let mut trip = Container {
        kind: ContainerKind::Trip,
        title: "Trip".to_owned(),
        ..new_board(&new_id(), &workspace, ContainerVisibility::Private)
    };
    test.insert_container_with_admin(&mut trip, &user)
        .await
        .expect("a trip");
    let ann = NewTripTraveler {
        name: "Ann".to_owned(),
        ..NewTripTraveler::default()
    };
    let ann = test
        .create_trip_traveler(&trip.id, &ann)
        .await
        .expect("a traveler");
    let lunch = NewTripExpense {
        expense_date: "2026-07-10".to_owned(),
        title: "Lunch".to_owned(),
        amount_minor: 2500,
        currency: "USD".to_owned(),
        ..NewTripExpense::default()
    };
    let lunch = test
        .create_trip_expense_by_agent(&trip.id, &lunch)
        .await
        .expect("an expense");

    // Twelve dollars and a half, by the currency the expense had when it was read.
    let amount = TripExpensePatch {
        amount_minor: Some(1250),
        split_mode: Some(TripExpenseSplitMode::ExactAmounts),
        splits: Some(vec![TripExpenseSplitInput {
            traveler_id: ann.id.clone(),
            share_minor: 1250,
            weight: 1,
        }]),
        ..TripExpensePatch::default()
    };
    let row = format!(
        "SELECT id FROM containers WHERE id = '{}' FOR UPDATE",
        trip.id
    );
    let mut gate = Gate::holding(&test, &row).await;
    let (store, trip_id, id) = (test.store.clone(), trip.id.clone(), lunch.id.clone());
    let patch = amount.clone();
    let write = tokio::spawn(async move {
        store
            .patch_trip_expense_by_agent(&trip_id, &id, &patch, Some("USD"))
            .await
    });
    gate.stopped(&write).await;
    gate.commit_after(&format!(
        "UPDATE trip_expenses SET currency = 'JPY', amount_minor = 1900 WHERE id = '{}'",
        lunch.id
    ))
    .await;
    let answered = ended(write).await.expect("an answer");
    assert_eq!(answered, TripExpensePatched::InCurrency("JPY".to_owned()));
    let kept = test.read_trip(&trip.id).await.expect("the trip").expenses;
    assert_eq!(
        (kept[0].currency.as_str(), kept[0].amount_minor),
        ("JPY", 1900),
        "neither the amount nor the currency is taken back"
    );
    assert!(kept[0].splits.is_empty(), "{kept:?}");

    // Read again, it is written; what says no amount asks for no currency.
    let title = TripExpensePatch {
        title: Some("Late lunch".to_owned()),
        ..TripExpensePatch::default()
    };
    for (patch, read_in) in [(&amount, Some("JPY")), (&title, None)] {
        let saved = test
            .patch_trip_expense_by_agent(&trip.id, &lunch.id, patch, read_in)
            .await
            .expect("an answer");
        assert!(
            matches!(&saved, TripExpensePatched::Saved(expense)
                if expense.currency == "JPY" && expense.amount_minor == 1250),
            "{saved:?}"
        );
    }
    test.teardown().await;
}
