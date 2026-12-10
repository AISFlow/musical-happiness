//! The journal operations of the workspace route inventory, chained after
//! [`super::WORKSPACE_ROUTES_HEAD`] and the tail by [`super::workspace_routes`].

pub(in super::super) const JOURNAL_ROUTES: &[(&str, &str, &str)] = &[
    // Journals (chronological multi-entry logbooks, versions, and ELN revision seals).
    ("GET", "/journals", "getJournals"),
    ("POST", "/journals", "createJournal"),
    ("GET", "/journals/{journalId}/entries", "listJournalEntries"),
    (
        "POST",
        "/journals/{journalId}/entries",
        "createJournalEntry",
    ),
    ("GET", "/journals/{journalId}/tags", "listJournalTags"),
    (
        "GET",
        "/journals/{journalId}/entries/{entryId}",
        "getJournalEntry",
    ),
    (
        "PATCH",
        "/journals/{journalId}/entries/{entryId}",
        "patchJournalEntry",
    ),
    (
        "DELETE",
        "/journals/{journalId}/entries/{entryId}",
        "deleteJournalEntry",
    ),
    (
        "GET",
        "/journals/{journalId}/trash/entries",
        "getDeletedJournalEntries",
    ),
    (
        "POST",
        "/journals/{journalId}/entries/{entryId}/restore",
        "restoreJournalEntry",
    ),
    (
        "GET",
        "/journals/{journalId}/entries/{entryId}/body-versions",
        "getJournalEntryBodyVersions",
    ),
    (
        "POST",
        "/journals/{journalId}/entries/{entryId}/body-versions",
        "keepJournalEntryBodyVersion",
    ),
    (
        "GET",
        "/journals/{journalId}/entries/{entryId}/body-versions/{version}",
        "getJournalEntryBodyVersion",
    ),
    (
        "POST",
        "/journals/{journalId}/entries/{entryId}/body-versions/{version}/restore",
        "restoreJournalEntryBodyVersion",
    ),
    (
        "GET",
        "/journals/{journalId}/entries/{entryId}/body-versions/{fromVersion}/diff/{toVersion}",
        "getJournalEntryBodyVersionDiff",
    ),
    (
        "GET",
        "/journals/{journalId}/entries/{entryId}/seals",
        "listJournalEntryRevisionSeals",
    ),
    (
        "POST",
        "/journals/{journalId}/entries/{entryId}/body-versions/{version}/seal",
        "sealJournalEntryBodyVersion",
    ),
    (
        "GET",
        "/journals/{journalId}/entries/{entryId}/body-versions/{version}/seal/verify",
        "verifyJournalEntryRevisionSeal",
    ),
    (
        "POST",
        "/journals/{journalId}/entries/{entryId}/body-versions/{version}/seal/sign-off",
        "counterSignJournalEntryRevisionSeal",
    ),
    (
        "GET",
        "/journals/{journalId}/entries/{entryId}/body-versions/{version}/seal/receipt",
        "downloadJournalEntryRevisionSealReceipt",
    ),
];
