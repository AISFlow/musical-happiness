//! The checks of the organizations' tables that no key names: each is a trigger whose
//! statements name the organization themselves, said why.

/// The triggers of the organizations' tables that no key names, by table.
pub(super) const NO_KEY_TRIGGERS: &[(&str, &str)] = &[
    // No key: statutory 3-year immutability of admin privilege changes.
    ("admin_privilege_log", "admin_privilege_log_is_kept"),
    // No key: what keeps a record of the audit log from being changed, or
    // removed but with its workspace.
    ("audit_log", "audit_log_kept"),
    // No key says an automation is of a board of a shared organization.
    ("board_automations", "board_automations_of_shared_boards"),
    // No key says a card template is of a board, not a template, of its workspace.
    ("board_card_templates", "board_card_templates_of_boards"),
    // No key: what a card was sent agreeing to through a form is not rewritten.
    ("board_form_consents", "board_form_consents_are_kept"),
    // No key says an intake form is of a board of a shared organization.
    ("board_forms", "board_forms_of_shared_boards"),
    // Nor that a booking page is.
    ("booking_pages", "booking_pages_of_shared_boards"),
    (
        "category_containers",
        "category_containers_container_of_its_organization",
    ),
    // No key says a diary is in its owner's own space alone.
    ("containers", "diaries_of_a_space"),
    // Course child records outlive trashing in `deleted_containers` until purge.
    ("course_exams", "course_exams_course_of_its_organization"),
    (
        "course_meetings",
        "course_meetings_course_of_its_organization",
    ),
    // No key says a library item's file stays in the item's space: a node that leaves
    // it, or is renamed to Finder metadata, lets go of the items that name it.
    ("dav_nodes", "dav_nodes_release_library_items"),
    ("exam_scores", "exam_scores_course_of_its_organization"),
    // No key says a file whose name or text changed is to be analyzed again.
    // No key: a write of a file's name or text owes it an embedding, read by the
    // organization the row names.
    ("files", "files_owe_embedding"),
    ("files", "files_search_is_stale"),
    ("files", "files_text_owes_embedding"),
    // No key says who may be in a space: its owner alone, and no link leads
    // into one.
    ("invitations", "invitations_of_a_space"),
    // No key says the file of a library item is a resource of its owner's space, or no
    // Finder metadata: the node is checked when the item is written.
    ("library_items", "library_items_dav_node_of_its_space"),
    // No key: a write of a page of the library owes it an embedding, as of files.
    ("library_pages", "library_pages_owe_embedding"),
    ("library_pages", "library_pages_text_owes_embedding"),
    // No key says a message's outcome is written once.
    ("mail_outbox", "mail_outbox_outcome_is_kept"),
    // No key: statutory 2-year immutability + one-time inspection of operator audit rows.
    ("operator_audit_log", "operator_audit_log_is_kept"),
    // No key says an organization is the instance org or holds an active OpenCode approval.
    ("org_ai_settings", "org_ai_settings_opencode_guard"),
    ("organization_members", "organization_members_of_a_space"),
    // No key says a row stays what it was: an organization keeps its kind and
    // the account whose space it is.
    ("organizations", "organizations_keep_their_kind"),
    // No key says which organization the instance pinned as its own: the first shared one.
    (
        "organizations",
        "organizations_pin_the_instance_organization",
    ),
    // No key says a secret module is the operator's alone to turn on or off.
    (
        "organizations",
        "organizations_secret_modules_made_by_operators",
    ),
    (
        "organizations",
        "organizations_secret_modules_set_by_operators",
    ),
    // No key: a plan written marks its own organization's embeddings to be resolved
    // again (`org_id = NEW.org_id`), and nothing of another's.
    ("org_entitlements", "org_entitlements_resolve_embeddings"),
    // No key says an OpenCode approval is written by the operator alone.
    (
        "org_opencode_approvals",
        "org_opencode_approvals_operator_only",
    ),
    // No key says a domain claim belongs to a shared organization.
    (
        "org_verified_domains",
        "org_verified_domains_of_shared_organizations",
    ),
    // No key: statutory 3-year immutability of PII-free privacy destruction rows.
    ("privacy_destruction_log", "privacy_destruction_log_is_kept"),
    // Nor that no link leads into a diary.
    ("public_links", "public_links_of_no_diary"),
    // Nor that a site is a board or a wiki of a shared organization.
    ("public_sites", "public_sites_of_shared_containers"),
    // No key: a write of a card's, a page's, an entry's or a unit's text owes it an
    // embedding, as of files.
    ("search_blocks", "search_blocks_owe_embedding"),
    ("search_blocks", "search_blocks_text_owes_embedding"),
    // No key says the board of a signed upload is of its organization: the board's Trash
    // leaves the row alone, as it does an upload's.
    (
        "signed_uploads",
        "signed_uploads_target_of_its_organization",
    ),
    // No key says a synced block, or a block that embeds one, is of its workspace and of
    // no diary.
    ("synced_blocks", "synced_blocks_no_diary"),
    ("synced_block_usages", "synced_block_usages_no_diary"),
    ("unit_notes", "unit_notes_course_of_its_organization"),
    ("unit_progress", "unit_progress_course_of_its_organization"),
    ("unit_reviews", "unit_reviews_course_of_its_organization"),
    ("uploads", "uploads_target_of_its_organization"),
    // No key: statutory immutability of consent records until account erasure.
    ("user_consent_log", "user_consent_log_is_kept"),
    // No key: statutory 3-year proof of the yearly notice (PIPA Article 20-2), kept
    // apart from the account once it is erased.
    ("user_privacy_notice_log", "user_privacy_notice_log_is_kept"),
    // No key says a webhook endpoint is of a shared organization: an account's own
    // space posts nothing.
    (
        "webhook_endpoints",
        "webhook_endpoints_of_shared_organizations",
    ),
    // No key: immutable append-only ELN revision seals, and the file versions each
    // names, until PIPA organization cascade erasure.
    (
        "wiki_revision_seal_files",
        "wiki_revision_seal_files_are_kept",
    ),
    ("wiki_revision_seals", "wiki_revision_seals_are_kept"),
    // No key: immutable append-only ELN counter-signs until PIPA organization cascade erasure.
    (
        "wiki_revision_seal_signoffs",
        "wiki_revision_seal_signoffs_are_kept",
    ),
    ("workspace_members", "workspace_members_of_a_space"),
];
