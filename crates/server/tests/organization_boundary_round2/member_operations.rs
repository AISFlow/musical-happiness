//! Every operation of the contract asked by a plain member (no administrator of the
//! workspace or of the organization) of the first organization and of one made later by
//! signing up: each is answered with the same status in both.

#[path = "member_operations/catalog.rs"]
mod catalog;
#[path = "member_operations/goals.rs"]
mod goals;
#[path = "member_operations/inline_comments.rs"]
mod inline_comments;
#[path = "member_operations/library.rs"]
mod library;
#[path = "member_operations/lists.rs"]
mod lists;
#[path = "member_operations/reader.rs"]
mod reader;
#[path = "member_operations/routines.rs"]
mod routines;
#[path = "member_operations/sharing.rs"]
mod sharing;

use std::collections::BTreeMap;

use lists::{MEMBER_READ_OPERATIONS, NOT_THERE_FOR_A_MEMBER, journal_with_entry};
use sharing::share_and_join;

use reqwest::Method;
use reqwest::multipart::{Form, Part};
use serde_json::{Value, json};

use super::common::{Client, PASSWORD, Setup, TestServer};
use super::{OrgRole, WorkspaceRole, open};

/// What the sweep names in one organization, made by its founder, and the plain member
/// who asks.
struct Named {
    member: Client,
    member_id: String,
    org: String,
    workspace: String,
    board: String,
    view: String,
    /// An intake form of the founder's on the board, which takes no cards.
    form: String,
    /// A rule of the founder's on the board.
    automation: String,
    card: String,
    card_comment: String,
    /// An attachment of the founder's on the card.
    attachment: String,
    /// A wiki for everybody in the workspace, which the member joined, a page of it, and
    /// a comment of the founder's on the page.
    wiki: String,
    page: String,
    comment: String,
    synced_block: String,
    /// A course for everybody in the workspace, which the member joined, a unit of it, and
    /// a comment of the founder's on the unit.
    course: String,
    unit: String,
    course_comment: String,
    meeting: String,
    exam: String,
    /// Personal review, study note, and FSRS card the member created on `unit`.
    review: String,
    note: String,
    fsrs_card: String,
    /// A routine of the workspace the member made, with a day of today.
    routine: String,
    /// A catalog the member made, and an entry of it with a cover photo.
    catalog: String,
    catalog_entry: String,
    /// A trip for everybody in the workspace, which the member joined, with seeded items.
    trip: TripFixtures,
    journal: String,
    journal_entry: String,
    file: String,
    upload: String,
    category: String,
    invitation: String,
    invitation_id: String,
    read_token: String,
    /// The read token of the wiki, which is shared too: the pages of a link are a wiki's.
    wiki_token: String,
    /// The read token of the course, which is shared too: the units of a link are a course's.
    course_token: String,
    /// The read token of the trip, which is shared too.
    trip_token: String,
    journal_token: String,
    /// A team of the workspace with a role on the board, which the member is in.
    team: String,
    /// What the member was told: that the founder named them in a card of the board.
    notification: String,
    /// A running time entry the member started on the card.
    time_entry: String,
    /// The member's inline thread on the card and its first message.
    inline_thread: [String; 2],
    /// The founder's goal, its key result counting the board's cards, and its check-in.
    goal: [String; 3],
    reader: reader::ReaderFixtures,
    /// Library item, DAV file, and card/block citations seeded for Wave 25B.
    library: library::LibraryFixtures,
}

/// The identifier of a comment that `founder` writes on `card` of `board`.
async fn commented(founder: &Client, at: &str, board: &str, card: &Value) -> String {
    let comment = founder
        .post(
            &format!("{at}/boards/{board}/cards/{}/comments", text(card, "id")),
            &json!({"body": {"type": "doc", "content": [{"type": "paragraph", "content": [{"type": "text", "text": "card comment"}]}]}}),
        )
        .await
        .value();
    text(&comment, "id")
}

/// The identifier of an attachment of `file` that `founder` puts on `card` of `board`.
async fn attached(founder: &Client, at: &str, board: &str, card: &Value, file: &Value) -> String {
    let attachment = founder
        .post(
            &format!("{at}/boards/{board}/cards/{}/attachments", text(card, "id")),
            &json!({"fileId": text(file, "fileId")}),
        )
        .await
        .value();
    text(&attachment, "id")
}

/// The operations the contract publishes: method, path and identifier, in its order.
fn operations() -> Vec<(String, String, String)> {
    let contract: Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../contracts/openapi.json"
    )))
    .expect("the contract is JSON");
    let mut operations = Vec::new();
    for (template, methods) in contract["paths"].as_object().expect("paths") {
        for (method, operation) in methods.as_object().expect("operations") {
            if let Some(id) = operation["operationId"].as_str() {
                operations.push((method.to_uppercase(), template.clone(), id.to_owned()));
            }
        }
    }
    // What takes the member off the board, or a thing away, goes after the rest (a
    // catalog entry's cover before the entry, the entry before its catalog), then the
    // member's leaving the organization, whose session stays, and what ends the member's
    // session last, so that everything else is asked first.
    let rank = |id: &str| match id {
        "logout" => 5,
        "changePassword" | "leaveOrganization" => 4,
        "deleteCatalog" => 3,
        "deleteCatalogEntry" => 2,
        "leaveContainer"
        | "deleteContainer"
        | "deleteBoardView"
        | "batchDeleteCards"
        | "deletePage"
        | "deleteUnit"
        | "deleteJournalEntry"
        | "deleteCourseMeeting"
        | "deleteCourseExam"
        | "deleteUnitReview"
        | "deleteUnitNote"
        | "deleteFsrsCard"
        | "deleteGoal"
        | "deleteGoalKeyResult"
        | "deleteGoalCheckin"
        | "deleteCatalogEntryCover"
        | "deleteReaderFeed"
        | "deleteReaderItem"
        | "deleteReaderHighlight"
        | "deleteRoutine"
        | "deleteCourseSchedule"
        | "deleteTripTraveler"
        | "deleteTripNote"
        | "deleteTripExpense"
        | "tusTerminate"
        | "deleteCategory"
        | "deleteTimeEntry"
        | "deleteInlineCommentMessage"
        | "deleteCalendarFeed"
        | "deleteSyncedBlock"
        | "deleteCardCitation"
        | "deleteBlockCitation"
        | "deleteAppearance"
        | "removeWorkspaceMember"
        | "removeMember" => 1,
        _ => 0,
    };
    operations.sort_by_key(|(_, _, id)| rank(id));
    operations
}

impl Named {
    /// `template` with the container a link reads in it: the pages of a link are read by
    /// the wiki's link, the units by the course's, a trip's and a journal's routes by their
    /// own links, and its other routes by the board's (named later, as every board is).
    fn linked(&self, template: &str) -> String {
        let container = if template.starts_with("/api/v1/shared/{containerId}/pages") {
            &self.wiki
        } else if template.starts_with("/api/v1/shared/{containerId}/units") {
            &self.course
        } else if template.starts_with("/api/v1/shared/{containerId}/trip") {
            &self.trip.trip
        } else if template.starts_with("/api/v1/shared/{containerId}/journal") {
            &self.journal
        } else {
            return template.to_owned();
        };
        template.replacen("{containerId}", container, 1)
    }

    fn path(&self, template: &str) -> String {
        let template = self.linked(template);
        let comment = if template.contains("/courses/") {
            &self.course_comment
        } else if template.contains("/trips/") {
            &self.trip.note_comment
        } else if template.contains("/cards/") {
            &self.card_comment
        } else {
            &self.comment
        };
        let entry_id = if template.starts_with("/api/v1/users/me/time/") {
            &self.time_entry
        } else if template.contains("/journals/") || template.contains("/journal/entries/") {
            &self.journal_entry
        } else if template.contains("/catalogs/") {
            &self.catalog_entry
        } else {
            &self.card
        };
        let citation_id = if template.contains("/cards/") {
            &self.library.card_citation
        } else {
            &self.library.block_citation
        };
        let note_id = if template.contains("/trips/") {
            &self.trip.note
        } else {
            &self.note
        };
        let mut out = goals::fill(template.trim_start_matches("/api/v1"), &self.goal);
        out = inline_comments::fill(&out, &self.inline_thread);
        out = routines::routine_path(&out, &self.routine);
        for (pat, val) in [
            ("{workspaceId}", self.workspace.as_str()),
            ("{orgId}", &self.org),
            ("{containerId}", &self.board),
            ("{boardId}", &self.board),
            ("{viewId}", &self.view),
            ("{formId}", &self.form),
            ("{automationId}", &self.automation),
            ("{cardId}", &self.card),
            ("{fsrsCardId}", &self.fsrs_card),
            ("{catalogId}", &self.catalog),
            ("{readerFeedId}", &self.reader.feed),
            ("{readerItemId}", self.reader.item_of(&template)),
            ("{highlightId}", &self.reader.highlight),
            ("{attachmentId}", &self.attachment),
            ("{blockId}", &self.card),
            ("{targetKind}", "block"),
            ("{targetId}", &self.card),
            ("{wikiId}", &self.wiki),
            ("{pageId}", &self.page),
            ("{commentId}", comment),
            ("{courseId}", &self.course),
            ("{unitId}", &self.unit),
            ("{meetingId}", &self.meeting),
            ("{examId}", &self.exam),
            ("{reviewId}", &self.review),
            ("{noteId}", note_id),
            ("{tripId}", &self.trip.trip),
            ("{travelerId}", &self.trip.traveler),
            ("{expenseId}", &self.trip.expense),
            // No workspace of an organization has a diary: the board named as one is
            // none, in either organization.
            ("{diaryId}", &self.board),
            ("{journalId}", &self.journal),
            ("{entryId}", entry_id),
            ("{fileId}", &self.file),
            ("{uploadId}", &self.upload),
            ("{userId}", &self.member_id),
            ("{categoryId}", &self.category),
            ("{invitationId}", &self.invitation_id),
            ("{teamId}", &self.team),
            ("{notificationId}", &self.notification),
            ("{itemKey}", &self.library.item_key),
            ("{davNodeId}", &self.library.dav_node_id),
            ("{citationId}", citation_id),
            ("{syncedBlockId}", &self.synced_block),
        ] {
            out = out.replace(pat, val);
        }
        lists::fill_static_placeholders(&out)
    }

    fn body(&self, operation: &str) -> Value {
        match operation {
            "getWorkspaceUsersById" => json!([self.member_id]),
            "resolveReferences" => json!([self.card, self.page, self.unit]),
            "reorderCardProperties" => json!([]),
            "importArchive" | "inspectMigration" | "commitMigration" => {
                json!({ "uploadId": self.upload })
            }
            "previewInvitation" => json!({ "token": self.invitation }),
            "patchMe" => json!({ "customName": "a member" }),
            "patchUnitNote" => json!({ "content": "updated note" }),
            "createFsrsCard" => json!({ "cardKind": "qa", "front": "Q", "back": "A" }),
            "reviewFsrsCard" => json!({ "rating": "good" }),
            "importAnkiTsv" => json!({ "content": "Q\tA\n" }),
            "createRoutine" => json!({ "title": "R", "kind": "check" }),
            "patchRoutine" => json!({ "title": "R" }),
            "putRoutineLog" => json!({ "value": 1 }),
            "createGoal" | "createGoalKeyResult" => json!({ "title": "Member's" }),
            "createGoalCheckin" => json!({ "status": "at_risk", "progressNote": "Half" }),
            "startTimeEntry" => {
                json!({ "workspaceId": self.workspace, "blockId": self.card, "kind": "work" })
            }
            "createTimeEntry" => json!({
                "workspaceId": self.workspace,
                "blockId": self.unit,
                "kind": "lecture",
                "startedAt": 1_000,
                "endedAt": 2_000,
            }),
            "patchTimeEntry" => json!({ "note": "updated" }),
            // The card the member is on: the organization has the assistant off.
            "aiAssist" => {
                json!({ "containerId": self.board, "blockId": self.card, "action": "summarize" })
            }
            "parseTripLocation" => json!({ "text": "36.1069, -112.1129" }),
            "searchTripPlaces" => json!({ "query": "Grand Canyon" }),
            "computeTripRoute" => json!({
                "origin": { "lat": 36.1069, "lng": -112.1129 },
                "destination": { "lat": 36.2, "lng": -112.2 },
                "transitMode": "drive"
            }),
            "batchUpdateLibraryVisibility" => json!({
                "items": [{ "libraryId": "users/1", "itemKey": self.library.item_key }],
                "visibility": "workspace"
            }),
            "createCardCitation" | "createBlockCitation" => json!({
                "itemKey": self.library.item_key,
                "page": 1,
                "quote": "sweep citation"
            }),
            "ingestPaperIdentifier" => json!({ "identifier": "not-a-valid-doi" }),
            _ => inline_comments::body(operation).unwrap_or_else(|| self.reader.body(operation)),
        }
    }

    /// Asks every operation as the member: the status of each, by its identifier.
    async fn sweep(&self) -> BTreeMap<String, u16> {
        // An answer that sends the member elsewhere (the sign-in callback's, to
        // `server_url`) is the answer: what is there is not the server's.
        let member = self.member.not_following_redirects();
        let mut answers = BTreeMap::new();
        for (method, template, operation) in operations() {
            let path = self.path(&template);
            assert!(
                !path.contains('{'),
                "unfilled parameter of {operation}: {path}"
            );
            let path = if template.starts_with("/api/v1/shared/{containerId}/pages") {
                format!("{path}?readToken={}", self.wiki_token)
            } else if template.starts_with("/api/v1/shared/{containerId}/units") {
                format!("{path}?readToken={}", self.course_token)
            } else if template.starts_with("/api/v1/shared/{containerId}/trip") {
                format!("{path}?readToken={}", self.trip_token)
            } else if template.starts_with("/api/v1/shared/{containerId}/journal") {
                format!("{path}?readToken={}", self.journal_token)
            } else if template.starts_with("/api/v1/shared/") {
                format!("{path}?readToken={}", self.read_token)
            } else {
                path
            };
            let mut request = member
                .request(method.parse().expect("a method"), &path)
                .json(&self.body(&operation));
            if operation == "tusHead" {
                request = request.header("Tus-Resumable", "1.0.0");
            }
            let response = Client::send(request).await;
            answers.insert(operation, response.status.as_u16());
        }
        answers
    }
}

/// Writes a body to the card: a version of it, which the member reads.
async fn write_a_body(founder: &Client, at: &str, card: &Value) {
    founder
        .patch(
            &format!("{at}/cards/{}", text(card, "id")),
            &json!({"readAt": card["updatedAt"], "body": {"type": "doc", "content": [
                {"type": "paragraph", "content": [{"type": "text", "text": "a body"}]}]}}),
        )
        .await
        .check_ok();
}

/// A view of the board, an intake form of it that takes no cards, and a rule of it, by
/// the founder.
async fn view_form_and_rule(
    founder: &Client,
    at: &str,
    board: &str,
    name: &str,
) -> (String, String, String) {
    let view = founder
        .post(
            &format!("{at}/boards/{board}/views"),
            &json!({"title": format!("{name} view"), "viewType": "board"}),
        )
        .await
        .value();
    let form = founder
        .post(
            &format!("{at}/boards/{board}/forms"),
            &json!({"title": format!("{name} form"), "enabled": false}),
        )
        .await
        .value();
    let rule = founder
        .post(
            &format!("{at}/boards/{board}/automations"),
            &json!({"name": format!("{name} rule"), "trigger": {"type": "commentAdded"},
                    "actions": [{"type": "addComment", "text": "Seen."}]}),
        )
        .await
        .value();
    (
        text(&view["view"], "id"),
        text(&form, "id"),
        text(&rule, "id"),
    )
}

/// Signs up `name` with an organization of that name, and makes, as its founder, what the sweep
/// names; then lets a plain member in by a link for members.
async fn organization(server: &TestServer, name: &str, site: &str) -> Named {
    let founder = sign_up(server, name).await;
    let workspaces = founder.get("/users/me/workspaces").await.value();
    let workspace = text(&workspaces[0], "id");
    let org = text(&workspaces[0], "orgId");
    let at = format!("/w/{workspace}");
    let board = open_board(&founder, &at, name).await;
    let (view, form, automation) = view_form_and_rule(&founder, &at, &board, name).await;
    let card = founder
        .post(
            &format!("{at}/boards/{board}/cards"),
            &json!({"title": format!("{name} card")}),
        )
        .await
        .value();
    let card_comment = commented(&founder, &at, &board, &card).await;
    let (wiki, page, comment, synced_block) = wiki_with_a_page(&founder, &at, name).await;
    let (course, unit, course_comment, meeting, exam) =
        course_with_a_unit(&founder, &at, name).await;
    let trip = trip_with_items(&founder, &at, name).await;
    let (journal, journal_entry) = journal_with_entry(&founder, &at, name).await;
    write_a_body(&founder, &at, &card).await;
    let file = file_on(&founder, &at, &board).await;
    let attachment = attached(&founder, &at, &board, &card, &file).await;
    let (invitation, member) = invited_member(server, &founder, &at, name).await;
    let member_id = member.me().await.id;
    let categories = member.get(&format!("{at}/categories")).await.value();
    let shared: [&str; 5] = [&board, &wiki, &course, &trip.trip, &journal];
    let [rt, wt, ct, tt, jt] = share_and_join(&founder, &member, &at, shared).await;
    let (review, note, fsrs_card) = member_review_and_note(&member, &at, &course, &unit).await;
    let (catalog, catalog_entry) = catalog::member_catalog(&member, &at).await;
    let reader = reader::ReaderFixtures::kept_by(&member, &at, site, name).await;
    let routine = routines::routine_of(&member, &at).await;
    let notification = told_of_a_mention(server, &founder, &member, &at, &board).await;
    let card_id = text(&card, "id");
    let (upload, time_entry) =
        member_card_activity(&member, &at, &workspace, &board, &card_id, &member_id).await;
    let inline_thread = inline_comments::member_thread(&member, &at, &card_id).await;
    let team = team_on_board(&founder, &at, &board, &member_id).await;
    let library = library::seed(
        server,
        &founder,
        &member,
        (&org, &at, &board, &card_id, name),
    )
    .await;
    plain_member(server, &member_id, &workspace).await;
    Named {
        goal: goals::goal_on_the_board(&founder, &at, &board).await,
        member,
        member_id,
        category: text(&categories[0], "id"),
        view,
        form,
        automation,
        card: card_id,
        card_comment,
        attachment,
        read_token: rt,
        wiki_token: wt,
        course_token: ct,
        trip_token: tt,
        journal_token: jt,
        trip,
        journal,
        journal_entry,
        file: text(&file, "fileId"),
        upload,
        invitation: text(&invitation, "token"),
        invitation_id: text(&invitation, "id"),
        org,
        workspace,
        board,
        wiki,
        page,
        comment,
        synced_block,
        course,
        unit,
        course_comment,
        meeting,
        exam,
        review,
        note,
        fsrs_card,
        routine,
        catalog,
        catalog_entry,
        team,
        notification,
        time_entry,
        inline_thread,
        reader,
        library,
    }
}

/// The identifier of an open board that `founder` makes in the workspace at `at`.
async fn open_board(founder: &Client, at: &str, name: &str) -> String {
    let board = founder
        .post(
            &format!("{at}/boards"),
            &json!({"title": format!("{name} board"), "visibility": "open"}),
        )
        .await
        .value();
    text(&board, "id")
}

/// A file `founder` puts on the board: the answer that names it.
async fn file_on(founder: &Client, at: &str, board: &str) -> Value {
    Client::send(
        founder
            .request(Method::POST, &format!("{at}/containers/{board}/files"))
            .multipart(Form::new().part("file", Part::bytes(b"of it".to_vec()).file_name("a.txt"))),
    )
    .await
    .value()
}

async fn member_card_activity(
    member: &Client,
    at: &str,
    workspace: &str,
    board: &str,
    card_id: &str,
    member_id: &str,
) -> (String, String) {
    member
        .post(
            &format!("{at}/subscriptions"),
            &json!({"blockType": "card", "blockId": card_id, "userId": member_id}),
        )
        .await
        .check_created();
    let upload_id = crate::open_tus_file_http(member, at, board, "later.bin", 1).await;
    let started_time = member
        .post(
            "/users/me/time/start",
            &json!({"workspaceId": workspace, "blockId": card_id, "kind": "work"}),
        )
        .await
        .value();
    (upload_id, text(&started_time["entry"], "id"))
}

/// A course of the workspace at `at` for everybody in it, with a unit (two body versions),
/// a comment on it, a meeting, and an exam.
async fn course_with_a_unit(
    founder: &Client,
    at: &str,
    name: &str,
) -> (String, String, String, String, String) {
    let course = founder
        .post(
            &format!("{at}/courses"),
            &json!({"title": format!("{name} course"), "visibility": "open"}),
        )
        .await
        .value();
    let course = text(&course, "id");
    let unit = founder
        .post(
            &format!("{at}/courses/{course}/units"),
            &json!({"title": format!("{name} unit")}),
        )
        .await
        .value();
    let said = json!({"type": "doc", "content": [{"type": "paragraph", "content": [
        {"type": "text", "text": format!("{name} unit comment")}]}]});
    let at_unit = format!("{at}/courses/{course}/units/{}", text(&unit, "id"));
    let mut read_at = unit["updatedAt"].clone();
    let again = json!({"type": "doc", "content": [{"type": "paragraph", "content": [
        {"type": "text", "text": format!("{name} unit body again")}]}]});
    for body in [said.clone(), again] {
        let written = founder
            .patch(&at_unit, &json!({"readAt": read_at, "body": body}))
            .await;
        written.check_ok();
        read_at = written.value()["updatedAt"].clone();
    }
    let unit = text(&unit, "id");
    let comment = founder
        .post(
            &format!("{at}/courses/{course}/units/{unit}/comments"),
            &json!({ "body": said }),
        )
        .await
        .value();
    let meeting = founder
        .post(
            &format!("{at}/courses/{course}/meetings"),
            &json!({"title": format!("{name} meeting"), "startsAt": 1_800_000_000_000_i64}),
        )
        .await
        .value();
    let exam = founder
        .post(
            &format!("{at}/courses/{course}/exams"),
            &json!({"title": format!("{name} exam"), "maxScore": 100.0}),
        )
        .await
        .value();
    (
        course,
        unit,
        text(&comment, "id"),
        text(&meeting, "id"),
        text(&exam, "id"),
    )
}

/// Trip fixture identifiers seeded for the member sweep.
struct TripFixtures {
    trip: String,
    traveler: String,
    /// A note of the founder's, with a body written whole (a version of it is kept),
    /// and a comment of the founder's on it.
    note: String,
    note_comment: String,
    expense: String,
}

async fn trip_with_items(founder: &Client, at: &str, name: &str) -> TripFixtures {
    let trip = founder
        .post(
            &format!("{at}/trips"),
            &json!({"title": format!("{name} trip"), "visibility": "open"}),
        )
        .await
        .value();
    let trip = text(&trip, "id");
    let base = format!("{at}/trips/{trip}");
    let post = async |suffix: &str, body: Value| -> Value {
        founder
            .post(&format!("{base}/{suffix}"), &body)
            .await
            .value()
    };
    let traveler = text(
        &post("travelers", json!({"name": format!("{name} traveler")})).await,
        "id",
    );
    let note = post(
        "notes",
        json!({"title": format!("{name} day"), "dayDate": "2026-07-10"}),
    )
    .await;
    let note_id = text(&note, "id");
    founder
        .patch(
            &format!("{base}/notes/{note_id}"),
            &json!({"readAt": note["updatedAt"], "body": {"type": "doc", "content": [
                {"type": "paragraph", "content": [{"type": "text", "text": "09:00 36.1069, -112.1129"}]}]}}),
        )
        .await
        .check_ok();
    let comment = post(
        &format!("notes/{note_id}/comments"),
        json!({"body": {"type": "doc", "content": [
            {"type": "paragraph", "content": [{"type": "text", "text": "a comment"}]}]}}),
    )
    .await;
    let expense = post(
        "expenses",
        json!({
            "expenseDate": "2026-07-10",
            "title": format!("{name} meal"),
            "amountMinor": 2500,
            "currency": "USD"
        }),
    )
    .await;
    TripFixtures {
        trip,
        traveler,
        note: note_id,
        note_comment: text(&comment, "id"),
        expense: text(&expense, "id"),
    }
}

/// Schedules one personal review, note, and FSRS card for `member` on `unit`.
async fn member_review_and_note(
    member: &Client,
    at: &str,
    course: &str,
    unit: &str,
) -> (String, String, String) {
    let review = member
        .post(
            &format!("{at}/courses/{course}/units/{unit}/reviews"),
            &json!({"intervalDays": 3}),
        )
        .await
        .value();
    let note = member
        .post(
            &format!("{at}/courses/{course}/units/{unit}/notes"),
            &json!({"kind": "question", "content": "personal note"}),
        )
        .await
        .value();
    let fsrs_card = member
        .post(
            &format!("{at}/learning/fsrs/cards"),
            &json!({
                "cardKind": "cloze",
                "front": "Member {{c1::flashcard}}",
                "source": { "kind": "unit", "containerId": course, "targetId": unit }
            }),
        )
        .await
        .value();
    (
        text(&review, "id"),
        text(&note, "id"),
        text(&fsrs_card, "id"),
    )
}

/// The founder names the member in a card of the board, which the member reads, and
/// the server tells them: the identifier of what the member was told.
async fn told_of_a_mention(
    server: &TestServer,
    founder: &Client,
    member: &Client,
    at: &str,
    board: &str,
) -> String {
    let member_id = member.me().await.id;
    founder
        .post(
            &format!("{at}/boards/{board}/cards"),
            &json!({"title": "A card that names the member",
                "body": {"type": "doc", "content": [{"type": "paragraph", "content": [
                    {"type": "mention", "attrs": {"userId": member_id}}]}]}}),
        )
        .await
        .check_created();
    fvoci_server::app::tend_notifications(&server.app).await;
    let told = member.get("/notifications").await.value();
    assert_eq!(
        told.as_array().map(Vec::len),
        Some(1),
        "the member is told of the one mention: {told}"
    );
    text(&told[0], "id")
}

/// The invitation for members the founder makes in the workspace at `at`, and the
/// member who signs up by it and is logged in.
async fn invited_member(
    server: &TestServer,
    founder: &Client,
    at: &str,
    name: &str,
) -> (Value, Client) {
    let invitation = founder
        .post(&format!("{at}/invitations"), &json!({"role": "member"}))
        .await
        .value();
    let member_name = format!("{name}-member");
    let accepted = server
        .anonymous()
        .post(
            "/invitations/accept",
            &json!({"token": text(&invitation, "token"), "account": {"username": member_name,
                "email": format!("{member_name}@example.test"), "password": PASSWORD}}),
        )
        .await;
    assert!(accepted.status.is_success(), "{}", accepted.text());
    (invitation, log_in(server, &member_name).await)
}

/// A wiki of the workspace at `at` for everybody in it, with a page and a comment on it:
/// the identifiers of the three.
async fn wiki_with_a_page(
    founder: &Client,
    at: &str,
    name: &str,
) -> (String, String, String, String) {
    let wiki = founder
        .post(
            &format!("{at}/wikis"),
            &json!({"title": format!("{name} wiki"), "visibility": "open"}),
        )
        .await
        .value();
    let wiki = text(&wiki, "id");
    let page = founder
        .post(
            &format!("{at}/wikis/{wiki}/pages"),
            &json!({"title": format!("{name} page")}),
        )
        .await
        .value();
    let said = json!({"type": "doc", "content": [{"type": "paragraph", "content": [
        {"type": "text", "text": format!("{name} comment")}]}]});
    // Two bodies written to the page are two versions of it: the member reads the first
    // and goes back to it, which writes it to the page again.
    let at_page = format!("{at}/wikis/{wiki}/pages/{}", text(&page, "id"));
    let mut read_at = page["updatedAt"].clone();
    let again = json!({"type": "doc", "content": [{"type": "paragraph", "content": [
        {"type": "text", "text": format!("{name} body again")}]}]});
    for body in [said.clone(), again] {
        let written = founder
            .patch(&at_page, &json!({"readAt": read_at, "body": body}))
            .await;
        written.check_ok();
        read_at = written.value()["updatedAt"].clone();
    }
    let page = text(&page, "id");
    let comment = founder
        .post(
            &format!("{at}/wikis/{wiki}/pages/{page}/comments"),
            &json!({ "body": said }),
        )
        .await
        .value();
    let synced = founder
        .post(
            &format!("{at}/synced-blocks"),
            &json!({"sourceContainerId": wiki, "title": name, "bodyJson": said}),
        )
        .await
        .value();
    (wiki, page, text(&comment, "id"), text(&synced, "id"))
}

/// The member of the workspace `workspace` asks as a plain member: no administrator of
/// the workspace or of the organization.
async fn plain_member(server: &TestServer, member_id: &str, workspace: &str) {
    let access = server
        .app
        .store()
        .resolve_workspace(member_id, workspace)
        .await
        .expect("the directory answers")
        .expect("the member is in the workspace");
    assert_eq!(
        (access.workspace_role, access.org_role),
        (WorkspaceRole::Member, Some(OrgRole::Member)),
        "a plain member asks"
    );
}

/// A team of the workspace at `at` with the member in it and a role on the board: the
/// member asks its teams' routes too.
async fn team_on_board(founder: &Client, at: &str, board: &str, member_id: &str) -> String {
    let team = founder
        .post(&format!("{at}/teams"), &json!({"name": "Design"}))
        .await
        .value();
    let team = text(&team, "id");
    founder
        .put(
            &format!("{at}/teams/{team}/members/{member_id}"),
            &json!({}),
        )
        .await
        .check_no_content();
    founder
        .put(
            &format!("{at}/containers/{board}/teams/{team}"),
            &json!({"role": "viewer"}),
        )
        .await
        .check_no_content();
    team
}

fn text(value: &Value, field: &str) -> String {
    value[field]
        .as_str()
        .unwrap_or_else(|| panic!("{field} in {value}"))
        .to_owned()
}

async fn sign_up(server: &TestServer, name: &str) -> Client {
    server
        .anonymous()
        .post(
            "/register",
            &json!({"username": name, "email": format!("{name}@example.test"),
                "password": PASSWORD, "organizationName": name}),
        )
        .await
        .check_created();
    log_in(server, name).await
}

async fn log_in(server: &TestServer, name: &str) -> Client {
    let logged_in = server
        .anonymous()
        .post(
            "/login",
            &json!({"email": format!("{name}@example.test"), "password": PASSWORD}),
        )
        .await;
    assert_eq!(logged_in.status.as_u16(), 204, "{name} signs in");
    Client::new(
        &server.base_url,
        &logged_in.session_cookie().expect("a session cookie"),
    )
}

#[tokio::test]
async fn every_contract_operation_answers_a_plain_member_alike_in_both_organizations() {
    let geo = super::fake_geo::FakeGeo::start().await;
    let site = super::fake_web::FakeWeb::start().await;
    let server = Setup::local_mode()
        .geo(geo.settings())
        .configure(open)
        .configure(|config| config.webhooks.reader_allow_private_addresses = true)
        .on_an_empty_database()
        .with_templates()
        .start()
        .await;
    let first = organization(&server, "member-first", &site.url).await;
    let second = organization(&server, "member-other", &site.url).await;
    assert_ne!(first.org, second.org, "two organizations");
    let of_first = first.sweep().await;
    let of_second = second.sweep().await;
    assert_eq!(
        of_first.len(),
        operations().len(),
        "every operation of the contract is asked"
    );
    // What a member reads of their workspace and its board is there in the second too.
    for &read in MEMBER_READ_OPERATIONS {
        assert_eq!(
            of_second.get(read),
            Some(&200),
            "{read} for a member: {of_second:?}"
        );
    }
    let failed: Vec<_> = of_first
        .iter()
        .chain(&of_second)
        .filter(|(_, status)| **status >= 500)
        .collect();
    assert!(failed.is_empty(), "the server failed: {failed:?}");
    let unexpected: Vec<&String> = of_first
        .iter()
        .filter(|(operation, status)| {
            **status == 404 && !NOT_THERE_FOR_A_MEMBER.contains(&operation.as_str())
        })
        .map(|(operation, _)| operation)
        .collect();
    assert!(
        unexpected.is_empty(),
        "not there for a member of the first organization: {unexpected:?}"
    );
    let differing: Vec<String> = of_first
        .iter()
        .filter(|(operation, status)| of_second.get(*operation) != Some(status))
        .map(|(operation, status)| {
            format!("{operation}: {status} and {:?}", of_second.get(operation))
        })
        .collect();
    assert!(
        differing.is_empty(),
        "a plain member is answered otherwise in the second organization:\n{}",
        differing.join("\n")
    );
    server.teardown().await;
}
