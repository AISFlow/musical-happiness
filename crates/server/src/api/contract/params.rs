//! The path and query parameters of the API, as the contract describes them.
//!
//! The handlers read their parameters themselves; these types only say, in a handler's
//! `params(...)`, which ones it reads.

use fvoci_model::catalog::MAX_ENTRY_PAGE as CATALOG_MAX_ENTRY_PAGE;
use fvoci_model::goal::{CHECKIN_PAGE_MAX, GOAL_SEARCH_MAX_CHARS, GoalStatus};
use fvoci_model::journal::{JOURNAL_ENTRIES_MAX_LIMIT, JOURNAL_ENTRY_TAG_MAX_CHARS};
use fvoci_model::org_members::ORG_MEMBER_SEARCH_MAX_CHARS;
use fvoci_model::paper::{PAPER_SEARCH_MAX_LIMIT, PAPER_SEARCH_MAX_QUERY_CHARS};
use fvoci_model::reader::{
    MAX_PAGE_ITEMS as READER_MAX_PAGE_ITEMS, SEARCH_MAX_CHARS as READER_SEARCH_MAX_CHARS,
};
use fvoci_model::wiki_seal::SEAL_LIST_MAX;
use fvoci_model::{GRAPH_MAX_LIMIT, GraphDepth, NotificationKind, TimeEntryKind};
use utoipa::openapi::path::{Parameter, ParameterBuilder, ParameterIn};
use utoipa::openapi::schema::{KnownFormat, ObjectBuilder, Schema, SchemaFormat, Type};
use utoipa::openapi::{RefOr, Required};
use utoipa::{IntoParams, PartialSchema};

use crate::api::fsrs::FSRS_LIST_MAX_LIMIT;
use crate::app::references::MAX_TITLE_TERM_CHARS;
use crate::app::{MAX_PER_PAGE, SITE_SEARCH_MAX_CHARS, SITE_SEARCH_MAX_HITS};
use crate::search::{
    MAX_LIMIT as CONTENT_SEARCH_MAX_LIMIT, MAX_TEXT_CHARS as CONTENT_SEARCH_MAX_CHARS,
};

/// Defines a type that stands for one parameter.
macro_rules! parameter {
    ($type:ident: $place:ident $name:literal, $schema:ty, $required:ident, $description:literal) => {
        #[doc = $description]
        #[derive(Debug)]
        pub(crate) struct $type;

        impl IntoParams for $type {
            fn into_params(_: impl Fn() -> Option<ParameterIn>) -> Vec<Parameter> {
                vec![
                    ParameterBuilder::new()
                        .name($name)
                        .parameter_in(ParameterIn::$place)
                        .required(Required::$required)
                        .description(Some($description))
                        .schema(Some(<$schema as PartialSchema>::schema()))
                        .build(),
                ]
            }
        }
    };
}

/// Bounded string parameter schema (`MIN..=MAX` characters; `minLength` omitted when `MIN == 0`).
struct BoundedStr<const MIN: usize, const MAX: usize>;

impl<const MIN: usize, const MAX: usize> PartialSchema for BoundedStr<MIN, MAX> {
    fn schema() -> RefOr<Schema> {
        let mut builder = ObjectBuilder::new()
            .schema_type(Type::String)
            .max_length(Some(MAX));
        if MIN > 0 {
            builder = builder.min_length(Some(MIN));
        }
        builder.into()
    }
}

/// Bounded 64-bit integer parameter schema (`MIN..=MAX`).
struct BoundedI64<const MIN: i64, const MAX: i64>;

impl<const MIN: i64, const MAX: i64> PartialSchema for BoundedI64<MIN, MAX> {
    fn schema() -> RefOr<Schema> {
        ObjectBuilder::new()
            .schema_type(Type::Integer)
            .format(Some(SchemaFormat::KnownFormat(KnownFormat::Int64)))
            .minimum(Some(MIN))
            .maximum(Some(MAX))
            .into()
    }
}

/// Bounded `usize` integer parameter schema (`MIN..=MAX`, emitted as `int64`).
struct BoundedUsize<const MIN: usize, const MAX: usize>;

impl<const MIN: usize, const MAX: usize> PartialSchema for BoundedUsize<MIN, MAX> {
    fn schema() -> RefOr<Schema> {
        ObjectBuilder::new()
            .schema_type(Type::Integer)
            .format(Some(SchemaFormat::KnownFormat(KnownFormat::Int64)))
            .minimum(Some(MIN))
            .maximum(Some(MAX))
            .into()
    }
}

/// Bounded 32-bit unsigned integer parameter schema (`MIN..=MAX`).
struct BoundedU32<const MIN: u32, const MAX: u32>;

impl<const MIN: u32, const MAX: u32> PartialSchema for BoundedU32<MIN, MAX> {
    fn schema() -> RefOr<Schema> {
        ObjectBuilder::new()
            .schema_type(Type::Integer)
            .format(Some(SchemaFormat::KnownFormat(KnownFormat::Int32)))
            .minimum(Some(MIN))
            .maximum(Some(MAX))
            .into()
    }
}

/// The schema of `perPage`: a whole number from 1 to [`MAX_PER_PAGE`].
struct PerPageCount;

impl PartialSchema for PerPageCount {
    fn schema() -> RefOr<Schema> {
        ObjectBuilder::new()
            .schema_type(Type::Integer)
            .format(Some(SchemaFormat::KnownFormat(KnownFormat::Int32)))
            .minimum(Some(1))
            .maximum(Some(MAX_PER_PAGE.get()))
            .into()
    }
}

/// The schema of `q` on `getOrgMembers`: a search substring capped at
/// [`ORG_MEMBER_SEARCH_MAX_CHARS`].
struct OrgMemberSearchTerm;

impl PartialSchema for OrgMemberSearchTerm {
    fn schema() -> RefOr<Schema> {
        ObjectBuilder::new()
            .schema_type(Type::String)
            .max_length(Some(ORG_MEMBER_SEARCH_MAX_CHARS))
            .into()
    }
}

/// The schema of `x-amz-sns-message-type`: the `Type` of a message SNS posts to an
/// HTTPS subscription, one of three.
struct SnsMessageTypes;

impl PartialSchema for SnsMessageTypes {
    fn schema() -> RefOr<Schema> {
        ObjectBuilder::new()
            .schema_type(Type::String)
            .enum_values(Some([
                "Notification",
                "SubscriptionConfirmation",
                "UnsubscribeConfirmation",
            ]))
            .into()
    }
}

// -- in the path -----------------------------------------------------------------------

parameter!(WorkspaceId: Path "workspaceId", String, True, "The identifier of the workspace. 404 unless the user of the session works in it, a member who is no guest.");
parameter!(WorkerWorkspaceId: Path "workspaceId", String, True, "The identifier of the workspace. 404 unless the user of the session works in it, a member who is no guest.");
parameter!(PeopleWorkspaceId: Path "workspaceId", String, True, "The identifier of the workspace. 404 unless the user of the session works in it, a member who is no guest; and 404 for the workspace of the user's own space, which has no people to invite, to group, to give another role or to take out.");
parameter!(MemberWorkspaceId: Path "workspaceId", String, True, "The identifier of the workspace. 404 unless the user of the session is a member of it, a guest too.");
parameter!(BoardId: Path "boardId", String, True, "The identifier of the board.");
parameter!(ContainerId: Path "containerId", String, True, "The identifier of the board, wiki, diary, journal, course or trip.");
parameter!(PeopleContainerId: Path "containerId", String, True, "The identifier of the board, wiki, journal, course or trip. A diary is 404, as an identifier of nothing is.");
parameter!(LinkedContainerId: Path "containerId", String, True, "The identifier of the board, wiki, journal, course or trip. A diary is 404, as an identifier of nothing is.");
parameter!(PublishedContainerId: Path "containerId", String, True, "The identifier of the board or the wiki. A diary, a journal, a course or a trip is 404, as an identifier of nothing is.");
parameter!(SiteSlug: Path "slug", String, True, "The address of the site (`/s/{slug}`), as `setPublicSiteSettings` keeps it.");
parameter!(SitePageId: Path "pageId", String, True, "The identifier of a page of the site's wiki, or of a card of the site's board.");
parameter!(SiteSearchText: Query "q", BoundedStr<0, SITE_SEARCH_MAX_CHARS>, False, "The words to find, at most 200 characters; the first 8 are looked for. Without one nothing is found.");
parameter!(SiteSearchLimit: Query "limit", BoundedI64<1, SITE_SEARCH_MAX_HITS>, False, "How many hits to answer with at most, from 1 to 30; 20 if left out.");
parameter!(CopiedContainerId: Path "containerId", String, True, "The identifier of the board, wiki, journal, course or trip. A diary is 404, as an identifier of nothing is.");
parameter!(OwnWorkspaceId: Path "workspaceId", String, True, "The identifier of the workspace of the user's own space. 404 for any other workspace, which has no diaries, as for one the user of the session is no member of.");
parameter!(DiaryId: Path "diaryId", String, True, "The identifier of the diary: a board of the `kind` `diary`. A board of another kind is 404, as an identifier of nothing is.");
parameter!(EntryId: Path "entryId", String, True, "The identifier of the entry: an entry of the diary of the path. 404 for an entry of another diary.");
parameter!(JournalId: Path "journalId", String, True, "The identifier of the journal: a container of the `kind` `journal`. A container of another kind is 404, as an identifier of nothing is.");
parameter!(JournalEntryId: Path "entryId", String, True, "The identifier of the journal entry belonging to the journal of the path. 404 for an entry of another journal.");
parameter!(JournalVersionNumber: Path "version", i64, True, "The number of the kept body version of the journal entry, as `getJournalEntryBodyVersions` lists it.");
parameter!(JournalDiffFromVersion: Path "fromVersion", i64, True, "The base revision number of the journal entry to compare from.");
parameter!(JournalDiffToVersion: Path "toVersion", i64, True, "The target revision number of the journal entry to compare to.");
parameter!(CourseId: Path "courseId", String, True, "The identifier of the course: a container of the `kind` `course`. A container of another kind is 404, as an identifier of nothing is.");
parameter!(TripId: Path "tripId", String, True, "The identifier of the trip: a container of the `kind` `trip`. A container of another kind is 404, as an identifier of nothing is.");
parameter!(TripTravelerId: Path "travelerId", String, True, "The identifier of the traveler belonging to the trip of the path.");
parameter!(TripNoteId: Path "noteId", String, True, "The identifier of the note belonging to the trip of the path.");
parameter!(TripExpenseId: Path "expenseId", String, True, "The identifier of the expense belonging to the trip of the path.");
parameter!(MeetingId: Path "meetingId", String, True, "The identifier of the study meeting: a meeting of the course of the path. 404 for one of another course.");
parameter!(ExamId: Path "examId", String, True, "The identifier of the exam: an exam of the course of the path. 404 for one of another course.");
parameter!(UnitId: Path "unitId", String, True, "The identifier of the unit or chapter: a unit or chapter of the course of the path. 404 for one of another course.");
parameter!(ReviewId: Path "reviewId", String, True, "The identifier of the personal review in the course of the path. 404 for another user's review or one of another course.");
parameter!(NoteId: Path "noteId", String, True, "The identifier of the personal note in the course of the path. 404 for another user's note or one of another course.");
parameter!(UnitCommentId: Path "commentId", String, True, "The identifier of the comment: a comment on the unit of the path. 404 for a comment on another unit, and for a block that is no comment.");
parameter!(UnitVersionNumber: Path "version", i64, True, "The number of the version of the unit's body, as `getUnitBodyVersions` lists it.");
parameter!(MonthDayOfYear: Path "monthDay", String, True, "A month and a day without a year, as `11-21`: two digits each. `02-29` is a day of its own, which only leap years have. 400 for anything else.");
parameter!(EntryVersionNumber: Path "version", i64, True, "The number of the version of the entry's body, as `getDiaryEntryBodyVersions` lists it.");
parameter!(BlockId: Path "blockId", String, True, "The identifier of the block.");
parameter!(ReactedContainerId: Path "containerId", String, True, "The identifier of the board, the wiki or the course. A diary is 404, as an identifier of nothing is: its entries are its owner's alone.");
parameter!(ReactedBlockId: Path "blockId", String, True, "The identifier of a comment, a card, a page or a unit of the container of the path. 404 for a block of another container, and for a block of any other type.");
parameter!(ReactionEmoji: Path "emoji", String, True, "The emoji, percent-encoded as any text of a path is (`%F0%9F%91%8D` for 👍): one grapheme of at most 8 code points that has the shape of an emoji, as a pictograph with its variation selector and skin tone, joined to others by zero-width joiners, a flag or a keycap. 400 for any other text.");
parameter!(CardId: Path "cardId", String, True, "The identifier of the card.");
parameter!(CardTemplateId: Path "templateId", String, True, "The identifier of the board card template. 404 for one of another board.");
parameter!(AutomationId: Path "automationId", String, True, "The identifier of the automation: a rule of the board of the path. 404 for a rule of another board.");
parameter!(FormId: Path "formId", String, True, "The identifier of the intake form: a form of the board of the path. 404 for a form of another board.");
parameter!(FormToken: Path "token", String, True, "The token of the intake form, as `createBoardForm` and `rotateBoardFormToken` answer it.");
parameter!(BookingPageId: Path "bookingPageId", String, True, "The identifier of the booking page: a page of the caller's own, on a board of the workspace of the path. 404 for any other.");
parameter!(BookedSlotId: Path "slotId", String, True, "The identifier of the slot booked through the page of the path. 404 for a slot of another page.");
parameter!(BookingToken: Path "token", String, True, "The token of the booking page, as `createBookingPage` and `rotateBookingPageToken` answer it.");
parameter!(ViewId: Path "viewId", String, True, "The identifier of the board view.");
parameter!(AttachmentId: Path "attachmentId", String, True, "The identifier of the attachment: an attachment of the card of the path. 404 for an attachment of another card, and for a block that is no attachment.");
parameter!(CardCommentId: Path "commentId", String, True, "The identifier of the comment: a comment on the card of the path. 404 for a comment on another card, and for a block that is no comment.");
parameter!(WikiId: Path "wikiId", String, True, "The identifier of the wiki: a board of the `kind` `wiki`. A board of another kind is 404, as an identifier of nothing is.");
parameter!(PageId: Path "pageId", String, True, "The identifier of the page: a page of the wiki of the path. 404 for a page of another wiki.");
parameter!(CommentId: Path "commentId", String, True, "The identifier of the comment: a comment on the page of the path. 404 for a comment on another page, and for a block that is no comment.");
parameter!(CardNumber: Path "number", i64, True, "The number of the card on the board, as `Card.number` gives it. One that no card of the board has, and what is no number, is 404.");
parameter!(BodyVersionNumber: Path "version", i64, True, "The number of the version of the card's body, as `getCardBodyVersions` lists it.");
parameter!(TripNoteVersionNumber: Path "version", i64, True, "The number of the version of the note's body, as `getTripNoteBodyVersions` lists it.");
parameter!(PageVersionNumber: Path "version", i64, True, "The number of the version of the page's body, as `getPageBodyVersions` lists it.");
parameter!(PageDiffFromVersion: Path "fromVersion", i64, True, "The base revision number of the wiki page to compare from.");
parameter!(PageDiffToVersion: Path "toVersion", i64, True, "The target revision number of the wiki page to compare to.");
parameter!(FileVersionNumber: Path "version", i64, True, "The number of the version of the file, as `getFileVersions` lists it.");
parameter!(FileDiffFromVersion: Path "fromVersion", i64, True, "The base version number of the file to compare from, as `getFileVersions` lists it.");
parameter!(FileDiffToVersion: Path "toVersion", i64, True, "The target version number of the file to compare to, as `getFileVersions` lists it.");
parameter!(LeaseId: Path "leaseId", String, True, "The lease of the file, as `holdFileLease` gave it.");
parameter!(CategoryId: Path "categoryId", String, True, "The identifier of the category, one of the user's own.");
parameter!(TeamId: Path "teamId", String, True, "The identifier of a team within this workspace.");
parameter!(UserId: Path "userId", String, True, "The identifier of the user.");
parameter!(ApiTokenId: Path "tokenId", String, True, "The identifier of the personal API token.");
parameter!(DavTokenId: Path "tokenId", String, True, "The identifier of the WebDAV device token.");
parameter!(CalendarFeedToken: Path "token", String, True, "The secret subscription token issued by `createCalendarFeed`.");
parameter!(InvitationId: Path "invitationId", String, True, "The identifier of the invitation, as making it and the list answer it. It is not the link's token.");
parameter!(FileId: Path "fileId", String, True, "The identifier of the file, as the upload answered it. It is no UUID: an unguessable name that ends in the file's extension.");
parameter!(FavoriteTargetId: Path "targetId", String, True, "The identifier of what the star is on: a board, wiki, journal, course or trip, or a card, page, journal entry or unit of one. A diary and an entry of one are 404, as an identifier of nothing is.");
parameter!(AppearanceTargetKindParam: Path "targetKind", String, True, "The kind of appearance target: `container` or `block`. 400 for anything else.");
parameter!(AppearanceTargetId: Path "targetId", String, True, "The identifier of the container or block whose icon or cover banner is read or changed.");
parameter!(NotificationId: Path "notificationId", String, True, "The identifier of the notification: one of the user of the session.");
parameter!(TimeEntryId: Path "entryId", String, True, "The identifier of the time entry: one of the user of the session.");
parameter!(SubscribedUserId: Path "userId", String, True, "The identifier of the user: the user of the session.");
parameter!(UploadId: Path "uploadId", String, True, "The identifier of the TUS upload session. Only the user who created it may access it.");
parameter!(SignedUploadId: Path "uploadId", String, True, "The identifier of the signed upload. Only the user who asked for it may sign for it or commit it.");
parameter!(OrgId: Path "orgId", String, True, "The identifier of the organization. 404 unless the user of the session administers it; and 404 for the user's own space, which nobody administers.");
parameter!(DeletedOrgId: Path "orgId", String, True, "The identifier of an organization asked to be deleted. 404 unless the user of the session administers it and it waits to be deleted.");
parameter!(PurgedOrgId: Path "orgId", String, True, "The identifier of a shared organization asked to be deleted that waits. 404 for any other.");
parameter!(PasskeyId: Path "passkeyId", String, True, "The identifier of a passkey of the session's account (`id` of `getMyPasskeys`). 404 for one of another account.");
parameter!(MemberOrgId: Path "orgId", String, True, "The identifier of an organization that people work in together. 404 unless the user of the session is a member of it (a guest of its workspaces is none); and 404 for the user's own space, which nobody is a member of.");
parameter!(OrgWorkspaceId: Path "workspaceId", String, True, "The identifier of a workspace of the organization. 404 for one of no other organization.");
parameter!(OrgDomainId: Path "domainId", String, True, "The identifier of a claimed or verified SSO email domain of the organization. 404 for one of any other organization.");
parameter!(WebhookId: Path "webhookId", String, True, "The identifier of a webhook endpoint of the organization. 404 for one of no other organization.");
parameter!(WebhookEventId: Path "eventId", String, True, "The identifier of an event delivered to the endpoint: `fvoci-event-id` of its posts.");

// -- in the headers --------------------------------------------------------------------

parameter!(AcceptLanguage: Header "Accept-Language", String, False, "The languages the reader takes, as RFC 9110 writes them (`ko-KR, ko;q=0.9, en;q=0.8`). Read where the user's settings name no language the server writes in: the range of the highest `q` that names English or Korean decides, the first of them for equal `q`, and `*` is English.");
parameter!(DeviceTimeZone: Header "X-Fvoci-Time-Zone", String, False, "The IANA name of the time zone of the device the request comes from (`Asia/Seoul`), as the browser says it. Read where the user's settings leave their time zone to the device (`auto`): the days a welcome board or a copy of a built-in template is moved to, and the day a course schedule, the learning of today, the Today hub and a learner's reviews count as today, and the months an import of notes groups its pages by, are the days it is in that zone, and in UTC where the header is left out. A name that is no zone of the server's database is ignored, and the request goes on.");
parameter!(SnapshotIfNoneMatch: Header "If-None-Match", String, False, "The `ETag` of the snapshot the client keeps, as an answer of this operation told it to the same user: where the snapshot reads the same now, it is answered 304 with no body, and the client shows the one it keeps. A list of tags is compared with each, and `W/` before one is not looked at.");
parameter!(SnsMessageType: Header "x-amz-sns-message-type", SnsMessageTypes, True, "The message's `Type`, as SNS names it; a message without it, or naming another type than its body's, is refused.");
parameter!(TusResumable: Header "Tus-Resumable", String, True, "TUS protocol version (`1.0.0`).");
parameter!(UploadLength: Header "Upload-Length", u64, True, "Total upload size in bytes.");
parameter!(UploadMetadata: Header "Upload-Metadata", String, True, "Comma-separated `key base64value` pairs (`filename`, `containerId` or `purpose=import`, optional `contentType`).");
parameter!(UploadOffset: Header "Upload-Offset", i64, True, "Current byte offset for a TUS `PATCH` request.");
parameter!(UploadChecksum: Header "Upload-Checksum", String, False, "Optional per-PATCH checksum (`sha256 <base64>`). Mismatch answers 460 before advancing offset.");

// -- in the query ----------------------------------------------------------------------

parameter!(LoginOrg: Query "org", String, False, "The identifier of the organization the login page is for. A user's own space has no login page: its identifier is that of no organization here.");
parameter!(LoginEmail: Query "email", String, False, "An email address or domain used to discover an organization with a verified SSO domain claim and an enabled OIDC provider when `org` is omitted.");
parameter!(StartOrg: Query "org", String, True, "The identifier of the organization whose provider the person signs in through. A user's own space has no provider.");
parameter!(CallbackOrg: Path "orgId", String, True, "The organization the sign-in was started for: each has an address of its own to come back to (its provider's `redirectUri`).");
parameter!(OidcIssuer: Query "iss", String, False, "The issuer that answered (RFC 9207), if the provider says: it must be the provider's.");
parameter!(OidcState: Query "state", String, False, "The `state` the sign-in was started with, as the provider sends it back.");
parameter!(OidcCode: Query "code", String, False, "The authorization code the provider gives.");
parameter!(OidcError: Query "error", String, False, "The provider's code of why it did not let the person sign in.");
parameter!(SharedReadToken: Query "readToken", String, True, "The read token of the board, as `getPublicLink` answers it while the board's public link is enabled.");
parameter!(DisableNotify: Query "disableNotify", bool, False, "`true` keeps the change from being told to anybody: the people it newly mentions, or gives a card to, get no notification of it, and board automations do not fire on it.");
parameter!(BodyFormat: Query "format", String, False, "`markdown` gives the body in Markdown (`bodyMarkdown`, with `hasComplexBlocks` and `complexBlocks`) in place of `body`; `json`, or left out, gives `body`. Any other value is refused (400).");
parameter!(CardText: Query "q", String, False, "Only the cards whose title holds this text, whatever the case of its letters; `#12` the card of that number.");
parameter!(CardParent: Query "parentId", String, False, "`root` gives only the top-level cards, a card's identifier only the cards right below it.");
parameter!(CardAssignee: Query "assigneeId", String, False, "Only the cards a property that gives them to people (`person`, `multiPerson`) gives to this user; `me` is the caller.");
parameter!(CardPropertyId: Query "propertyId", String, False, "With `propertyValue`: only the cards whose value of this property is that value, or holds it among its values (an option of a `select` or `multiSelect`, a user of a `person` or `multiPerson`).");
parameter!(CardPropertyValue: Query "propertyValue", String, False, "The value `propertyId` asks for; sent only with it.");
parameter!(UpdatedSince: Query "updatedSince", i64, False, "Only the cards changed at or after this time (`updatedAt`), in milliseconds since the Unix epoch. What is typed in a card's body reaches its `updatedAt` up to ten seconds later: ask again from the last `updatedAt` seen minus ten seconds.");
parameter!(CardSort: Query "sort", String, False, "The order: `created_asc` (the oldest first, as without it), `updated_desc` (the last changed first) or `number_asc` (by number, templates last). Any other value is refused (400).");
parameter!(Compact: Query "compact", bool, False, "`true` gives each card in short (`CompactCard`). Any other value does not.");
parameter!(GraphKindsFilter: Query "kinds", String, False, "The kinds of node the graph shows, separated by commas: `board`, `card`, `wiki`, `page`, `course`, `unit`, `journal`, and `journal_entry`. Left out or empty, every kind. Any other word is refused (400).");
parameter!(GraphCenter: Query "containerId", String, False, "Centers the graph on this board, wiki, journal or course: what is on it, and what links with that. 404 unless it is one of the workspace the user reads, of the kinds asked for: a diary, a container in the trash or of another workspace, one the user does not read and an identifier of nothing are answered alike.");
parameter!(GraphFocusId: Query "focusId", String, False, "Makes the graph local: this card, page, unit or journal entry, and what is one or two links away from it (`depth`), at most 120 nodes. 404 unless it is one on a board, wiki, course or journal of the workspace the user reads, of the kinds asked for: one in a diary, in the trash, of another workspace, one the user does not read and an identifier of nothing are answered alike. Not with `containerId` (400).");
parameter!(GraphDepthParam: Query "depth", BoundedUsize<{ GraphDepth::One.hops() }, { GraphDepth::Two.hops() }>, False, "How many links away from `focusId` a local graph reaches: 1 or 2; left out, 1. Any other value, or a depth without `focusId`, is refused (400).");
parameter!(GraphLimit: Query "limit", BoundedUsize<1, GRAPH_MAX_LIMIT>, False, "The most nodes the graph has, from 1 to 500; left out, 250. Any other value is refused (400).");
parameter!(ContainerKindFilter: Query "kind", String, False, "Only the containers of this kind: `board`, `wiki`, `course`, `trip`, `journal` or `diary` (a personal API token reaches no diary).");
parameter!(ContainerVisibilityFilter: Query "visibility", String, False, "Only the containers of this visibility: `open` or `private`.");
parameter!(ContainerText: Query "q", String, False, "Only the containers whose title holds this text, whatever the case of its letters.");
parameter!(JoinedOnly: Query "joinedOnly", bool, False, "`true` gives only the containers the caller is a member of, not the open ones they are not.");
parameter!(Preview: Query "preview", bool, False, "`true` gives each card its `preview`. Any other value does not, and the cards have none.");
parameter!(AsTemplate: Query "asTemplate", bool, False, "`true` makes the copy a template. Any other value does not.");
parameter!(ToWorkspace: Query "toWorkspace", String, False, "The workspace the copy goes to: one the user works in. Left out, the workspace of the path.");
parameter!(OneBlockId: Query "blockId", String, False, "Asks for the one block with this identifier, in a list of one, and the other parameters are not looked at. 404 if the board has no such block.");
parameter!(ParentId: Query "parentId", String, False, "Asks for the blocks right below the block of this identifier, of the `type` `comment` or `attachment` (any other type, or none, is 400), a page at a time (`page`, `perPage`). A card's sub-cards come from `getSharedCards`, and each one with its body by `blockId`.");
parameter!(BlockTypeFilter: Query "type", String, False, "The type of the blocks asked for, written as the blocks have it: `comment` or `attachment` with `parentId`, `view` without it (the board's views, whole). Anything else is 400.");
parameter!(UnreadOnly: Query "unread", bool, False, "`true` lists only the notifications not read; `false`, or left out, every one. Anything else is 400.");
parameter!(NotificationKindOnly: Query "kind", NotificationKind, False, "Lists only the notifications of this kind (`mention`, `assignment`, ...), and of them only those whose `subject` the user reads now: one that says nothing says no kind either, and a page may hold fewer than `perPage` while more follow. Left out, every kind. Anything else is 400.");
parameter!(ArchivedOnly: Query "archived", bool, False, "`true` lists the notifications put away (`archiveNotification`) in place of those of the inbox; `false`, or left out, the inbox. Anything else is 400.");
parameter!(ReadThrough: Query "through", i64, False, "The time, in milliseconds, up to which the notifications are read: those whose latest happened later (`updatedAt`) stay unread. Left out, now.");
parameter!(Page: Query "page", u32, False, "The page, counted from 0. Left out, the first one. Below 0 or above 2147483647 is 400.");
parameter!(PerPage: Query "perPage", PerPageCount, False, "How many a page has, from 1 to 1000. Left out, 50. Anything else is 400: a longer list is read page after page.");
parameter!(OrgMemberCursorParam: Query "cursor", String, False, "Opaque keyset cursor from `nextCursor` of the previous page (ordered by membership `createdAt` ascending, then `userId`). Anything else is 400.");
parameter!(OrgMemberSearchParam: Query "q", OrgMemberSearchTerm, False, "Case-insensitive substring search against member username, display name, or structured person name (at most 200 characters). Email addresses are never matched.");
parameter!(PendingOrgDeletionLimit: Query "limit", u32, False, "Maximum pending organization deletions per page (1-200, default 50).");
parameter!(PendingOrgDeletionCursorParam: Query "cursor", String, False, "Opaque keyset cursor from `nextCursor` of the previous page (ordered by `purgeDueAt` ascending, then `orgId`). Anything else is 400.");
parameter!(SearchTerm: Query "q", String, False, "What to look for. Without it nothing is found.");
parameter!(TitleTerm: Query "q", BoundedStr<0, MAX_TITLE_TERM_CHARS>, False, "The words to look for in titles, at most 200 characters. Without it, what was changed last is found.");
parameter!(SearchField: Query "field", String, False, "What the term is matched against: `title` (also when left out), or `property_name`, for the boards whose own `properties` object has a member named exactly as the term. Anything else is 400.");
parameter!(ContentText: Query "q", BoundedStr<0, CONTENT_SEARCH_MAX_CHARS>, False, "The words to find, or `#12` (`#00012` normalized to `12`) to match cards by their number across readable boards, at most 200 characters. Without it nothing is found.");
parameter!(ContentKind: Query "kind", String, False, "The kind of thing to find: `card`, `page`, `entry`, `journal_entry`, `unit` or `trip`. Left out, every kind. Anything else is 400.");
parameter!(ContentScope: Query "scope", String, False, "Where to look: `all` (also when left out) for everything; `boards` for cards and `wikis` for pages, as `kind` `card` and `page` are; `papers` for the papers of the library the user reads (for a session of one who works in the workspace: for a guest or a personal API token, nothing); `files` for the cards, pages, entries, journal entries and units by the files they show alone. A `kind` the scope does not hold (`boards` and `page`, `papers` and any kind, `files` and `trip`) is 400, and so is anything else.");
parameter!(JournalBeforeRecordedAt: Query "beforeRecordedAt", i64, False, "Exclusive keyset cursor timestamp (`nextBeforeRecordedAt` from the previous page). Must be provided together with `beforeId`.");
parameter!(JournalBeforeId: Query "beforeId", String, False, "Exclusive keyset cursor entry identifier (`nextBeforeId` from the previous page). Must be provided together with `beforeRecordedAt`.");
parameter!(JournalLimit: Query "limit", BoundedU32<1, JOURNAL_ENTRIES_MAX_LIMIT>, False, "Maximum journal entries returned per page (1-100, default 50).");
parameter!(JournalFrom: Query "from", i64, False, "Optional inclusive lower bound on entry `recordedAt` (milliseconds since Unix epoch).");
parameter!(JournalTo: Query "to", i64, False, "Optional inclusive upper bound on entry `recordedAt` (milliseconds since Unix epoch).");
parameter!(JournalTag: Query "tag", BoundedStr<0, JOURNAL_ENTRY_TAG_MAX_CHARS>, False, "Optional normalized tag filter; only entries carrying this tag are returned.");
parameter!(DaysFrom: Query "from", String, True, "The first day to list, as `2026-11-01`. 400 for what is no day, and where it is left out.");
parameter!(DaysTo: Query "to", String, True, "The last day to list, as `2026-11-30`, at most 365 days after the first. 400 for what is no day, and where it is left out.");
parameter!(ContentLimit: Query "limit", BoundedUsize<1, CONTENT_SEARCH_MAX_LIMIT>, False, "How many hits to answer with at most, from 1 to 50; 20 if left out.");
parameter!(ReviewStatus: Query "status", String, False, "Filter course reviews by completion state: `pending`, `completed`, or `all` (also when left out). Anything else is 400.");
parameter!(ReviewUnitId: Query "unitId", String, False, "Narrows the course review list to reviews for this unit.");
parameter!(NoteKind: Query "kind", String, False, "Filter unit notes by category: `question`, `mistake`, or `review`. Left out, every category. Anything else is 400.");
parameter!(UserSearch: Query "search", String, False, "Narrows the list to users whose name has this text in it. In the text `%` stands for any text and `_` for any one character. Whether the case of letters counts depends on the database the server runs on.");
parameter!(TimeFrom: Query "from", i64, False, "Inclusive start of the window, in milliseconds since the Unix epoch: the entries that started in it, ran into it (`endedAt > from`) or, running, have run into it by now are listed, and `summary` counts only their time from `from` on.");
parameter!(TimeTo: Query "to", i64, False, "Inclusive end of the window, in milliseconds since the Unix epoch: the entries that started by `to` are listed, and `summary` counts only their time up to `to`. Must be greater than or equal to `from` when both are given.");
parameter!(TimeKind: Query "kind", TimeEntryKind, False, "Narrows the list to entries of this kind: `lecture`, `study`, `work` or `other`. Anything else is 400.");
parameter!(TimeBlockId: Query "blockId", String, False, "Narrows the list to entries linked to this card or unit identifier.");
parameter!(TimeContainerId: Query "containerId", String, False, "Narrows the list to entries linked to this board or course identifier.");
parameter!(OperatorUserId: Path "userId", String, True, "The identifier of the target data subject account or pending registration.");
parameter!(OperatorOrgId: Path "orgId", String, True, "The identifier of a live shared organization. Personal spaces are 404.");
parameter!(MailSuppressionId: Path "suppressionId", String, True, "The identifier of a suppression on the list of addresses outgoing mail is not sent to.");
parameter!(OperatorRegisterLimit: Query "limit", u32, False, "Maximum register entries per page (1-200, default 50).");
parameter!(OperatorRegisterBefore: Query "before", String, False, "Exclusive cursor entry identifier from `nextBefore` of the previous page.");
parameter!(MailSuppressionBefore: Query "before", String, False, "Exclusive cursor from `nextBefore` of the previous page, as it was answered. It names a place in the list, not a suppression, so it still reads on after that suppression is lifted. Anything else is 400.");
parameter!(OperatorUninspectedOnly: Query "uninspectedOnly", bool, False, "`true` lists only `operator_audit_log` entries awaiting monthly inspection (`inspectedAt` is absent).");
parameter!(TripStaticMapDay: Query "day", String, False, "Optional calendar date (`YYYY-MM-DD`) to restrict rendered markers and polylines to a single day.");
parameter!(TripStaticMapWidth: Query "width", u16, False, "Image width in pixels (64-640, default 640).");
parameter!(TripStaticMapHeight: Query "height", u16, False, "Image height in pixels (64-640, default 360).");
parameter!(FsrsCardId: Path "fsrsCardId", String, True, "The identifier of a personal FSRS flashcard owned by the caller in the workspace.");
parameter!(FsrsDueOnly: Query "dueOnly", bool, False, "`true` returns only FSRS flashcards currently due (`dueAt <= now`); `false` or omitted returns all matching cards.");
parameter!(FsrsDeckContainerId: Query "deckContainerId", String, False, "Optional course, wiki, or board container UUID to narrow FSRS cards or TSV export to one deck.");
parameter!(FsrsSourceKindParam: Query "sourceKind", String, False, "Optional source anchor kind filter: `wiki`, `card`, `unit`, `file`, `paper`, or `reader`.");
parameter!(FsrsSourceTargetId: Query "sourceTargetId", String, False, "Optional source target identifier filter (page/card/unit/paper UUID or attachment `fileId`).");
parameter!(FsrsTagFilter: Query "tag", String, False, "Optional exact tag filter for personal FSRS flashcards.");
parameter!(FsrsLimit: Query "limit", BoundedU32<1, FSRS_LIST_MAX_LIMIT>, False, "Maximum number of FSRS flashcards returned (1-500, default 100).");
parameter!(SealsBefore: Query "before", i64, False, "Lists only the seals of versions below this one: the `version` of the last seal of the page before, to read the next. Omitted, the newest.");
parameter!(SealsLimit: Query "limit", BoundedU32<1, SEAL_LIST_MAX>, False, "The most seals listed (1-100, default 100). A page shorter than this is the last.");
parameter!(FsrsExportBom: Query "bom", bool, False, "`true` (default) prefixes the Anki `.tsv` export with a UTF-8 BOM for Excel and Anki compatibility; `false` omits the BOM.");
parameter!(RoutineId: Path "routineId", String, True, "The identifier of a routine of the workspace.");
parameter!(RoutineLogDate: Path "logDate", String, True, "A day, `YYYY-MM-DD`: today or one of the 13 days before it, in the reader's time zone.");
parameter!(RoutineFrom: Query "from", String, False, "The first day of the logs read, `YYYY-MM-DD`; with `to`, at most 371 days before it. Without both, this ISO week and the 52 before it, to today.");
parameter!(RoutineTo: Query "to", String, False, "The last day of the logs read, `YYYY-MM-DD`; with `from`.");
parameter!(GoalId: Path "goalId", String, True, "The identifier of a goal of the workspace.");
parameter!(GoalKeyResultId: Path "keyResultId", String, True, "The identifier of a key result of the goal.");
parameter!(GoalCheckinId: Path "checkinId", String, True, "The identifier of a check-in of the goal.");
parameter!(GoalPeriod: Query "period", String, False, "Only the goals of this period label (`2026 Q4`).");
parameter!(GoalStatusFilter: Query "status", GoalStatus, False, "Only the goals in this status.");
parameter!(GoalIncludeArchived: Query "includeArchived", bool, False, "`true` lists the archived goals too, after the others; `false` or omitted leaves them out.");
parameter!(GoalSearch: Query "q", BoundedStr<0, GOAL_SEARCH_MAX_CHARS>, False, "Words each of which the title, the description or the period label holds, in any case (at most 200 characters).");
parameter!(GoalCheckinCursor: Query "cursor", String, False, "The `nextCursor` of the page before; omitted for the newest check-ins.");
parameter!(GoalCheckinLimit: Query "limit", BoundedU32<1, CHECKIN_PAGE_MAX>, False, "The most check-ins of the page (1-50, default 20).");
parameter!(DavNodeId: Path "nodeId", String, True, "The identifier of a soft-deleted WebDAV file or folder in Trash.");
parameter!(TrashDavScope: Query "scope", String, False, "Optional WebDAV trash scope: `workspace` (default, workspace admins: the workspace's drive and the admin's own personal drive in this organization) or `personal` (caller's private personal WebDAV root in this organization).");
parameter!(WaitlistEntryId: Path "waitlistEntryId", String, True, "The identifier of a signup waitlist entry.");
parameter!(FeedbackId: Path "feedbackId", String, True, "The identifier of a stored native feedback submission.");
parameter!(CatalogId: Path "catalogId", String, True, "The identifier of a taste and place catalog of the workspace.");
parameter!(CatalogEntryId: Path "entryId", String, True, "The identifier of an entry of the catalog of the path.");
parameter!(CatalogFilterId: Query "catalogId", String, False, "The one catalog whose entries are listed or counted; every catalog of the workspace when left out.");
parameter!(CatalogMinRating: Query "minRating", String, False, "The lowest rating in stars, in halves (`0.5` to `5`, as `3` or `3.5`); unrated entries are left out.");
parameter!(CatalogTag: Query "tag", String, False, "A tag every entry listed has (a leading `#` is dropped).");
parameter!(CatalogYear: Query "year", String, False, "The year (`YYYY`) the entries were experienced in.");
parameter!(CatalogHasLocation: Query "hasLocation", bool, False, "`true` lists the entries on the map alone, `false` those off it.");
parameter!(CatalogSearch: Query "q", String, False, "Words each in the title, subtitle, one-line review, place name or region of every entry listed (at most 10 words).");
parameter!(CatalogCursor: Query "cursor", String, False, "The `nextCursor` of the previous page.");
parameter!(CatalogLimit: Query "limit", BoundedU32<1, CATALOG_MAX_ENTRY_PAGE>, False, "How many entries a page has at most (1-500, default 60).");
parameter!(CatalogCoverVersion: Query "v", String, False, "The `version` of the cover, which a client puts in its address so that a new photo is not read from a cache; not read by the server.");
parameter!(LibraryIdParam: Query "libraryId", String, True, "Zotero library identifier (`users/<id>` or `groups/<id>`).");
parameter!(OptionalLibraryIdParam: Query "libraryId", String, False, "Optional Zotero library identifier filter (`users/<id>` or `groups/<id>`).");
parameter!(LibraryItemKeyParam: Query "itemKey", String, False, "Optional 8-character uppercase Zotero parent item key filter (`^[A-Z0-9]{8}$`).");
parameter!(LibrarySyncWorkspaceId: Path "workspaceId", String, True, "The identifier of the workspace. Authenticated with a `library_sync` device token: 403 if the token is pinned to a different workspace, and 404 unless the token owner works in the workspace as a non-guest member.");
parameter!(LibrarySyncCardsLimit: Query "limit", i64, False, "Maximum number of matching cards returned, from 1 to 25; 20 if left out.");
parameter!(LibrarySyncListLimit: Query "limit", u32, False, "Maximum number of records per page, from 1 to 200; 100 if left out.");
parameter!(LibrarySyncAfter: Query "after", String, False, "Opaque pagination cursor from `nextCursor` of the previous page. Anything else is 400.");
parameter!(ReaderWorkspaceId: Path "workspaceId", String, True, "The identifier of the workspace. 404 unless the user of the session works in it, a member who is no guest; and 404 for the workspace of the user's own space, which has no reader: nothing of it is sent out to fetch.");
parameter!(ReaderFeedId: Path "readerFeedId", String, True, "The identifier of a feed the workspace subscribes to.");
parameter!(ReaderItemId: Path "readerItemId", String, True, "The identifier of an item of the workspace's reader.");
parameter!(ReaderHighlightId: Path "highlightId", String, True, "The identifier of a highlight of the item of the path.");
parameter!(ReaderViewParam: Query "view", String, False, "Which items: `inbox` (not archived; also when left out), `starred`, `archive` or `all`. Anything else is 400.");
parameter!(ReaderFeedFilter: Query "feedId", String, False, "Only the entries of this feed of the workspace.");
parameter!(ReaderTagFilter: Query "tag", String, False, "Only the items with this tag.");
parameter!(ReaderSearch: Query "q", BoundedStr<0, READER_SEARCH_MAX_CHARS>, False, "Only the items whose title, excerpt or text holds every word of this, in any letter case: at most 8 words and 200 characters.");
parameter!(ReaderUnreadOnly: Query "unread", bool, False, "`true` lists only the items not read.");
parameter!(ReaderCursor: Query "cursor", String, False, "`nextCursor` of the page before. Anything else is 400.");
parameter!(ReaderLimit: Query "limit", BoundedU32<1, READER_MAX_PAGE_ITEMS>, False, "The most items of the page, 1 to 100; 30 if left out.");
parameter!(ReaderForce: Query "force", bool, False, "`true` reads the feed before its 15 minutes have passed: at most once a minute (429 sooner).");
parameter!(InlineCommentBlockId: Path "blockId", String, True, "The identifier of a live Wiki page, Board card, or Course unit in the workspace. Diaries, trashed blocks, and unreadable blocks answer 404.");
parameter!(InlineCommentThreadId: Path "threadId", String, True, "The identifier of an inline comment thread anchored to the block of the path.");
parameter!(InlineCommentMessageId: Path "messageId", String, True, "The identifier of a message inside the inline comment thread of the path.");
parameter!(InlineCommentStatusParam: Query "status", String, False, "Filter inline comment threads by status: `open`, `resolved`, or `all` (also when left out). Anything else is 400.");
parameter!(LibraryItemKeyPath: Path "itemKey", String, True, "8-character uppercase Zotero item key.");
parameter!(LibraryItemKeyQuery: Query "itemKey", String, False, "8-character uppercase Zotero item key.");
parameter!(LibraryDavNodeIdPath: Path "davNodeId", String, True, "WebDAV resource UUID backing a library document.");
parameter!(LibraryDavNodeIdQuery: Query "davNodeId", String, False, "WebDAV resource UUID backing a library document.");
parameter!(LibraryOwnerIdParam: Query "ownerId", String, False, "Owning member user UUID when disambiguating shared library items.");
parameter!(ZoteroLibraryIdParam: Query "libraryId", String, False, "Zotero library identifier (`users/<id>` or `groups/<id>`), default `users/1`.");
parameter!(LibraryScopeParam: Query "scope", String, False, "Visibility filter: `all` (default), `mine`, or `shared`.");
parameter!(LibraryLimitParam: Query "limit", u32, False, "Maximum items returned.");
parameter!(LibrarySearchLimitParam: Query "limit", BoundedUsize<1, PAPER_SEARCH_MAX_LIMIT>, False, "Maximum paper hits returned (1..=50; default 20).");
parameter!(LibraryOffsetParam: Query "offset", u32, False, "Zero-based pagination offset.");
parameter!(LibraryQueryParam: Query "q", BoundedStr<1, PAPER_SEARCH_MAX_QUERY_CHARS>, True, "Search query in Korean, English, or mixed scripts (1..=400 characters).");
parameter!(LibraryFromPage: Query "fromPage", u32, False, "Inclusive 1-based starting page number (default 1).");
parameter!(LibraryToPage: Query "toPage", u32, False, "Inclusive 1-based ending page number (at most 10 pages per request).");
parameter!(LibraryFormatParam: Query "format", String, False, "Bibliography format: `bibtex`, `ris`, `enw` or `endnote` (EndNote XML); auto-detected if omitted.");
parameter!(CitekeysParam: Query "keys", String, True, "Citation keys, separated by commas (at most 50).");
parameter!(ExportFormatParam: Query "format", String, False, "Bibliography format: `bibtex` (the default) or `ris`.");
parameter!(LibraryVisibilityParam: Query "visibility", String, False, "Initial visibility: `owner` (private by default) or `workspace`.");
parameter!(CitationId: Path "citationId", String, True, "Paper citation UUID.");
parameter!(SyncedBlockId: Path "syncedBlockId", String, True, "The identifier of a workspace bi-directional synced block.");
