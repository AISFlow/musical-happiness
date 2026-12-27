//! Which operations reach a board, a wiki, a diary, a course or a trip, and which several.
//!
//! A diary is of a user's own space alone: the operations on its entries reach it and
//! nothing else, and what is about the people of a container (its members, its teams, its
//! link, a copy of it) reaches no diary. An operation on what a board holds answers for a
//! wiki as for a board that is not there, one on a wiki's pages so for a board, and the
//! container itself, its files, its place in the sidebar and the trash, and its archive
//! reach every kind. [`REACHED`] says which is which; the test asks every operation of the
//! contract that names a container or something of one, and one without a row fails it.

mod inline_threads;
mod journal;
mod reached;
mod trips;

use std::collections::BTreeSet;

use fvoci_model::{ContainerKind, ContainerKinds};
use reqwest::Method;
use reqwest::multipart::{Form, Part};
use serde_json::{Value, json};

use crate::common::{
    ApiResponse, Client, ROOT_WORKSPACE_ID, ROOT_WS, Setup, TestServer, UNKNOWN_ID,
};

use reached::{REACHED, Reaches, names_a_container};
use trips::TripIds;

/// A board or a wiki of the first user with one of everything a path names; or nothing
/// at all, under identifiers of nothing.
#[derive(Debug, Clone)]
struct Things {
    /// The workspace they are in.
    workspace: String,
    container: String,
    /// A card of the board; a page of the wiki.
    block: String,
    /// A view of the board (otherwise an unknown identifier).
    view: String,
    /// An intake form of the board, which takes no cards (otherwise an unknown
    /// identifier).
    form: String,
    /// A rule of the board's automations (otherwise an unknown identifier).
    automation: String,
    /// An attachment of the board's card (otherwise an unknown identifier).
    attachment: String,
    /// A comment on the card; on the page.
    comment: String,
    /// A study meeting of a course (otherwise an unknown identifier).
    meeting: String,
    /// An exam of a course (otherwise an unknown identifier).
    exam: String,
    /// A review on a course unit; `UNKNOWN_ID` for other kinds.
    review: String,
    /// A note on a course unit; `UNKNOWN_ID` for other kinds.
    note: String,
    /// Trip fixtures; `UNKNOWN_ID` for other kinds.
    trip: TripIds,
    file: String,
    upload: String,
    /// The read token of the container, which is shared.
    token: String,
}

impl Things {
    fn nothing() -> Self {
        Self::nothing_in(ROOT_WORKSPACE_ID)
    }

    fn nothing_in(workspace: &str) -> Self {
        let unknown = || UNKNOWN_ID.to_owned();
        Self {
            workspace: workspace.to_owned(),
            container: unknown(),
            block: unknown(),
            view: unknown(),
            form: unknown(),
            automation: unknown(),
            attachment: unknown(),
            comment: unknown(),
            meeting: unknown(),
            exam: unknown(),
            review: unknown(),
            note: unknown(),
            trip: TripIds::unknown(),
            file: "missing-file".to_owned(),
            upload: "missing-upload".to_owned(),
            token: "no-token".to_owned(),
        }
    }
}

/// The server, and who and what the requests name besides a board or a wiki.
struct World {
    ts: TestServer,
    me: String,
    other: String,
    team: String,
    category: String,
    /// The workspace of the first user's own space, and their category there.
    own: String,
    own_category: String,
}

impl World {
    async fn start() -> Self {
        Self::start_with(Setup::local_mode()).await
    }

    async fn start_with(setup: Setup) -> Self {
        let ts = setup.start().await.init_basic().await;
        let (me, other) = (ts.client.me().await.id, ts.client2.me().await.id);
        let teams = format!("{ROOT_WS}/teams");
        let team = made_id(&ts.client, &teams, &json!({"name": "Readers"})).await;
        let own = crate::own_space::own_workspace(&ts.client).await.id;
        let category = async |ws: &str| {
            let entry = ts.client.get(&format!("{ws}/entry")).await.value();
            text(&entry["categories"][0], "id")
        };
        Self {
            me,
            other,
            team,
            category: category(ROOT_WS).await,
            own_category: category(&format!("/w/{own}")).await,
            own,
            ts,
        }
    }

    /// Makes a board, a wiki, a journal, a course or a trip, with the second user and the
    /// team on it, a file, and an open upload; what may have a link has one. Each holds
    /// one of everything the paths about its kind name.
    async fn make(&self, kind: ContainerKind) -> Things {
        let client = &self.ts.client;
        let kinds = match kind {
            ContainerKind::Wiki => "wikis",
            ContainerKind::Journal => "journals",
            ContainerKind::Course => "courses",
            ContainerKind::Trip => "trips",
            _ => "boards",
        };
        let container = made_id(client, &format!("{ROOT_WS}/{kinds}"), &private()).await;
        let at = format!("{ROOT_WS}/{kinds}/{container}");
        let mut things = Things {
            container,
            ..Things::nothing()
        };
        self.share_and_fill(&mut things, kind).await;
        let post = async |suffix: &str, body: Value| {
            made_id(client, &format!("{at}/{suffix}"), &body).await
        };
        let comment = json!({"body": said()});
        match kind {
            ContainerKind::Wiki => {
                let page = json!({"title": "a page"});
                things.block = written(client, &format!("{at}/pages"), &page).await;
                things.comment = post(&format!("pages/{}/comments", things.block), comment).await;
            }
            ContainerKind::Journal => {
                things.block = self.journal_entry_with_body(&things.container).await;
            }
            ContainerKind::Course => {
                let unit = json!({"title": "a unit"});
                things.block = written(client, &format!("{at}/units"), &unit).await;
                let unit = format!("units/{}", things.block);
                things.comment = post(&format!("{unit}/comments"), comment).await;
                let meeting = json!({"title": "study", "startsAt": 1_800_000_000_000_i64});
                things.meeting = post("meetings", meeting).await;
                let exam = json!({"title": "midterm", "maxScore": 100.0});
                things.exam = post("exams", exam).await;
                let review = json!({"intervalDays": 3});
                things.review = post(&format!("{unit}/reviews"), review).await;
                let note = json!({"kind": "question", "content": "a study question"});
                things.note = post(&format!("{unit}/notes"), note).await;
            }
            ContainerKind::Trip => things.trip = self.trip_fixtures(&things.container).await,
            _ => {
                let view = made(client, &format!("{at}/views"), &json!({"title": "Board"})).await;
                things.view = text(&view["view"], "id");
                let card = json!({"title": "a card"});
                things.block = written(client, &format!("{at}/cards"), &card).await;
                let card = format!("cards/{}", things.block);
                things.comment = post(&format!("{card}/comments"), comment).await;
                let form = json!({"title": "Ask", "enabled": false});
                things.form = post("forms", form).await;
                // A rule of the board's automations, which runs on comments.
                let rule = json!({"name": "Seen", "trigger": {"type": "commentAdded"},
                    "actions": [{"type": "addComment", "text": "Seen."}]});
                things.automation = post("automations", rule).await;
                let file = json!({"fileId": things.file});
                things.attachment = post(&format!("{card}/attachments"), file).await;
                let watched =
                    json!({"blockId": things.block, "blockType": "card", "userId": self.me});
                made(client, &format!("{ROOT_WS}/subscriptions"), &watched).await;
            }
        }
        things
    }

    /// A board, a wiki and a course.
    async fn three(&self) -> [Things; 3] {
        [
            self.make(ContainerKind::Board).await,
            self.make(ContainerKind::Wiki).await,
            self.make(ContainerKind::Course).await,
        ]
    }

    /// Puts the second user and the team on the container, a file and an open upload in
    /// it, and turns its link on if its kind has one.
    async fn share_and_fill(&self, things: &mut Things, kind: ContainerKind) {
        let client = &self.ts.client;
        let container = &things.container;
        let at = format!("{ROOT_WS}/containers/{container}");
        let member = json!({"containerId": container, "userId": self.other, "role": "editor"});
        made(client, &format!("{at}/members"), &member).await;
        let team = format!("{at}/teams/{}", self.team);
        let assigned = client.put(&team, &json!({"role": "viewer"})).await;
        assigned.check_done();
        (things.file, things.upload) = with_a_file(client, ROOT_WORKSPACE_ID, container).await;
        if ContainerKinds::LINKED.holds(kind) {
            let link = format!("{at}/public-link");
            made(client, &link, &json!({"enabled": true})).await;
            things.token = text(&client.get(&link).await.value(), "token");
        }
    }

    /// Brings `things` to where the operation does something: what it brings back is
    /// in the trash first.
    async fn prepare(&self, operation: &str, things: &Things) {
        self.start_a_thread(operation, things).await;
        let Things {
            container,
            block,
            comment,
            attachment,
            view,
            trip,
            ..
        } = things;
        let deleted = match operation {
            "restoreContainer" | "purgeDeletedContainer" => format!("containers/{container}"),
            "batchRestoreCards" => {
                let batch = format!("{ROOT_WS}/boards/{container}/cards/batch-delete");
                let cards = json!({"cardIds": [block]});
                drop(self.ts.client.post(&batch, &cards).await);
                return;
            }
            "restoreCardComment" => {
                format!("boards/{container}/cards/{block}/comments/{comment}")
            }
            "restoreCardAttachment" => {
                format!("boards/{container}/cards/{block}/attachments/{attachment}")
            }
            "restoreBoardView" => format!("boards/{container}/views/{view}"),
            "restorePage" => format!("wikis/{container}/pages/{block}"),
            "restoreJournalEntry" => format!("journals/{container}/entries/{block}"),
            "restorePageComment" => format!("wikis/{container}/pages/{block}/comments/{comment}"),
            "restoreUnit" => format!("courses/{container}/units/{block}"),
            "restoreTripNoteComment" => {
                let TripIds { note, comment, .. } = trip;
                format!("trips/{container}/notes/{note}/comments/{comment}")
            }
            "restoreUnitComment" => format!("courses/{container}/units/{block}/comments/{comment}"),
            _ => return,
        };
        // Whether it went is what the operation itself shows: a wiki's card cannot go.
        let path = format!("{ROOT_WS}/{deleted}");
        drop(self.ts.client.delete(&path).await);
    }

    /// Sends the operation about `things`.
    async fn ask(
        &self,
        method: &Method,
        template: &str,
        operation: &str,
        things: &Things,
    ) -> ApiResponse {
        let on_a_trip = template.contains("/trips/");
        let (note, comment) = if on_a_trip {
            (&things.trip.note, &things.trip.comment)
        } else {
            (&things.note, &things.comment)
        };
        let user = if template.contains("/subscriptions/") {
            &self.me
        } else {
            &self.other
        };
        let category = if things.workspace == self.own {
            &self.own_category
        } else {
            &self.category
        };
        let mut path = reached::never_made(template.trim_start_matches("/api/v1"));
        let containers = "containerId diaryId journalId courseId tripId boardId wikiId";
        let blocks = "entryId unitId cardId blockId pageId";
        let named: [(&str, &str); 23] = [
            ("workspaceId", &things.workspace),
            (containers, &things.container),
            (blocks, &things.block),
            ("meetingId", &things.meeting),
            ("examId", &things.exam),
            ("reviewId", &things.review),
            ("noteId", note),
            ("travelerId", &things.trip.traveler),
            ("expenseId", &things.trip.expense),
            ("monthDay", "11-21"),
            ("viewId", &things.view),
            ("formId", &things.form),
            ("automationId", &things.automation),
            ("attachmentId", &things.attachment),
            ("commentId", comment),
            ("fileId", &things.file),
            ("uploadId", &things.upload),
            ("userId", user),
            ("teamId", &self.team),
            ("categoryId", category),
            // The board's card is its first.
            ("partNumber version fromVersion toVersion number", "1"),
            ("leaseId", "no-lease"),
            ("emoji", "%F0%9F%91%8D"),
        ];
        for (parameters, value) in named {
            for parameter in parameters.split(' ') {
                path = path.replace(&format!("{{{parameter}}}"), value);
            }
        }
        // The one operation of the table that asks its query for something.
        if operation == "getDiaryDays" {
            path.push_str("?from=2026-11-01&to=2026-11-30");
        }
        let path = self.with_a_thread(path, things).await;
        assert!(
            !path.contains('{'),
            "{operation}: a parameter of {path} is not filled in"
        );
        if template.starts_with("/api/v1/shared/") {
            let path = format!("{path}?readToken={}", things.token);
            return self.ts.anonymous().get(&path).await;
        }
        let request = self.ts.client.request(method.clone(), &path);
        Client::send(self.with_payload(request, operation, things)).await
    }

    fn with_payload(
        &self,
        req: reqwest::RequestBuilder,
        op: &str,
        things: &Things,
    ) -> reqwest::RequestBuilder {
        let part =
            |bytes: Vec<u8>, name| Form::new().part("file", Part::bytes(bytes).file_name(name));
        match op {
            "uploadFile" => req.multipart(part(b"more".to_vec(), "more.txt")),
            "importPage" => req.multipart(part(
                fvoci_server::file_text::fixtures::build_simple_docx(&["kind test"]),
                "kind.docx",
            )),
            "replaceTripFromXlsx" => req.multipart(part(
                fvoci_server::app::trip_template_xlsx().expect("the template"),
                "trip.xlsx",
            )),
            "importSpreadsheetCards" => {
                req.multipart(part(b"Title\nkind test\n".to_vec(), "kind.csv"))
            }
            "tusHead" | "tusTerminate" => req.header("Tus-Resumable", "1.0.0"),
            "tusPatch" => req
                .header("Tus-Resumable", "1.0.0")
                .header("Upload-Offset", "0")
                .header("Content-Type", "application/offset+octet-stream")
                .body(b"part".to_vec()),
            _ => req.json(&self.body(op, things)),
        }
    }

    /// The body an operation is sent with: one it takes.
    fn body(&self, operation: &str, things: &Things) -> Value {
        match operation {
            "patchContainer" | "patchCard" | "patchPage" | "patchUnit" | "patchBoardView"
            | "updateBoardForm" => {
                json!({"title": "changed"})
            }
            "createUnit" => json!({"title": "another unit"}),
            "moveUnit" => json!({"parentId": ""}),
            "putUnitProgress" => json!({"completed": true, "lastPosition": "section-1"}),
            "createCourseMeeting" => {
                json!({"title": "another study", "startsAt": 1_800_000_000_000_i64})
            }
            "patchCourseMeeting" => json!({"title": "changed study"}),
            "putMeetingAttendance" => json!({"status": "present"}),
            "createCourseExam" => json!({"title": "another exam", "maxScore": 100.0}),
            "patchCourseExam" => json!({"title": "changed exam"}),
            "putMyExamScore" => json!({"score": 90.0}),
            "scheduleUnitReview" => json!({"intervalDays": 7}),
            "createUnitNote" => json!({"kind": "mistake", "content": "check edge case"}),
            "patchUnitNote" => json!({"kind": "review", "content": "updated note"}),
            "putCourseSchedule" => {
                json!({"startDate": "2026-11-01", "targetDate": "2026-11-30", "studyDays": 31})
            }
            "redistributeCourseSchedule" | "redistributeMyCourseSchedule" => {
                json!({"fromDate": "2026-11-01", "targetDate": "2026-11-30", "studyDays": 31})
            }
            "putUnitSchedule" => json!({"plannedDate": "2026-11-24"}),
            "createDiaryEntry" => json!({"date": "2020-02-29"}),
            "patchDiaryEntry" => json!({"mood": "good"}),
            "createJournalEntry" => json!({"title": "another log", "tags": ["lab"]}),
            "patchJournalEntry" => json!({"title": "changed log"}),
            "addMember" | "updateMember" => {
                json!({"containerId": things.container, "userId": self.other, "role": "viewer"})
            }
            "setContainerTeam" => json!({"role": "editor"}),
            "setPublicLink" => json!({"enabled": false}),
            // The file itself is no version of it: refused as what it is, where the file is.
            "addFileVersion" => json!({"baseVersion": 1, "fileId": things.file}),
            "restoreFileVersion" => json!({"baseVersion": 1}),
            "holdFileLease" => json!({"leaseId": ""}),
            "reorderCardProperties" => json!([]),
            "createCard" => json!({"title": "another card"}),
            "createBoardView" => json!({"title": "Board view"}),
            "createPageFromStub" => json!({"title": "Waited for"}),
            "linkUnlinkedMention" => json!({"sourceId": things.block, "term": "nobody"}),
            "createBoardForm" => json!({"title": "Ask", "enabled": false}),
            "createBoardAutomation" => {
                json!({"name": "Another", "trigger": {"type": "cardCreated"},
                    "actions": [{"type": "addComment", "text": "New."}]})
            }
            "updateBoardAutomation" => json!({"name": "Changed"}),
            "dryRunBoardAutomations" => json!({"cardId": things.block}),
            "moveBoardView" => json!({"after": null}),
            "batchPatchCards" => json!({"cardIds": [things.block], "updatedProperties": {}}),
            "revertCards" => json!({"cards": [{"cardId": things.block}]}),
            "moveViewCards" | "batchDeleteCards" | "batchRestoreCards" => {
                json!({"cardIds": [things.block]})
            }
            "createCardAttachment" => json!({"fileId": things.file, "title": "kept.txt"}),
            "appendCardMarkdown" => json!({"markdown": "said"}),
            "copyContainerToWorkspace" => json!({"targetWorkspaceId": things.workspace}),
            "createCardComment"
            | "createPageComment"
            | "createUnitComment"
            | "createTripNoteComment" => {
                json!({"body": said()})
            }
            "patchCardComment"
            | "patchPageComment"
            | "patchUnitComment"
            | "patchTripNoteComment" => {
                json!({"body": said(), "readAt": 1})
            }
            "putTripSettings" => json!({"homeCurrency": "KRW", "defaultTripCurrency": "USD"}),
            "createTripTraveler" => json!({"name": "Sam"}),
            "patchTripTraveler" => json!({"name": "Alex Updated"}),
            "createTripNote" => json!({"title": "Rest day", "dayDate": "2026-07-11"}),
            "patchTripNote" => json!({"title": "Canyon Updated"}),
            "createTripExpense" => json!({
                "expenseDate": "2026-07-10",
                "title": "Coffee",
                "amountMinor": 600,
                "currency": "USD"
            }),
            "patchTripExpense" => json!({"title": "Lunch Updated"}),
            "parseTripLocation" => json!({"text": "36.1069, -112.1129"}),
            "searchTripPlaces" => json!({"query": "Grand Canyon"}),
            "computeTripRoute" => json!({
                "origin": {"lat": 36.1069, "lng": -112.1129},
                "destination": {"lat": 36.2, "lng": -112.2},
                "transitMode": "drive"
            }),
            _ => inline_threads::body(operation).unwrap_or_else(|| json!({})),
        }
    }
}

/// What the fixtures need of an answer: that the request did what it was sent to do.
trait Done {
    fn check_done(&self);
}

impl Done for ApiResponse {
    #[track_caller]
    fn check_done(&self) {
        assert!(self.status.is_success(), "{}: {}", self.status, self.text());
    }
}

/// Makes something with a POST, and answers with it.
async fn made(client: &Client, path: &str, body: &Value) -> Value {
    let answer = client.post(path, body).await;
    answer.check_done();
    answer.value()
}

/// Makes something with a POST, and answers with its identifier.
async fn made_id(client: &Client, path: &str, body: &Value) -> String {
    text(&made(client, path, body).await, "id")
}

/// Makes a card, a page, a unit or an entry with a POST and writes a body to it, which is
/// a version of it: an operation on the versions of another kind that reached it would
/// find one.
async fn written(client: &Client, path: &str, body: &Value) -> String {
    let block = made(client, path, body).await;
    let id = text(&block, "id");
    let at = match path.split_once("/boards/") {
        Some((workspace, _)) => format!("{workspace}/cards/{id}"),
        None => format!("{path}/{id}"),
    };
    let change = json!({"readAt": block["updatedAt"], "body": said()});
    client.patch(&at, &change).await.check_ok();
    id
}

/// Puts a file in the container and opens an upload to it: their identifiers.
async fn with_a_file(client: &Client, workspace: &str, container: &str) -> (String, String) {
    let file = Part::bytes(b"kept".to_vec()).file_name("kept.txt");
    let request = client.request(
        Method::POST,
        &format!("/w/{workspace}/containers/{container}/files"),
    );
    let uploaded = Client::send(request.multipart(Form::new().part("file", file))).await;
    uploaded.check_done();
    let opened =
        crate::uploads::tus_create_file(client, workspace, container, "parts.bin", 4).await;
    opened.check_done();
    let file = text(&uploaded.value(), "fileId");
    (file, opened.header("fvoci-upload-id"))
}

fn private() -> Value {
    json!({"visibility": "private"})
}

/// A text, as a body or a comment says it.
fn said() -> Value {
    json!({"type": "doc", "content": [{"type": "paragraph", "content": [
        {"type": "text", "text": "said"}
    ]}]})
}

fn text(value: &Value, member: &str) -> String {
    value[member]
        .as_str()
        .unwrap_or_else(|| panic!("{member} in {value}"))
        .to_owned()
}

/// The operations of the contract whose path names a board, a wiki or something of
/// one: method, path, operation.
fn operations_that_name_one() -> Vec<(Method, String, String)> {
    let contract: Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../contracts/openapi.json"
    )))
    .expect("the contract is JSON");
    let mut found = Vec::new();
    for (path, methods) in contract["paths"].as_object().expect("paths") {
        if !names_a_container(path) {
            continue;
        }
        for (method, operation) in methods.as_object().expect("operations") {
            if let Some(operation) = operation["operationId"].as_str() {
                let method = method.to_uppercase().parse().expect("an HTTP method");
                found.push((method, path.clone(), operation.to_owned()));
            }
        }
    }
    found
}

#[test]
fn the_table_has_a_row_for_every_operation_that_names_a_board_and_for_no_other() {
    let named: BTreeSet<String> = operations_that_name_one()
        .into_iter()
        .map(|(_, _, operation)| operation)
        .collect();
    let rows: BTreeSet<String> = REACHED.iter().map(|(name, _)| (*name).to_owned()).collect();
    assert_eq!(rows.len(), REACHED.len(), "an operation has one row");
    assert_eq!(
        rows, named,
        "an operation whose path names a board, a wiki or something of one has a row \
         that says which kinds it reaches"
    );
}

/// Every operation that names a board or something of one is asked about a wiki, about
/// a board and about nothing, each time about ones made for it. One that reaches boards
/// answers for the wiki, and for what is the wiki's, exactly as for nothing; one that
/// reaches wikis answers so for the board; one that reaches both does to the wiki what
/// it does to the board.
#[tokio::test]
async fn every_operation_reaches_the_kinds_of_its_row_and_answers_for_the_other_as_for_nothing() {
    const KINDS: [ContainerKind; 5] = [
        ContainerKind::Board,
        ContainerKind::Wiki,
        ContainerKind::Journal,
        ContainerKind::Course,
        ContainerKind::Trip,
    ];
    let world = World::start().await;
    let mut wrong = Vec::new();
    for (method, template, operation) in operations_that_name_one() {
        let Some((_, reaches)) = REACHED.iter().find(|(name, _)| *name == operation) else {
            continue;
        };
        let mut made = Vec::new();
        for kind in KINDS {
            made.push(world.make(kind).await);
        }
        for things in &made {
            world.prepare(&operation, things).await;
        }
        let ask = async |things: &Things| world.ask(&method, &template, &operation, things).await;
        let nothing = ask(&Things::nothing()).await;
        let mut right = true;
        let mut answers = Vec::new();
        for (kind, things) in KINDS.into_iter().zip(&made) {
            let answer = ask(things).await;
            let as_nothing = answer.problem() == nothing.problem();
            right &= if reaches.holds(kind) {
                !as_nothing
            } else {
                as_nothing && !answer.status.is_success()
            };
            answers.push(format!("{kind:?}={:?}", answer.problem()));
        }
        // A user has only so many uploads open at once.
        for Things { upload, .. } in &made {
            let ended = crate::uploads::tus_terminate(&world.ts.client, ROOT_WORKSPACE_ID, upload);
            drop(ended.await);
        }
        if !right {
            wrong.push(format!(
                "{operation} ({method} {template}) reaches {reaches:?}: {}, nothing={:?}",
                answers.join(", "),
                nothing.problem()
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    world.ts.teardown().await;
}

/// A board, a wiki and a diary of the first user in the workspace of their own space,
/// each with a file, an open upload, and what it holds written once: a card, a page, the
/// entry of a day, each with a body. Nobody else is on any of them, and none has a link:
/// a space has no people.
async fn make_in_own_space(world: &World) -> [Things; 4] {
    let (client, own) = (&world.ts.client, &world.own);
    let mut made = Vec::new();
    for (kind, new, holds, first) in [
        ("boards", private(), "cards", json!({"title": "a card"})),
        ("wikis", private(), "pages", json!({"title": "a page"})),
        (
            "diaries",
            json!({}),
            "entries",
            json!({"date": "2024-11-21"}),
        ),
        ("courses", private(), "units", json!({"title": "a unit"})),
    ] {
        let container = made_id(client, &format!("/w/{own}/{kind}"), &new).await;
        let blocks = format!("/w/{own}/{kind}/{container}/{holds}");
        let block = written(client, &blocks, &first).await;
        let (file, upload) = with_a_file(client, own, &container).await;
        made.push(Things {
            container,
            block,
            file,
            upload,
            ..Things::nothing_in(own)
        });
    }
    made.try_into().expect("four were made")
}

/// In the workspace of a user's own space, where a board, a wiki and a diary are side
/// by side, every operation that names one of them is asked about a diary made for it
/// and about nothing. One whose row holds a diary does something of its own for the
/// diary; any other answers for the diary, and for what is the diary's, exactly as for
/// nothing, and does nothing. An operation on a diary's entries answers so for the
/// board and the wiki beside it.
#[tokio::test]
async fn a_diary_is_there_to_the_operations_of_its_rows_and_to_no_other() {
    let world = World::start().await;
    let client = &world.ts.client;
    let own = world.own.clone();
    let mut wrong = Vec::new();
    for (method, template, operation) in operations_that_name_one() {
        let Some((_, reaches)) = REACHED.iter().find(|(name, _)| *name == operation) else {
            continue;
        };
        let [board, wiki, diary, course] = make_in_own_space(&world).await;
        let Things {
            container, block, ..
        } = &diary;
        let deleted = match operation.as_str() {
            "restoreContainer" | "purgeDeletedContainer" => {
                Some(format!("/w/{own}/containers/{container}"))
            }
            "restoreDiaryEntry" => Some(format!("/w/{own}/diaries/{container}/entries/{block}")),
            _ => None,
        };
        if let Some(path) = deleted {
            client.delete(&path).await.check_done();
        }
        let ask = async |things: &Things| world.ask(&method, &template, &operation, things).await;
        let nothing = ask(&Things::nothing_in(&own)).await;
        let of_diary = ask(&diary).await;
        let as_nothing = |answer: &ApiResponse| {
            answer.problem() == nothing.problem() && !answer.status.is_success()
        };
        let mut right = if reaches.holds(ContainerKind::Diary) {
            of_diary.problem() != nothing.problem()
        } else {
            as_nothing(&of_diary)
        };
        if *reaches == Reaches::DIARIES {
            right = right
                && of_diary.status.is_success()
                && as_nothing(&ask(&board).await)
                && as_nothing(&ask(&wiki).await)
                && as_nothing(&ask(&course).await);
        }
        // A user has only so many uploads open at once, and a space so many diaries.
        for things in [&board, &wiki, &diary, &course] {
            drop(crate::uploads::tus_terminate(client, &own, &things.upload).await);
            let at = format!("/w/{own}/containers/{}", things.container);
            drop(client.delete(&at).await);
        }
        if !right {
            wrong.push(format!(
                "{operation} ({method} {template}) reaches {reaches:?}: diary={:?}, nothing={:?}",
                of_diary.problem(),
                nothing.problem()
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    world.ts.teardown().await;
}

/// The identifiers of what a list answers with, in its order.
fn ids(listed: &ApiResponse) -> Vec<String> {
    let listed = listed.value();
    let listed = listed.as_array().expect("a list");
    listed.iter().map(|entry| text(entry, "id")).collect()
}

/// The lists of the workspace at `ws` are of one kind each and hold what was made of it,
/// and its search for boards finds a board alone.
async fn check_lists(client: &Client, ws: &str, made: &[(&str, &str, &Things)]) {
    for (list, kind, things) in made {
        let listed = client.get(&format!("{ws}/{list}")).await;
        assert_eq!(ids(&listed), [things.container.as_str()], "{list}");
        assert_eq!(listed.value()[0]["kind"], *kind, "{list}");
        let at = format!("{ws}/containers/{}", things.container);
        let titled = client.patch(&at, &json!({"title": "findable"})).await;
        titled.check_done();
    }
    let found = client.get(&format!("{ws}/boards/search?q=findable")).await;
    let board = made[0].2.container.as_str();
    assert_eq!(ids(&found), [board], "the search is for boards");
}

/// The archive of the workspace at `ws` holds what was made, of every kind, and nothing
/// else; and so does the trash once all of it is deleted, which says of each its kind.
async fn check_archive_and_trash(client: &Client, ws: &str, made: &[(&str, &str, &Things)]) {
    let exported = client.get(&format!("{ws}/archive/export")).await;
    exported.check_done();
    let archive = zip::ZipArchive::new(std::io::Cursor::new(exported.body))
        .expect("the export is an archive");
    let exported: BTreeSet<String> = archive
        .file_names()
        .filter_map(Result::ok)
        .filter_map(|name| name.strip_suffix("/container.jsonl").map(str::to_owned))
        .collect();
    let all = made.iter().map(|(_, _, things)| things.container.clone());
    assert_eq!(exported, all.collect(), "the export is of every kind made");

    let mut deleted = BTreeSet::new();
    for (_, kind, things) in made {
        let at = format!("{ws}/containers/{}", things.container);
        client.delete(&at).await.check_done();
        deleted.insert(((*kind).to_owned(), things.container.clone()));
    }
    let trash = client.get(&format!("{ws}/trash/containers")).await;
    trash.check_done();
    let trash = trash.value();
    let trash = trash.as_array().expect("a list");
    assert_eq!(trash.len(), made.len(), "each once: {trash:?}");
    let listed = trash.iter().map(|one| (text(one, "kind"), text(one, "id")));
    assert_eq!(listed.collect::<BTreeSet<_>>(), deleted, "all of them");
}

/// The lists, the archive and the trash of a user's own space are of their kinds, the
/// diary's among them, and no workspace of an organization of people lists a diary or
/// makes one.
#[tokio::test]
async fn the_lists_of_an_own_space_are_of_their_kinds() {
    let world = World::start().await;
    let client = &world.ts.client;
    let ws = format!("/w/{}", world.own);
    let [board, wiki, diary, course] = make_in_own_space(&world).await;
    let made = [
        ("boards", "board", &board),
        ("wikis", "wiki", &wiki),
        ("diaries", "diary", &diary),
        ("courses", "course", &course),
    ];
    let diaries = client.get(&format!("{ws}/diaries")).await.value();
    assert_eq!(diaries[0]["visibility"], "private");
    check_lists(client, &ws, &made).await;
    check_archive_and_trash(client, &ws, &made).await;

    // The workspace of an organization of people lists no diary, and makes none.
    let diaries = format!("{ROOT_WS}/diaries");
    let nowhere = client.get(&format!("/w/{UNKNOWN_ID}/diaries")).await;
    nowhere.check_not_found();
    assert_eq!(client.get(&diaries).await.problem(), nowhere.problem());
    let posted = client.post(&diaries, &json!({})).await;
    assert_eq!(posted.problem(), nowhere.problem());
    world.ts.teardown().await;
}

/// What makes boards by a body takes no diary: a board is not made a diary of, and a
/// diary entry is no block to subscribe to.
#[tokio::test]
async fn what_names_a_diary_in_a_body_is_refused() {
    let world = World::start().await;
    let client = &world.ts.client;
    let ws = format!("/w/{}", world.own);
    let [_, _, diary, _] = make_in_own_space(&world).await;
    refuse_a_board_of_kinds(client, &ws, &["diary"]).await;
    refuse_to_subscribe(&world, &ws, &diary.block, "entry").await;
    assert_eq!(ids(&client.get(&format!("{ws}/diaries")).await).len(), 1);
    world.ts.teardown().await;
}

/// `POST /boards` makes a board and nothing else, and says what it refuses.
async fn refuse_a_board_of_kinds(client: &Client, ws: &str, kinds: &[&str]) {
    for kind in kinds {
        let body = json!({"visibility": "private", "kind": kind});
        let one = client.post(&format!("{ws}/boards"), &body).await;
        one.check_bad_request();
        assert_eq!(one.refused_at(), "/kind", "{kind}: {}", one.text());
    }
}

/// The block is no block to subscribe to: refused as one that does not exist.
async fn refuse_to_subscribe(world: &World, ws: &str, block: &str, block_type: &str) {
    let subscribe = async |block: &str| {
        let body = json!({"blockId": block, "blockType": block_type, "userId": world.me});
        let client = &world.ts.client;
        client.post(&format!("{ws}/subscriptions"), &body).await
    };
    let refused = subscribe(block).await;
    refused.check_not_found();
    let of_nothing = subscribe(UNKNOWN_ID).await;
    assert_eq!(refused.problem(), of_nothing.problem(), "{block_type}");
}

/// The AI assistant is asked about a card of a board, a page of a wiki, and a unit of a
/// course alone. In the user's own space, which has no assistant, a card, a page, and a
/// unit are refused for that (`ai_disabled`), while a chapter, a diary, its entry, and
/// cross-container pairings are not there as nothing is not: before the settings are
/// looked at. In the organization's workspace a card, a page, and a unit are answered,
/// while a chapter of a course, a diary, and crossed blocks are not there. The provider
/// is sent the three alone.
#[tokio::test]
async fn the_assistant_reaches_a_card_and_a_page_and_nothing_of_a_diary() {
    use crate::ai::{Place, a_card, a_page, assist, set};
    let fake = crate::fake_anthropic::FakeAnthropic::start().await;
    let world = World::start_with(Setup::local_mode().ai(fake.settings())).await;
    let client = &world.ts.client;
    let org_id = crate::oidc::org_of(&world.ts).await;
    set(client, &org_id, &json!({"enabled": true})).await;
    let ws = format!("/w/{}", world.own);
    let [board, wiki, diary, course] = make_in_own_space(&world).await;
    let unit_of = async |ws: &str, course: &str, unit: Value| {
        made_id(client, &format!("{ws}/courses/{course}/units"), &unit).await
    };
    let a_chapter = json!({"title": "a chapter", "kind": "chapter"});
    let own_chapter = unit_of(&ws, &course.container, a_chapter.clone()).await;
    let ask = async |ws: &str, container: &str, block: &str| {
        let place = Place {
            ws: ws.to_owned(),
            container: container.to_owned(),
            block: block.to_owned(),
        };
        assist(client, &place, "summarize").await
    };
    let nothing = ask(&ws, UNKNOWN_ID, UNKNOWN_ID).await;
    nothing.check_not_found();
    for things in [&board, &wiki, &course] {
        let refused = ask(&ws, &things.container, &things.block).await;
        refused.check_forbidden();
        assert_eq!(refused.error_reason(), "ai_disabled");
    }
    for (container, block) in [
        (&diary.container, &diary.block),
        (&diary.container, &board.block),
        (&board.container, &diary.block),
        (&course.container, &own_chapter),
        (&course.container, &board.block),
        (&board.container, &course.block),
    ] {
        let answer = ask(&ws, container, block).await;
        assert_eq!(answer.problem(), nothing.problem(), "{container} {block}");
    }

    let card = a_card(client, ROOT_WS).await;
    let page = a_page(client, ROOT_WS).await;
    assist(client, &card, "summarize").await.check_ok();
    assist(client, &page, "checklist").await.check_ok();
    let course = made_id(client, &format!("{ROOT_WS}/courses"), &private()).await;
    let unit = unit_of(ROOT_WS, &course, json!({"title": "a unit"})).await;
    ask(ROOT_WS, &course, &unit).await.check_ok();
    let chapter = unit_of(ROOT_WS, &course, a_chapter).await;
    let in_org = ask(ROOT_WS, UNKNOWN_ID, UNKNOWN_ID).await;
    for (container, block) in [
        (&course, &chapter),
        (&diary.container, &diary.block),
        (&card.container, &unit),
        (&course, &card.block),
        (&card.container, &diary.block),
    ] {
        let answer = ask(ROOT_WS, container, block).await;
        assert_eq!(answer.problem(), in_org.problem(), "{container} {block}");
    }
    assert_eq!(fake.count(), 3, "the card, the page and the unit were sent");
    world.ts.teardown().await;
    fake.stop();
}

/// The lists of boards and the search are of one kind each; the trash and the archive of
/// the workspace hold them all, and the trash says of each which it is. A trip is in no
/// archive, and its own archive and Markdown are refused.
#[tokio::test]
async fn every_list_is_of_its_kinds() {
    let world = World::start().await;
    let client = &world.ts.client;
    let [board, wiki, course] = world.three().await;
    let made = [
        ("boards", "board", &board),
        ("wikis", "wiki", &wiki),
        ("courses", "course", &course),
    ];
    check_lists(client, ROOT_WS, &made).await;
    let trip = world.make(ContainerKind::Trip).await;
    let trip = format!("{ROOT_WS}/containers/{}", trip.container);
    for export in ["archive", "markdown"] {
        let refused = client.get(&format!("{trip}/{export}/export")).await;
        refused.check_bad_request();
    }
    check_archive_and_trash(client, ROOT_WS, &made).await;

    // A card in the trash says no kind.
    let Things {
        container, block, ..
    } = &board;
    let restore = format!("{ROOT_WS}/containers/{container}/restore");
    client.post(&restore, &json!({})).await.check_done();
    let batch = format!("{ROOT_WS}/boards/{container}/cards/batch-delete");
    let deleted = client.post(&batch, &json!({"cardIds": [block]})).await;
    deleted.check_done();
    let cards = format!("{ROOT_WS}/boards/{container}/trash/cards");
    let cards = client.get(&cards).await;
    assert_eq!(ids(&cards), std::slice::from_ref(block));
    assert!(cards.value()[0].get("kind").is_none(), "{}", cards.text());
    world.ts.teardown().await;
}

/// What makes a board by a body makes no wiki or course, and nothing else is made or
/// changed by the refusal. The board a guest is invited to may be a wiki. A course unit
/// accepts subscriptions; a chapter does not.
#[tokio::test]
async fn a_board_is_made_no_other_kind_and_a_guest_is_invited_to_every_kind() {
    let world = World::start().await;
    let client = &world.ts.client;
    let [board, wiki, course] = world.three().await;
    refuse_a_board_of_kinds(client, ROOT_WS, &["wiki", "course", "trip"]).await;
    for (list, seeded) in [("wikis", &wiki), ("courses", &course)] {
        let listed = client.get(&format!("{ROOT_WS}/{list}")).await;
        assert_eq!(ids(&listed), [seeded.container.as_str()], "only the seeded");
    }

    let guests = format!("{ROOT_WS}/guest-invitations");
    client
        .put(&guests, &json!({"enabled": true}))
        .await
        .check_done();
    for target in [&wiki.container, &course.container] {
        let guest = json!({"role": "guest", "containerId": target});
        made(client, &format!("{ROOT_WS}/invitations"), &guest).await;
    }

    let subscribed = json!({"blockId": course.block, "blockType": "unit", "userId": world.me});
    made(client, &format!("{ROOT_WS}/subscriptions"), &subscribed).await;
    let units = format!("{ROOT_WS}/courses/{}/units", course.container);
    let chapter = json!({"kind": "chapter", "title": "a chapter"});
    let chapter = made_id(client, &units, &chapter).await;
    refuse_to_subscribe(&world, ROOT_WS, &chapter, "unit").await;

    // The wiki is as it was, and so is the board's card.
    let wiki = format!("{ROOT_WS}/containers/{}", wiki.container);
    let read: Value = client.get(&wiki).await.ok_json();
    assert_ne!(read["title"], "changed");
    let card = format!("{ROOT_WS}/cards/{}", board.block);
    let card: Value = client.get(&card).await.ok_json();
    assert_eq!(card["title"], "a card");
    world.ts.teardown().await;
}

/// The audit of the workspace names the wiki an administrator of the workspace put
/// themselves on, as it names a board, to who sees it.
#[tokio::test]
async fn the_audit_names_a_wiki_as_it_names_a_board() {
    let world = World::start().await;
    let (administrator, maker) = (&world.ts.client, &world.ts.client2);
    let named = [
        ("boards", "Roadmap"),
        ("wikis", "Plans"),
        ("courses", "Curriculum"),
    ];
    let mut containers = Vec::new();
    for (path, title) in named {
        let new = json!({"visibility": "private", "title": title});
        let id = made_id(maker, &format!("{ROOT_WS}/{path}"), &new).await;
        let member = json!({"containerId": id, "userId": world.me, "role": "admin"});
        let members = format!("{ROOT_WS}/containers/{id}/members");
        made(administrator, &members, &member).await;
        containers.push((id, title));
    }
    let audit = administrator.get(&format!("{ROOT_WS}/audit")).await;
    audit.check_done();
    let audit = audit.value();
    let records = audit.as_array().expect("a list");
    for (id, title) in containers {
        let named: Vec<&Value> = records
            .iter()
            .filter(|record| record["targetId"] == json!(id))
            .map(|record| &record["targetName"])
            .collect();
        assert_eq!(named, [&json!(title)], "the records about {title}");
    }
    world.ts.teardown().await;
}

/// Nothing changes the kind of a board or a wiki: a patch that names a kind, its own
/// too, is refused at `/kind` and changes nothing; a member a patch does not know is
/// left out, as it was.
#[tokio::test]
async fn a_patch_that_names_a_kind_is_refused() {
    let world = World::start().await;
    let client = &world.ts.client;
    let [board, wiki, course] = world.three().await;
    for (things, own) in [(&board, "board"), (&wiki, "wiki"), (&course, "course")] {
        let at = format!("{ROOT_WS}/containers/{}", things.container);
        for kind in ["board", "wiki", "course", "page", ""] {
            let patch = json!({"kind": kind, "title": "changed"});
            let refused = client.patch(&at, &patch).await;
            refused.check_bad_request();
            assert_eq!(refused.refused_at(), "/kind", "{own} as {kind:?}");
        }
        let read = client.get(&at).await.value();
        assert_eq!((&read["kind"], &read["title"]), (&json!(own), &json!("")));
        let patch = json!({"unknown": true, "title": "changed"});
        client.patch(&at, &patch).await.check_done();
    }
    // Who does not see the board is told it is not there, whatever the patch names.
    let unseen = made_id(client, &format!("{ROOT_WS}/boards"), &private()).await;
    let unseen = format!("{ROOT_WS}/containers/{unseen}");
    let other = &world.ts.client2;
    let with_kind = other.patch(&unseen, &json!({"kind": "wiki"})).await;
    let without = other.patch(&unseen, &json!({"title": "x"})).await;
    with_kind.check_not_found();
    assert_eq!(with_kind.problem(), without.problem());
    world.ts.teardown().await;
}
