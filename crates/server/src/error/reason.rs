//! The reasons of the refusals: the value of a problem's `reason` member, by which a
//! client tells the causes of one status apart, and the name and title of its problem.

/// Defines [`Reason`] with, for each variant, the value of the `reason` member and the
/// `title` of its problem, and the list of every variant made from the same lines: a
/// reason cannot be there without being listed and titled.
macro_rules! reasons {
    ($($(#[$doc:meta])* $variant:ident => $value:literal, $title:literal;)+) => {
        /// Why a request was refused, where clients must tell causes of one kind apart.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum Reason {
            $($(#[$doc])* $variant,)+
        }

        impl Reason {
            /// Every reason, in the order they are defined in.
            pub const ALL: &'static [Self] = &[$(Self::$variant,)+];

            /// The value of the body's `reason` member.
            pub fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $value,)+
                }
            }

            /// The `title` of the problem an error with this reason is.
            pub fn title(self) -> &'static str {
                match self {
                    $(Self::$variant => $title,)+
                }
            }
        }
    };
}

reasons! {
    /// The request lacks the header of the cross-site request check.
    Csrf => "csrf", "Cross-site request check failed";
    /// The request, or the websocket handshake, comes from a page of another origin.
    ForeignOrigin => "foreign_origin", "Request from another origin";
    /// The user name, email address or password of a login is wrong.
    InvalidCredentials => "invalid_credentials", "Invalid credentials";
    /// The server has its organization: who is not its first user gets in by an invitation.
    InvitationRequired => "invitation_required", "Invitation required";
    /// The link of an invitation lets nobody in: there is none, or it ended.
    InvitationUnavailable => "invitation_unavailable", "Invitation not available";
    /// The user name is taken.
    UsernameTaken => "username_taken", "User name taken";
    /// The email address is taken.
    EmailTaken => "email_taken", "Email address taken";
    /// The password is right, of a registration whose email address is not confirmed
    /// yet: there is no account until it is.
    EmailUnverified => "email_unverified", "Email address not confirmed";
    /// A confirmation link was opened in another browser than its registration was made
    /// from, or an account without a password asks to leave an organization.
    PasswordRequired => "password_required", "Password required";
    /// The change would leave the board, the workspace or the instance without an
    /// administrator.
    LastAdmin => "last_admin", "Last administrator";
    /// The session is of an account that waits to be deleted: it opens the way back
    /// and nothing else.
    AccountDeletionPending => "account_deletion_pending", "Account waits to be deleted";
    /// An account without a password asks for what its session, not made through a
    /// provider just now, does not prove to be its person's.
    SignInAgain => "sign_in_again", "Sign in again";
    /// Only an administrator of the instance may do this.
    AdminRequired => "admin_required", "Administrator required";
    /// Recent password re-confirmation (`POST /users/me/password/confirm`) is required before
    /// invoking SaaS operator compliance endpoints.
    PasswordConfirmationRequired => "password_confirmation_required", "Password confirmation required";
    /// Personal data processing is suspended for this account under PIPA Article 37.
    ProcessingSuspended => "processing_suspended", "Processing suspended";
    /// A guest of the workspace is given no role on a board above editor.
    GuestRoleLimit => "guest_role_limit", "A guest is no more than an editor";
    /// A guest of the workspace cannot be added to a team.
    GuestCannotJoinTeam => "guest_cannot_join_team", "A guest of the workspace cannot be added to a team";
    /// A temporary organization administrator cannot add themselves to a team.
    TeamSelfJoining => "team_self_joining", "Cannot add yourself to a team during administrative joining";
    /// Public sharing is turned off in the server's configuration.
    SharingDisabled => "sharing_disabled", "Public sharing turned off";
    /// The user has as many uploads in parts open as one may.
    TooManyUploads => "too_many_uploads", "Too many open uploads";
    /// The organization has as many webhook endpoints as one may.
    WebhookLimit => "webhook_limit", "Too many webhook endpoints";
    /// A webhook's address is not one the server posts to: not `https`, with
    /// credentials, or at an address that is not public.
    WebhookUrlRefused => "webhook_url_refused", "Webhook address refused";
    /// An address given to the reader is not one it fetches: not a URL, too long, with
    /// credentials, or at an address that is not public; or a redirect led to one.
    ReaderUrlRefused => "reader_url_refused", "Reader address refused";
    /// The reader could not read the page or the feed: it did not answer in time, sent
    /// too much, answered with an error, or sent what is no page or no feed.
    ReaderFetchFailed => "reader_fetch_failed", "Page or feed could not be read";
    /// A bookmark preview URL is not one the server fetches (`http`/`https` without
    /// credentials, <= 2048 chars, resolving only to public addresses across every hop).
    BookmarkUrlRefused => "bookmark_url_refused", "Bookmark address refused";
    /// The bookmark preview target timed out (> 5s), redirected > 3 times, exceeded 1 MiB,
    /// answered with an error or compressed stream, or was not an HTML document.
    BookmarkFetchFailed => "bookmark_fetch_failed", "Bookmark preview could not be read";
    /// External bookmark unfurling is disabled in diaries and personal spaces (0% egress).
    BookmarkEgressDisabled => "bookmark_egress_disabled", "External bookmark unfurl disabled";
    /// The organization has as many webhook deliveries asked for again, and not yet
    /// settled, as it may.
    WebhookRedeliveriesPending => "webhook_redeliveries_pending", "Too many webhook deliveries asked again";
    /// A webhook endpoint's test was asked for again while another of its tests is still
    /// to be posted: an endpoint has one at most.
    WebhookTestPending => "webhook_test_pending", "A webhook test is still to be posted";
    /// The user's open uploads in parts hold back as many bytes as one user's may.
    UploadsPending => "uploads_pending", "Open uploads hold too much";
    /// The open uploads in parts of the whole server hold back as many bytes as they may.
    ServerUploadsPending => "server_uploads_pending", "The server's open uploads hold too much";
    /// Concurrent large uploads reached the server or organization cap; retry after wait.
    UploadsBusy => "uploads_busy", "Too many concurrent large uploads";
    /// An account, or the server, has as many JSON bodies over 64 KiB being read and
    /// decoded as it may.
    LargeBodiesBusy => "large_bodies_busy", "Too many large request bodies at once";
    /// A JSON body over 64 KiB stopped coming, or came slower than it must.
    RequestTooSlow => "request_too_slow", "The request body came too slowly";
    /// A write a page sends again names the account it was first refused under
    /// (`X-Fvoci-Account`), and the session is now another account's.
    AnotherAccount => "another_account", "Signed in as another account";
    /// A version of a file was written from a version that is the file's newest no more.
    FileVersionStale => "file_version_stale", "The file has a newer version";
    /// A lease of a file was asked for while another is held: somebody edits it.
    FileBeingEdited => "file_being_edited", "Somebody else is editing the file";
    /// A page holds as many revision seals as one may: each keeps a body version past
    /// every retention limit.
    SealLimit => "seal_limit", "The page holds as many revision seals as it may";
    /// The user has an export running.
    ExportRunning => "export_running", "An export is running";
    /// The server runs as many exports as it may.
    ServerExportsBusy => "server_exports_busy", "The server is busy exporting";
    /// The user has an import running.
    ImportRunning => "import_running", "An import is running";
    /// The server runs as many imports as it may.
    ServerImportsBusy => "server_imports_busy", "The server is busy importing";
    /// The file is larger than the largest the server stores.
    FileTooLarge => "file_too_large", "File too large";
    /// Storing the file would take the organization past `max_org_storage_bytes`.
    StorageFull => "storage_full", "Organization storage full";
    /// The organization's plan allows no more of what the request asks for, which the
    /// problem's `capability` names; the server's own limits are refused otherwise.
    PlanLimit => "plan_limit", "Plan limit reached";
    /// The form takes no more answers this month. Nothing of the plan of its
    /// organization is told to whoever answers it.
    FormQuota => "form_quota", "Form not taking answers";
    /// The archive is larger than the largest the server imports.
    ArchiveTooLarge => "archive_too_large", "Archive too large";
    /// An entry of the archive unpacks to more than an entry of its kind may.
    ArchiveEntryTooLarge => "archive_entry_too_large", "Archive entry too large";
    /// Two entries of the archive are one path once their names are composed (NFC).
    ArchiveEntriesCollide => "archive_entries_collide", "Archive entries share a path";
    /// The uploaded document is password-encrypted, DRM-protected, or distribution-locked.
    DocumentEncrypted => "document_encrypted", "Document is encrypted";
    /// The uploaded file is not a supported `.hwp`, `.hwpx`, or `.docx` document.
    DocumentUnsupported => "document_unsupported", "Unsupported document format";
    /// The uploaded document is corrupt, truncated, or exceeds safe decompression bounds.
    DocumentUnreadable => "document_unreadable", "Document could not be read";
    /// The uploaded file is no `.csv`, `.tsv` or `.xlsx` spreadsheet.
    SpreadsheetUnsupported => "spreadsheet_unsupported", "Unsupported spreadsheet format";
    /// The uploaded workbook is encrypted with a password.
    SpreadsheetEncrypted => "spreadsheet_encrypted", "Spreadsheet is encrypted";
    /// The uploaded spreadsheet is corrupt, truncated, or text in no encoding read.
    SpreadsheetUnreadable => "spreadsheet_unreadable", "Spreadsheet could not be read";
    /// The uploaded spreadsheet is past a bound of what an import reads.
    SpreadsheetTooLarge => "spreadsheet_too_large", "Spreadsheet too large";
    /// The uploaded workbook has no sheet of the name asked for.
    SpreadsheetSheetMissing => "spreadsheet_sheet_missing", "No such sheet";
    /// The sheet of the uploaded spreadsheet has nothing in it.
    SpreadsheetEmpty => "spreadsheet_empty", "Spreadsheet is empty";
    /// The body of the request is larger than its route reads.
    RequestTooLarge => "request_too_large", "Request too large";
    /// The database did not take a statement of the request in time.
    DatabaseBusy => "database_busy", "Database busy";
    /// The body's document does not take the update.
    UpdateRefused => "update_refused", "Update refused";
    /// The update builds on changes the body's document does not have.
    UpdateOutOfStep => "update_out_of_step", "Update out of step";
    /// The update is larger than the server takes.
    UpdateTooLarge => "update_too_large", "Update too large";
    /// With the update the body's document, or its body, would be larger than it may be.
    DocumentTooLarge => "document_too_large", "Document too large";
    /// A table in the body has, or with the update would have, more rows or columns than it may.
    TableTooLarge => "table_too_large", "Table too large";
    /// The server holds as many documents of bodies being edited as it may.
    TooManyDocuments => "too_many_documents", "Too many documents open";
    /// The body's document cannot be worked on for now.
    DocumentUnavailable => "document_unavailable", "Document unavailable";
    /// The connection reads the body's document and does not write it.
    DocumentReadOnly => "document_read_only", "Document read only";
    /// The websocket connection does not read what it is sent of the body's document.
    ConnectionTooSlow => "connection_too_slow", "Connection too slow";
    /// The websocket connection is in as many rooms of bodies as one may be.
    TooManyDocumentsJoined => "too_many_documents_joined", "Connection in too many documents";
    /// As many websocket connections are in the room of the body as may be.
    DocumentFull => "document_full", "Document full";
    /// As many of the user's websocket connections are in the room of the body as may be.
    TooManyConnectionsJoined => "too_many_connections_joined", "Too many connections of one user";
    /// The websocket connection sends more of the rooms in a second than it may.
    TooManyFrames => "too_many_frames", "Too many frames";
    /// The server has no `secret_key` to seal a provider's client secret with.
    SecretKeyRequired => "secret_key_required", "Secret key required";
    /// The issuer of a provider could not be read and checked.
    OidcIssuerUnverified => "oidc_issuer_unverified", "Provider not verified";
    /// The organization has no provider that is on, or it could not be reached.
    OidcUnavailable => "oidc_unavailable", "Sign-in through the provider not available";
    /// A sign-in came back that is not one this browser started, was used or ended.
    OidcStateInvalid => "oidc_state_invalid", "Sign-in not recognized";
    /// The provider did not let the person sign in.
    OidcDenied => "oidc_denied", "Sign-in refused by the provider";
    /// The provider gave no ID token for the sign-in.
    OidcTokenRefused => "oidc_token_refused", "No token from the provider";
    /// The ID token of the provider does not hold.
    OidcTokenInvalid => "oidc_token_invalid", "Token of the provider not valid";
    /// The provider gave no email address for a person who has no account yet.
    OidcEmailMissing => "oidc_email_missing", "No email address from the provider";
    /// The provider says it has not checked the person's email address.
    OidcEmailUnverified => "oidc_email_unverified", "Email address not verified";
    /// Another account has the email address the provider gave.
    OidcEmailTaken => "oidc_email_taken", "Email address of another account";
    /// The organization does not let in who is no member through its provider.
    OidcJoinClosed => "oidc_join_closed", "Organization closed to newcomers";
    /// The identity a provider vouches for is another account's: it is not linked.
    OidcIdentityTaken => "oidc_identity_taken", "Sign-in of another account";
    /// The email address a provider vouches for is not the one of the account it was
    /// to be linked to: it is not linked.
    OidcEmailMismatch => "oidc_email_mismatch", "Email address of the provider not the account's";
    /// A trial of a provider's pending settings ended in another account than the one
    /// of the administrator who started it: nothing is changed.
    OidcTrialAccount => "oidc_trial_account", "Trial in another account";
    /// A trial of pending settings of another issuer vouched for an identity tied to
    /// no account, and was not started from a session made through the provider just
    /// now: nothing is tied or changed.
    OidcTrialStale => "oidc_trial_stale", "Trial from a session not made just now";
    /// Nothing was carried over to the organization's provider: no sign-in is held for
    /// the browser, the former provider is kept no more, or it vouched for nobody with
    /// an account that has a place in the organization.
    OidcCarryOverRefused => "oidc_carry_over_refused", "Account not carried over";
    /// The account has no password to confirm with.
    PasswordNotSet => "password_not_set", "Account without a password";
    /// The identity is the only way in to an account without a password.
    LastSignIn => "last_sign_in", "Last way to sign in";
    /// The organization takes only sessions made through its provider, and this one
    /// was not.
    SsoRequired => "sso_required", "Sign-in through the provider required";
    /// The user's own space takes only sessions that showed the account's password, and
    /// this one was made through a provider and has not.
    PasswordSignInRequired => "password_sign_in_required", "The account's password is required";
    /// Taking no password is switched on from a session made through the provider.
    SsoUnproven => "sso_unproven", "Provider not signed in through";
    /// The organization takes no password, and its provider stays as it is meanwhile.
    SsoEnforced => "sso_enforced", "Provider held while no password is taken";
    /// Another claim already holds this email domain (either this organization or another
    /// organization's verified claim).
    DomainClaimed => "domain_claimed", "Domain already claimed";
    /// The organization already holds as many verified or pending SSO domains as allowed.
    DomainLimit => "domain_limit", "Too many domains";
    /// Ownership of the email domain could not be verified by the requested method.
    DomainVerificationFailed => "domain_verification_failed", "Domain verification failed";
    /// A personal API token was sent to a route that is not open to tokens: what is of
    /// the account, of who is on what, of what is shared, or of an administrator.
    TokenForbiddenEndpoint => "token_forbidden_endpoint", "Not open to a personal API token";
    /// A personal API token that reads only was sent to a route that writes.
    TokenScopeInsufficient => "token_scope_insufficient", "Personal API token reads only";
    /// The workspace's organization, which takes only sessions made through its
    /// provider, gives its workspaces to no personal API token.
    ApiTokensDisallowed => "api_tokens_disallowed", "Organization takes no personal API tokens";
    /// A personal API token, or the tokens that reach one organization together, sent
    /// more requests than they may in a minute.
    TokenRateLimited => "token_rate_limited", "Too many requests of personal API tokens";
    /// A personal API token reaches a workspace of an organization that takes only
    /// sessions made through its provider more than 90 days after it was made.
    TokenExpiredForOrganization => "token_expired_for_organization", "Personal API token too old for the organization";
    /// The account holds as many personal API tokens in use as one may.
    TooManyApiTokens => "too_many_api_tokens", "Too many personal API tokens";
    /// The session was made through the organization's provider, which has been removed,
    /// switched off or changed since; the session stays good for the rest.
    ProviderChanged => "provider_changed", "Provider changed since the session was made";
    /// A body is written whole from Markdown over one that has blocks its Markdown does
    /// not hold as they are (`complexBlocks`): Markdown is added after it instead.
    ComplexBlocksUseAppend => "complex_blocks_use_append", "Body that Markdown does not hold";
    /// A personal API token writes a body whole while people edit it: what they typed
    /// and did not send yet would be lost. Markdown is added after it instead.
    RoomHasActiveEditors => "room_has_active_editors", "Body edited by people now";
    /// The value of a card relation is neither `null` nor a list of identifiers.
    RelationNotAList => "relation_not_a_list", "Card relation that is no list";
    /// A card relation names the card it is the value of.
    RelationToItself => "relation_to_itself", "Card relation to the card itself";
    /// A card relation names a card twice.
    RelationRepeated => "relation_repeated", "Card named twice in a relation";
    /// A card relation names more cards than one may.
    RelationTooMany => "relation_too_many", "Card relation names too many cards";
    /// A card relation names a block of the board that is no card.
    RelationNotACard => "relation_not_a_card", "Card relation names no card";
    /// A card relation names a card that is not on the board.
    RelationCardNotFound => "relation_card_not_found", "Card relation names a card not on the board";
    /// Ordering card dependencies form a cycle on the board.
    RelationCycle => "relation_cycle", "Card dependency cycle";
    /// Another workspace in use of the organization has the name.
    WorkspaceNameTaken => "workspace_name_taken", "Workspace name taken";
    /// Another team of the workspace has the name, in some letter case.
    TeamNameTaken => "team_name_taken", "Team name taken";
    /// The organization's default workspace is not deleted.
    DefaultWorkspace => "default_workspace", "Default workspace";
    /// The change would leave the organization without an administrator.
    LastOrgAdmin => "last_org_admin", "Last administrator of the organization";
    /// The account that would leave or be taken out of the organization is its only
    /// administrator, and other people are in it.
    SoleOrgAdmin => "sole_org_admin", "Only administrator of the organization";
    /// The account that would leave or be taken out of the organization is the only
    /// person in it.
    AloneInOrganization => "alone_in_organization", "Only person in the organization";
    /// The account that would leave or be taken out of the server's own organization is
    /// the server's only administrator.
    LastInstanceAdmin => "last_instance_admin", "Last administrator of the server";
    /// An administrator tried to remove themselves through `removeOrgMember` instead of
    /// `leaveOrganization`.
    CannotRemoveSelf => "cannot_remove_self", "Cannot remove yourself";
    /// The organization has turned its public links off.
    PublicLinksOff => "public_links_off", "Public links turned off";
    /// Another site, of any organization, has the address.
    SlugTaken => "slug_taken", "Site address taken";
    /// The organization has turned off copying containers out to another organization.
    CopyOutDisabled => "copy_out_disabled", "Copying out of the organization turned off";
    /// An intake form's consent text changed since the form was read, or the form asks
    /// for consent where it did not: what was sent consents to other words, or to none.
    ConsentChanged => "consent_changed", "Consent text changed";
    /// An invitation mail request names more recipients than one may.
    TooManyRecipients => "too_many_recipients", "Too many recipients";
    /// The workspace queued as many invitation messages within the hour as it may.
    InvitationMailLimit => "invitation_mail_limit", "Hourly invitation mail limit reached";
    /// A search was not answered in time by the database.
    SearchUnavailable => "search_unavailable", "Search unavailable";
    /// A page would be deeper in its wiki than the organization's limit.
    PageTooDeep => "page_too_deep", "Page too deep";
    /// A card, or a sub-card below it, would be deeper on its board than the limit.
    CardTooDeep => "card_too_deep", "Card too deep";
    /// A card is to repeat on a board without a rule of done or a due date property.
    RecurrenceNeedsBoardRules => "recurrence_needs_board_rules", "The board does not let cards repeat";
    /// The wiki would have more pages than the organization's limit.
    TooManyPages => "too_many_pages", "Too many pages in the wiki";
    /// The day of the diary has an entry: one that would come back from the trash finds
    /// its day taken.
    DayTaken => "day_taken", "The day has an entry";
    /// The diary would have more entries than a diary may.
    TooManyEntries => "too_many_entries", "Too many entries in the diary";
    /// The space would have more diaries than a space may.
    TooManyDiaries => "too_many_diaries", "Too many diaries";
    /// The course would have more units than a course may.
    TooManyUnits => "too_many_units", "Too many units in the course";
    /// The course would have more chapters than a course may.
    TooManyChapters => "too_many_chapters", "Too many chapters in the course";
    /// The board would have more cards than a board may.
    TooManyCards => "too_many_cards", "Too many cards on the board";
    /// The account made as many organizations, which are in use, as one account may.
    TooManyOrganizations => "too_many_organizations", "Too many organizations made";
    /// The user has as many stars in the workspace as a user may.
    TooManyFavorites => "too_many_favorites", "Too many favorites in the workspace";
    /// The block is answered with as many different emoji as a block may.
    TooManyReactions => "too_many_reactions", "Too many emoji on the block";
    /// The organization has its AI assistant turned off.
    AiDisabled => "ai_disabled", "AI assistant turned off";
    /// Neither the organization nor the server's operator gives the AI assistant an API
    /// key.
    AiNotConfigured => "ai_not_configured", "AI assistant not configured";
    /// The organization's API key of the AI assistant does not open with the server's
    /// key, which changed since it was stored.
    AiKeyUnreadable => "ai_key_unreadable", "API key of the organization unreadable";
    /// The provider of the AI assistant did not answer, or not in whole.
    AiUnavailable => "ai_unavailable", "AI assistant unavailable";
    /// The model declined to answer.
    AiRefused => "ai_refused", "AI assistant declined";
    /// The person, or the organization's members together, asked the AI assistant as
    /// often in the last hour as they may.
    AiRateLimited => "ai_rate_limited", "Too many requests to the AI assistant";
    /// The base URL given for an organization's OpenAI-compatible AI provider is not an
    /// allowed public HTTPS endpoint.
    AiUrlRefused => "ai_url_refused", "AI provider address refused";
    /// The chosen AI provider (such as `OpenCode`) is not allowed for this organization.
    AiProviderNotAllowed => "ai_provider_not_allowed", "AI provider not allowed";
    /// Only members of the organization may use this AI provider.
    AiMemberRequired => "ai_member_required", "Organization membership required";
    /// The selected AI model cannot be used from here (for example `OpenCode` free-tier models).
    AiModelNotAllowed => "ai_model_not_allowed", "AI model not allowed from here";
    /// External Google Maps proxy requests are turned off for this trip or organization.
    ExternalGeoDisabled => "external_geo_disabled", "External geo proxy disabled";
    /// Neither the organization nor the server operator configured a Google Maps API key.
    GeoNotConfigured => "geo_not_configured", "Geo proxy not configured";
    /// The organization's sealed Google Maps API key could not be decrypted with the server's key.
    GeoKeyUnreadable => "geo_key_unreadable", "Organization geo API key unreadable";
    /// Too many Google Maps proxy requests using the operator key within the hour.
    GeoRateLimited => "geo_rate_limited", "Too many geo proxy requests";
    /// Google Maps Platform did not answer or returned an invalid response.
    GeoUnavailable => "geo_unavailable", "Geo proxy unavailable";
    /// A formula of a board's card properties is refused.
    InvalidFormula => "invalid_formula", "Formula refused";
    /// A rollup of a board's card properties gathers what it cannot.
    InvalidRollup => "invalid_rollup", "Rollup refused";
    /// Formulas and rollups of a board would read each other in a circle.
    ComputedCycle => "computed_cycle", "Computed properties read each other in a circle";
    /// A board would hold more computed properties (formulas and rollups) than allowed.
    TooManyComputedProperties => "too_many_computed_properties", "Too many computed properties";
    /// The slot of a booking page was booked first by someone else.
    SlotTaken => "slot_taken", "Slot taken";
    /// The booking page offers no slot at the time asked for.
    SlotNotOffered => "slot_not_offered", "Slot not offered";
    /// Only free shared organizations can self-verify for the EDU plan.
    EduNotEligible => "edu_not_eligible", "Organization not eligible for EDU";
    /// The verified account or academic email address has reached the active EDU organization cap.
    EduLimitReached => "edu_limit_reached", "EDU organization limit reached";
    /// Registration currently requires a verified academic email domain or an invitation.
    EduOrInvitationRequired => "edu_or_invitation_required", "Academic email or invitation required";
    /// Self-service registration is paused; prospective users may join the waitlist or use an invitation.
    WaitlistOnly => "waitlist_only", "Registration paused; waitlist open";
    /// Waitlist capture is inactive while self-service signup is open.
    WaitlistClosed => "waitlist_closed", "Waitlist is not active";
    /// A trashed WebDAV item cannot be restored while its parent folder is still in Trash.
    ParentInTrash => "parent_in_trash", "Parent folder is in the trash";
    /// A live item with the same name already exists in the destination folder.
    NameConflict => "name_conflict", "Another item with that name already exists";
    /// The user has requested too many self-service portable data exports recently.
    PersonalExportRateLimited => "personal_export_rate_limited", "Too many personal data exports";
    /// The member's own download took longer to write than an export may take.
    PersonalExportTooLong => "personal_export_too_long", "The personal data export took too long";
    /// The member's own download would hold more than one download may send.
    PersonalExportTooLarge => "personal_export_too_large", "The personal data export is too large";
    /// The session has not shown its password or a passkey recently enough for what it
    /// asks.
    StepUpRequired => "step_up_required", "Step-up required";
    /// The organization takes a passkey, and no password, to step up its administration.
    PasskeyStepUpRequired => "passkey_step_up_required", "Passkey step-up required";
    /// The answer of a passkey's ceremony does not hold.
    PasskeyRefused => "passkey_refused", "Passkey refused";
    /// The server is at an address browsers make no passkeys for.
    PasskeysUnavailable => "passkeys_unavailable", "Passkeys unavailable";
    /// The account has as many passkeys as one may.
    TooManyPasskeys => "too_many_passkeys", "Too many passkeys";
    /// The organization is not one its administrators delete themselves.
    OrgDeletionRefused => "org_deletion_refused", "Organization deletion refused";
    /// The version a write expected is no longer the stored one: another write came first.
    VersionConflict => "version_conflict", "Version conflict";
    /// Workspace reached the maximum allowed number of synced blocks or usages.
    SyncedBlockLimit => "synced_block_limit", "Synced block limit reached";
    /// Synced block body attempted to embed another synced block recursively.
    NestedSyncedBlock => "nested_synced_block", "Nested synced block refused";
    /// An uploaded cover image was not a supported raster format (PNG, JPEG, WebP, GIF, or AVIF).
    UnsupportedImageFormat => "unsupported_image_format", "Unsupported image format";
    /// Recording personal course progress, schedules, reviews, or exam scores requires joining the course first.
    JoinRequired => "join_required", "Join required";
    /// Guest invitations are turned off for this workspace.
    GuestInvitationsDisabled => "guest_invitations_disabled", "Guest invitations turned off";
    /// Templates are copied rather than joined directly.
    TemplateNotJoinable => "template_not_joinable", "Templates cannot be joined";
    /// Containers in a personal space cannot be published as public sites.
    PersonalSpaceNotPublishable => "personal_space_not_publishable", "Personal space cannot be published";
    /// The requested import or operation is permitted only inside the caller's personal space.
    PersonalSpaceOnly => "personal_space_only", "Personal space required";
    /// This container kind does not support native or Markdown archive export.
    ArchiveUnsupportedKind => "archive_unsupported_kind", "Archive export not supported for this kind";
    /// The account is not scheduled for deletion or erasure has already begun.
    AccountDeletionNotPending => "account_deletion_not_pending", "Account is not scheduled for deletion";
}

impl Reason {
    /// The name of the problem an error with this reason is, the last part of its
    /// `type`: the reason, written with hyphens.
    pub fn name(self) -> String {
        self.as_str().replace('_', "-")
    }
}
