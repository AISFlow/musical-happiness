//! Role permission matrix for board and wiki operations, pinned in `role_table/`.
//!
//! Covers invited container roles (admin, editor, commenter, viewer), workspace members
//! and guests (invited & open), workspace/org admins, and cross-workspace members (`=`
//! denotes responses identical to unknown-identifier lookups). Cross-org checks live in
//! `organization_boundary_round2`. Set `FVOCI_REGRESSION_UPDATE=1` to update snapshots.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::PathBuf;

use fvoci_model::ContainerRole::{self, Admin, Commenter, Editor, Viewer};
use fvoci_model::ContainerVisibility::{Open, Private};
use fvoci_model::{ContainerKind, ContainerVisibility, OrgRole, WorkspaceRole};
use fvoci_server::permissions::ContainerScope::{
    BuiltIn, InvitedOnly, InvitedOnlyTemplate, OpenTemplate, OpenToRead,
};
use fvoci_server::permissions::{self, Actor, ContainerPermission, ContainerScope, DocMode};
use reqwest::Method;
use reqwest::multipart::{Form, Part};
use serde_json::{Value, json};

use crate::common::{
    ApiResponse, Client, ROOT_WS, Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer, UNKNOWN_ID,
};

/// A container kind exercised by the role tables.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Board,
    Wiki,
    Course,
    Template,
}

/// The visibility of a container for the invited only, and of one open to the workspace.
const INVITED: &str = "private";
const OPEN: &str = "open";

/// The columns of the table, in their order: the header, who asks, of which container.
const COLUMNS: [(&str, &str, &str); 11] = [
    ("admin", "admin", INVITED),
    ("editor", "editor", INVITED),
    ("commenter", "commenter", INVITED),
    ("viewer", "viewer", INVITED),
    ("member", "member", INVITED),
    (UNJOINED, "member", OPEN),
    ("guest", "guest", INVITED),
    ("guest@open", "guest", OPEN),
    ("ws-admin", "ws-admin", INVITED),
    ("org-admin", "org-admin", INVITED),
    ("other-ws", "other-ws", OPEN),
];

/// The column of who works in the workspace and has not joined its open container.
const UNJOINED: &str = "member@open";

/// The columns of who is not in the workspace.
const OUTSIDE: [&str; 2] = ["org-admin", "other-ws"];

/// The operations a board, a wiki, a course and a template share, in the order of the
/// rows: the row, what is asked (method, path after the workspace's, body), and what the
/// admin asks before it. A body of `FILE` is a form with a file, `TUS` an upload in parts.
///
/// A version is added from one the file never had, so that who may write is told so (409)
/// and the file stays as it is for the next column; it is restored to the one it has.
const SHARED: &str = r#"
container: get | GET /containers/{c}
container: patch title | PATCH /containers/{c} {"title": "changed"}
container: patch visibility | PATCH /containers/{c} {"visibility": "{scope}"}
container: change visibility | PATCH /containers/{c} {"visibility": "{other scope}"}
container: delete | DELETE /containers/{c}
container: restore | POST /containers/{c}/restore {} | DELETE /containers/{c}
trash: list | GET /trash/containers | DELETE /containers/{c}
members: list | GET /containers/{c}/members
members: add | POST /containers/{c}/members {"containerId": "{c}", "userId": "{extra}", "role": "viewer"}
members: update | PUT /containers/{c}/members/{viewer} {"containerId": "{c}", "userId": "{viewer}", "role": "commenter"}
members: remove | DELETE /containers/{c}/members/{commenter}
members: join | POST /containers/{c}/join {}
members: leave | POST /containers/{c}/leave {}
teams: list | GET /containers/{c}/teams
teams: set | PUT /containers/{c}/teams/{team} {"role": "editor"}
teams: remove | DELETE /containers/{c}/teams/{team}
container: Markdown export | GET /containers/{c}/markdown/export
public-link: get | GET /containers/{c}/public-link
public-link: set | POST /containers/{c}/public-link {"enabled": true}
files: upload | POST /containers/{c}/files FILE
files: get | GET /containers/{c}/files/{f}
files: info | GET /containers/{c}/files/{f}/info
file versions: list | GET /containers/{c}/files/{f}/versions
file versions: get | GET /containers/{c}/files/{f}/versions/1
file versions: add | POST /containers/{c}/files/{f}/versions {"baseVersion": 7, "fileId": "{f}"}
file versions: restore | POST /containers/{c}/files/{f}/versions/1/restore {"baseVersion": 1}
uploads: open | POST /uploads TUS
sidebar: category | PUT /categories/{category}/containers/{c} {}
sidebar: hide | PUT /categories/{category}/containers/{c} {"hidden": true}
sidebar: unhide | PUT /categories/{category}/containers/{c} {"hidden": false}
favorites: star it | PUT /favorites/{c}
favorites: star a block | PUT /favorites/{p}
references: to | GET /references/to/{p}
references: resolve | POST /references/resolve ["{p}"]
reactions: add | PUT /containers/{c}/blocks/{p}/reactions/%F0%9F%91%8D
reactions: remove | DELETE /containers/{c}/blocks/{p}/reactions/%F0%9F%91%8D
"#;

/// The operations of what a board holds. The AI assistant answers who reads the card.
const OF_BOARD: &str = r#"
ai: assist | POST /ai/assist {"containerId": "{c}", "blockId": "{p}", "action": "summarize"}
cards: list | GET /boards/{c}/cards
cards: get | GET /cards/{p}
cards: create | POST /boards/{c}/cards {"title": "made"}
cards: patch | PATCH /cards/{p} {"title": "changed"}
cards: batch patch | POST /boards/{c}/cards/batch-patch {"cardIds": ["{p}"], "updatedProperties": {"note": "changed"}}
cards: duplicate | POST /boards/{c}/cards/{p}/duplicate
cards: move in view | POST /boards/{c}/views/{second}/card-moves {"cardIds": ["{p}"]}
cards: batch revert | POST /boards/{c}/cards/batch-revert {"cards": [{"cardId": "{p}"}]}
cards: previews | GET /boards/{c}/card-previews
cards: batch delete | POST /boards/{c}/cards/batch-delete {"cardIds": ["{p}"]}
cards: batch restore | POST /boards/{c}/cards/batch-restore {"cardIds": ["{p}"]} | POST /boards/{c}/cards/batch-delete {"cardIds": ["{p}"]}
cards: append Markdown | POST /cards/{p}/body/markdown {"markdown": "added"}
attachments: create | POST /boards/{c}/cards/{p}/attachments {"fileId": "{f}"}
attachments: list | GET /boards/{c}/cards/{p}/attachments
views: list | GET /boards/{c}/views
views: create | POST /boards/{c}/views {"title": "made", "viewType": "table"}
views: move | POST /boards/{c}/views/{second}/move {"after": ""}
views: duplicate | POST /boards/{c}/views/{second}/duplicate {}
views: patch | PATCH /boards/{c}/views/{second} {"title": "changed"}
views: delete | DELETE /boards/{c}/views/{second}
views: get | GET /boards/{c}/views/{second}
views: restore | POST /boards/{c}/views/{second}/restore {} | DELETE /boards/{c}/views/{second}
attachments: delete | DELETE /boards/{c}/cards/{p}/attachments/{attachment}
attachments: restore | POST /boards/{c}/cards/{p}/attachments/{attachment}/restore {} | DELETE /boards/{c}/cards/{p}/attachments/{attachment}
comments: create | POST /boards/{c}/cards/{p}/comments {"body": {said}}
cards: body versions | GET /cards/{p}/body-versions
cards: activity | GET /cards/{p}/activity
cards: keep version | POST /cards/{p}/body-versions
cards: trash | GET /boards/{c}/trash/cards
board: duplicate | POST /containers/{c}/duplicate {}
board: export | GET /containers/{c}/archive/export
"#;

/// The operations of what a wiki holds: its pages, their comments and the versions of
/// their bodies.
const OF_WIKI: &str = r#"
ai: assist | POST /ai/assist {"containerId": "{c}", "blockId": "{p}", "action": "summarize"}
pages: tree | GET /wikis/{c}/pages
pages: get | GET /wikis/{c}/pages/{p}
pages: create | POST /wikis/{c}/pages {"title": "made"}
pages: patch | PATCH /wikis/{c}/pages/{p} {"title": "changed"}
pages: move | POST /wikis/{c}/pages/{p}/move {"parentId": "{second}"}
pages: duplicate | POST /wikis/{c}/pages/{p}/duplicate {}
pages: delete | DELETE /wikis/{c}/pages/{p}
pages: trash | GET /wikis/{c}/trash/pages
pages: comments | GET /wikis/{c}/pages/{p}/comments
pages: comment | POST /wikis/{c}/pages/{p}/comments {"body": {said}}
pages: versions | GET /wikis/{c}/pages/{p}/body-versions
pages: restore | POST /wikis/{c}/pages/{p}/restore {} | DELETE /wikis/{c}/pages/{p}
pages: comment versions | GET /wikis/{c}/pages/{p}/comments/{comment}/versions
pages: comment change | PATCH /wikis/{c}/pages/{p}/comments/{comment} {"body": {said}, "readAt": {comment at}}
pages: comment delete | DELETE /wikis/{c}/pages/{p}/comments/{comment}
pages: comment restore | POST /wikis/{c}/pages/{p}/comments/{comment}/restore {} | DELETE /wikis/{c}/pages/{p}/comments/{comment}
pages: version | GET /wikis/{c}/pages/{p}/body-versions/{version}
pages: version restore | POST /wikis/{c}/pages/{p}/body-versions/{version}/restore
pages: keep version | POST /wikis/{c}/pages/{p}/body-versions
"#;

/// The operations of what a course holds.
const OF_COURSE: &str = r#"
units: tree | GET /courses/{c}/units
units: get | GET /courses/{c}/units/{p}
units: create | POST /courses/{c}/units {"title": "made"}
units: patch | PATCH /courses/{c}/units/{p} {"title": "changed"}
units: move | POST /courses/{c}/units/{p}/move {"after": "{second}"}
units: comments | GET /courses/{c}/units/{p}/comments
units: comment | POST /courses/{c}/units/{p}/comments {"body": {said}}
course: duplicate | POST /containers/{c}/duplicate {}
course: export | GET /containers/{c}/archive/export
"#;

/// The lines of a table of operations: the row, what is asked, what is asked before it.
fn ops(
    table: &'static str,
) -> impl Iterator<Item = (&'static str, &'static str, Option<&'static str>)> {
    table.lines().filter(|line| !line.is_empty()).map(|line| {
        let mut fields = line.split(" | ");
        let row = fields.next().expect("a row");
        (row, fields.next().expect("what is asked"), fields.next())
    })
}

/// What fills the `{…}` of an operation.
type Names = BTreeMap<&'static str, String>;

fn filled(text: &str, names: &[&Names]) -> String {
    let names = names.iter().copied().flatten();
    names.fold(text.to_owned(), |text, (name, value)| {
        text.replace(&format!("{{{name}}}"), value)
    })
}

/// A body of one paragraph that says `text`.
fn said(text: &str) -> Value {
    json!({"type": "doc", "content": [{"type": "paragraph", "content": [
        {"type": "text", "text": text}
    ]}]})
}

/// Asks `call` (method, path, body) as `client` in the workspace at `at`.
async fn ask(client: &Client, at: &str, call: &str, names: &[&Names]) -> ApiResponse {
    let mut words = call.splitn(3, ' ');
    let method: Method = words.next().expect("a method").parse().expect("a method");
    let path = filled(words.next().expect("a path"), names);
    let request = client.request(method, &format!("{at}{path}"));
    let form =
        |name, bytes: &[u8]| Form::new().part("file", Part::bytes(bytes.to_vec()).file_name(name));
    Client::send(match words.next() {
        None => request,
        Some("FILE") => request.multipart(form("more.txt", b"more")),
        Some("TUS") => {
            let container = filled("{c}", names);
            let metadata = crate::uploads::tus_metadata(&[
                ("purpose", "file"),
                ("containerId", &container),
                ("filename", "parts.bin"),
            ]);
            request
                .header("Tus-Resumable", "1.0.0")
                .header("Upload-Length", "4")
                .header("Upload-Metadata", metadata)
        }
        Some(body) => {
            let body: Value = serde_json::from_str(&filled(body, names)).expect("a body");
            request.json(&body)
        }
    })
    .await
}

/// As [`ask`], for what has to succeed.
async fn done(client: &Client, call: &str, names: &[&Names]) -> Value {
    let answer = ask(client, TEST_WS, call, names).await;
    let (status, text) = (answer.status, answer.text());
    assert!(status.is_success(), "{call}: {status}: {text}");
    serde_json::from_str(&text).unwrap_or_default()
}

fn text(value: &Value, member: &str) -> String {
    let text = value[member].as_str();
    text.unwrap_or_else(|| panic!("{member} in {value}"))
        .to_owned()
}

/// The people, signed in, and whom the operations name.
struct People {
    clients: BTreeMap<&'static str, Client>,
    names: Names,
}

impl People {
    /// `extra` is a member of the workspace who asks nothing: whom `members: add` adds.
    async fn of(ts: &TestServer) -> Self {
        let mut clients = BTreeMap::from([("admin", ts.client.clone())]);
        let mut names = Names::from([("said", said("said").to_string())]);
        let set = async |statement: String| {
            let done = ts.app.store().execute_unchecked(&statement).await;
            done.expect("what the account is");
        };
        for (name, role) in [
            ("editor", "member"),
            ("commenter", "member"),
            ("viewer", "member"),
            ("member", "member"),
            ("guest", "guest"),
            ("ws-admin", "admin"),
            ("extra", "member"),
            ("org-admin", ""),
            ("other-ws", ""),
        ] {
            let client = ts.add_user(&format!("table.{name}")).await;
            let id = client.me().await.id;
            // A new account is a member of the test workspace: what it is there is set,
            // or it is taken out, to be of the root workspace alone.
            let change = match role {
                "" => "DELETE FROM workspace_members".to_owned(),
                role => format!("UPDATE workspace_members SET role = '{role}'"),
            };
            let there = format!("user_id = '{id}' AND workspace_id = '{TEST_WORKSPACE_ID}'");
            set(format!("{change} WHERE {there}")).await;
            clients.insert(name, client);
            names.insert(name, id);
        }
        let org_admin = &names["org-admin"];
        set(format!(
            "UPDATE organization_members SET role = 'admin' WHERE user_id = '{org_admin}'"
        ))
        .await;
        // The workspace's administrators make its teams.
        let team = done(
            &clients["ws-admin"],
            r#"POST /teams {"name": "Table"}"#,
            &[],
        )
        .await;
        names.insert("team", text(&team, "id"));
        Self { clients, names }
    }
}

/// A server for the tables, with the organization's AI assistant on and pointed at a
/// fake of the provider, and public links on, as they are by default.
async fn table_server() -> (TestServer, crate::fake_anthropic::FakeAnthropic) {
    let fake = crate::fake_anthropic::FakeAnthropic::start().await;
    let setup = Setup::local_mode().ai(fake.settings());
    let ts = setup.start().await.init_basic().await;
    let org_id = crate::oidc::org_of(&ts).await;
    crate::ai::set(&ts.client, &org_id, &json!({"enabled": true})).await;
    (ts, fake)
}

/// Makes a container of `kind` and `scope` with its people: an editor, a commenter and a
/// viewer, the guest as an editor on one for the invited only, the team as a viewer; a
/// file, sharing on, and a card with an attachment and a view, or two pages or units, the
/// first written twice and commented on by the admin. Names the block (`p`), another page
/// or the view (`second`) and the rest.
async fn make(people: &People, kind: Kind, scope: &'static str) -> Names {
    let owner = &people.clients["admin"];
    let (places, template) = match kind {
        Kind::Board => ("boards", ""),
        Kind::Template => ("boards", r#", "isTemplate": true"#),
        Kind::Wiki => ("wikis", ""),
        Kind::Course => ("courses", ""),
    };
    let call = format!(r#"POST /{places} {{"visibility": "{scope}"{template}}}"#);
    let mut things = nothing(scope);
    things.insert("c", text(&done(owner, &call, &[]).await, "id"));
    for role in ["editor", "commenter", "viewer", "guest"] {
        let given = match role {
            "guest" if scope == OPEN => continue,
            "guest" => "editor",
            role => role,
        };
        let member =
            format!(r#"{{"containerId": "{{c}}", "userId": "{{{role}}}", "role": "{given}"}}"#);
        for call in [
            "POST /containers/{c}/members",
            "PUT /containers/{c}/members/{who}",
        ] {
            let call = call.replace("{who}", &people.names[role]);
            done(
                owner,
                &format!("{call} {member}"),
                &[&things, &people.names],
            )
            .await;
        }
    }
    let team = r#"PUT /containers/{c}/teams/{team} {"role": "viewer"}"#;
    done(owner, team, &[&things, &people.names]).await;
    let file = done(owner, "POST /containers/{c}/files FILE", &[&things]).await;
    things.insert("f", text(&file, "fileId"));
    done(
        owner,
        r#"POST /containers/{c}/public-link {"enabled": true}"#,
        &[&things],
    )
    .await;
    match kind {
        Kind::Board | Kind::Template => {
            let card = r#"POST /boards/{c}/cards {"title": "a card"}"#;
            let card = done(owner, card, &[&things]).await;
            things.insert("p", text(&card, "id"));
            let view = r#"POST /boards/{c}/views {"title": "a view", "viewType": "board"}"#;
            things.insert(
                "second",
                text(&done(owner, view, &[&things]).await["view"], "id"),
            );
            let attach = r#"POST /boards/{c}/cards/{p}/attachments {"fileId": "{f}"}"#;
            things.insert(
                "attachment",
                text(&done(owner, attach, &[&things]).await, "id"),
            );
        }
        Kind::Wiki | Kind::Course => {
            let all = if kind == Kind::Wiki {
                "/wikis/{c}/pages"
            } else {
                "/courses/{c}/units"
            };
            for name in ["p", "second"] {
                let made = format!(r#"POST {all} {{"title": "{name}"}}"#);
                let made = done(owner, &made, &[&things]).await;
                things.insert(name, text(&made, "id"));
            }
            for body in ["first", "second"] {
                let read = done(owner, &format!("GET {all}/{{p}}"), &[&things]).await;
                let change = json!({"readAt": read["updatedAt"], "body": said(body)});
                done(owner, &format!("PATCH {all}/{{p}} {change}"), &[&things]).await;
            }
            let comment = format!(
                "POST {all}/{{p}}/comments {}",
                json!({"body": said("theirs")})
            );
            let comment = done(owner, &comment, &[&things]).await;
            things.insert("comment", text(&comment, "id"));
            things.insert("comment at", comment["updatedAt"].to_string());
            if kind == Kind::Wiki {
                let versions = "GET /wikis/{c}/pages/{p}/body-versions";
                let versions = done(owner, versions, &[&things]).await;
                things.insert("version", versions[0]["version"].to_string());
            }
        }
    }
    things
}

/// Identifiers of nothing, in place of what is made for a question.
fn nothing(scope: &'static str) -> Names {
    let other = if scope == OPEN { INVITED } else { OPEN };
    let mut names = Names::from([
        ("scope", scope.to_owned()),
        ("other scope", other.to_owned()),
        ("f", "missing-file".to_owned()),
        ("comment at", "1".to_owned()),
        ("version", "1".to_owned()),
    ]);
    for name in ["c", "p", "second", "comment", "attachment"] {
        names.insert(name, UNKNOWN_ID.to_owned());
    }
    names
}

/// Cell summary for the table (status, trash `+`/`-`, reference check, and `=` for identical answers).
fn cell(row: &str, answer: &ApiResponse, things: &Names, nothing: Option<&ApiResponse>) -> String {
    let status = answer.status.as_u16();
    let named = match row {
        "trash: list" => Some(&things["c"]),
        "references: resolve" => Some(&things["p"]),
        _ => None,
    };
    if let Some(named) = named.filter(|_| answer.status.is_success()) {
        let listed = if answer.text().contains(named.as_str()) {
            "+"
        } else {
            "-"
        };
        return format!("{status}{listed}");
    }
    let alike = nothing.is_some_and(|nothing| nothing.problem() == answer.problem());
    format!("{status}{}", if alike { "=" } else { "" })
}

/// The table of a kind: for each row, the cells in the order of [`COLUMNS`].
struct Table(Vec<(&'static str, Vec<String>)>);

impl Table {
    async fn of(people: &People, kind: Kind) -> Self {
        let own = match kind {
            Kind::Board | Kind::Template => OF_BOARD,
            Kind::Course => OF_COURSE,
            Kind::Wiki => OF_WIKI,
        };
        // Who works in another workspace asks under theirs.
        let place = |who| if who == "other-ws" { ROOT_WS } else { TEST_WS };
        // The category each files boards under; an identifier of nothing for who has none.
        let mut categories = BTreeMap::new();
        for (_, who, _) in COLUMNS {
            let entry = people.clients[who]
                .get(&format!("{}/entry", place(who)))
                .await;
            let category = entry.value()["categories"][0]["id"]
                .as_str()
                .map(str::to_owned);
            let category = category.unwrap_or_else(|| UNKNOWN_ID.to_owned());
            categories.insert(who, Names::from([("category", category)]));
        }
        let mut rows = Vec::new();
        for (row, call, before) in ops(SHARED).chain(ops(own)) {
            let mut made: BTreeMap<&str, Names> = BTreeMap::new();
            let mut cells = Vec::new();
            for (_, who, scope) in COLUMNS {
                if !made.contains_key(scope) {
                    let things = make(people, kind, scope).await;
                    if let Some(before) = before {
                        done(&people.clients["admin"], before, &[&things]).await;
                    }
                    made.insert(scope, things);
                }
                let (things, client, at) = (&made[scope], &people.clients[who], place(who));
                let names = [things, &people.names, &categories[who]];
                let answer = ask(client, at, call, &names).await;
                // Who is not in the workspace is compared with a question about nothing.
                let of_nothing = if OUTSIDE.contains(&who) {
                    let nothing = nothing(scope);
                    Some(ask(client, at, call, &[&nothing, names[1], names[2]]).await)
                } else {
                    None
                };
                cells.push(cell(row, &answer, things, of_nothing.as_ref()));
                if answer.status.is_success() {
                    let given: Value = serde_json::from_slice(&answer.body).unwrap_or_default();
                    if let Some(upload) = given["uploadId"].as_str() {
                        let gone = client.delete(&format!("{at}/uploads/{upload}")).await;
                        assert!(gone.status.is_success(), "{}", gone.text());
                    }
                    if !call.starts_with("GET") {
                        made.remove(scope);
                    }
                }
            }
            rows.push((row, cells));
        }
        Self(rows)
    }

    /// The cells of one row, by column.
    fn row(&self, row: &str) -> &[String] {
        let found = self.0.iter().find(|(name, _)| *name == row);
        &found.unwrap_or_else(|| panic!("no row {row}")).1
    }

    fn cell(&self, row: &str, column: &str) -> &str {
        let at = COLUMNS.iter().position(|(header, ..)| *header == column);
        &self.row(row)[at.unwrap_or_else(|| panic!("no column {column}"))]
    }

    /// Compares the table with its file, or writes the file when asked to.
    fn check_file(&self, kind: &str) {
        let mut actual = format!(
            "# Status code by operation and person, on a {kind}. Columns: see role_table.rs.\n"
        );
        let _ = write!(actual, "{:<24}", "operation");
        for (name, ..) in COLUMNS {
            let _ = write!(actual, "{name:>12}");
        }
        actual.push('\n');
        for (row, cells) in &self.0 {
            let _ = write!(actual, "{row:<24}");
            for cell in cells {
                let _ = write!(actual, "{cell:>12}");
            }
            actual.push('\n');
        }
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/api/role_table")
            .join(format!("{kind}.txt"));
        if std::env::var("FVOCI_REGRESSION_UPDATE").as_deref() == Ok("1") {
            assert!(std::env::var_os("CI").is_none(), "no recording under CI");
            std::fs::write(&path, actual).expect("the table is written");
            return;
        }
        let pinned = std::fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        if pinned != actual {
            let lines = pinned.lines().zip(actual.lines());
            let differences: Vec<String> = lines
                .filter(|(want, got)| want != got)
                .map(|(want, got)| format!("- {want}\n+ {got}"))
                .collect();
            panic!(
                "the table of {kind} differs from its file:\n{}",
                differences.join("\n")
            );
        }
    }

    /// Checks that who has not joined the open container is answered `status` in `rows`.
    fn unjoined(&self, kind: &str, rows: &str, status: &str) {
        for row in rows.split(", ") {
            assert_eq!(
                self.cell(row, UNJOINED),
                status,
                "an open {kind} unjoined: {row}"
            );
        }
    }

    /// Checks that who has not joined the open container reads `rows` as its viewer does.
    fn unjoined_reads(&self, kind: &str, rows: &str) {
        for row in rows.split(", ") {
            let cell = self.cell(row, UNJOINED);
            assert_eq!(
                cell,
                self.cell(row, "viewer"),
                "an open {kind} unjoined: {row}"
            );
            assert!(
                cell.starts_with('2'),
                "an open {kind} unjoined: {row}: {cell}"
            );
        }
    }
}

/// The rows of an open wiki that who has not joined it reads. A suggestion of the
/// assistant changes nothing of the page.
const WIKI_READS: &str = "container: get, members: list, teams: list, files: get, files: info, \
     file versions: list, file versions: get, references: to, references: resolve, pages: tree, \
     pages: get, pages: comments, pages: versions, pages: comment versions, pages: version, \
     ai: assist";

/// What is not a change of the wiki: joining it, leaving it (who reads it may leave it,
/// and leaving a container one is no member of changes nothing, 204), and what the reader
/// keeps of it in their own sidebar, stars and trash.
const NOT_A_CHANGE: &str = "members: join, members: leave, sidebar: category, sidebar: hide, \
     sidebar: unhide, favorites: star it, favorites: star a block, trash: list";

/// A wiki answers as a board does where both have the operation. Unjoined, an open wiki
/// and an open board are both read as by their viewer, and nothing of either is changed,
/// duplicated, or exported until joined. Who is not in the workspace finds nothing there.
fn check_board_and_wiki(board: &Table, wiki: &Table) {
    board.check_file("board");
    wiki.check_file("wiki");
    for (row, ..) in ops(SHARED) {
        assert_eq!(board.row(row), wiki.row(row), "{row}");
    }
    wiki.unjoined_reads("wiki", WIKI_READS);
    board.unjoined_reads(
        "board",
        "members: list, teams: list, files: get, references: to, cards: list, cards: get, \
         cards: previews, views: list, views: get, attachments: list, cards: body versions, \
         ai: assist",
    );
    board.unjoined(
        "board",
        "cards: create, cards: patch, comments: create, cards: keep version, cards: trash, \
         board: duplicate, board: export, container: Markdown export",
        "403",
    );
    // A comment, a change or the removal of the admin's, bringing that back, or a version
    // of the body.
    wiki.unjoined(
        "wiki",
        "pages: comment, pages: comment change, pages: comment delete, pages: comment restore, \
         pages: version restore, pages: keep version",
        "403",
    );
    let read_or_kept: Vec<&str> = WIKI_READS
        .split(", ")
        .chain(NOT_A_CHANGE.split(", "))
        .collect();
    for (row, _) in &wiki.0 {
        let cell = wiki.cell(row, UNJOINED);
        assert!(
            read_or_kept.contains(row) || !cell.starts_with('2'),
            "{row}: {cell}"
        );
    }
    for (table, column) in [(board, 0), (board, 1), (wiki, 0), (wiki, 1)] {
        for (row, _) in &table.0 {
            // What lists of their own answer has nothing of it (`-`); anything else is to
            // the letter what is answered about nothing.
            let cell = table.cell(row, OUTSIDE[column]);
            assert!(
                matches!(cell, "404=" | "200-"),
                "{}: {row}: {cell}",
                OUTSIDE[column]
            );
        }
    }
}

/// Every operation a course shares with a wiki, by its own name or by that of its units,
/// matches it cell for cell across all 11 columns.
fn check_course(course: &Table, wiki: &Table) {
    for (row, ..) in ops(SHARED) {
        assert_eq!(course.row(row), wiki.row(row), "course vs wiki on {row}");
    }
    for row in [
        "tree", "get", "create", "patch", "move", "comments", "comment",
    ] {
        let (unit, page) = (format!("units: {row}"), format!("pages: {row}"));
        assert_eq!(course.row(&unit), wiki.row(&page), "{unit} vs {page}");
    }
    course.unjoined("course", "course: duplicate, course: export", "403");
}

/// On a template, every column except `member@open` matches a board; on `member@open`
/// joining is refused (403) while reading, duplicating and exporting are allowed.
fn check_template(template: &Table, board: &Table) {
    for (row, of_template) in &template.0 {
        // No star goes on a template, nor on what is in one (`app/favorites.rs`): it is as
        // nothing is, to every role.
        if row.starts_with("favorites:") {
            let nothing = of_template.iter().all(|told| told.starts_with("404"));
            assert!(nothing, "{row} on a template: {of_template:?}");
            continue;
        }
        for (column, ..) in COLUMNS.iter().filter(|(column, ..)| *column != UNJOINED) {
            let (got, want) = (template.cell(row, column), board.cell(row, column));
            assert_eq!(got, want, "template vs board on {row}: {column}");
        }
    }
    template.unjoined(
        "template",
        "members: join, container: patch title, cards: create, comments: create",
        "403",
    );
    template.unjoined(
        "template",
        "container: get, members: list, teams: list, files: get, cards: list, cards: get, \
         views: list, views: get, board: export, container: Markdown export",
        "200",
    );
    template.unjoined("template", "board: duplicate", "201");
}

/// Checks a diary in the owner's personal space: its owner reads and writes it, nobody is
/// added to it, and to every other actor it is as nothing is, under both the personal
/// workspace and the shared one.
async fn check_diary(ts: &TestServer, people: &People) {
    let workspaces: Vec<fvoci_model::UserWorkspace> =
        ts.client.get("/users/me/workspaces").await.ok_json();
    let mut own = workspaces
        .iter()
        .filter(|w| w.kind == fvoci_model::OrgKind::Personal);
    let own = format!("/w/{}", own.next().expect("owner personal workspace").id);
    let made = ts
        .client
        .post(&format!("{own}/diaries"), &json!({"title": "Journal"}))
        .await;
    let diary = text(&made.created_json(), "id");
    ts.client
        .get(&format!("{own}/containers/{diary}"))
        .await
        .check_ok();
    let entry = json!({"date": "2026-11-25"});
    let entry = ts
        .client
        .post(&format!("{own}/diaries/{diary}/entries"), &entry)
        .await;
    let entry = text(&entry.created_json(), "id");
    let member = json!({"userId": people.names["viewer"], "role": "viewer"});
    let added = ts
        .client
        .post(&format!("{own}/containers/{diary}/members"), &member)
        .await;
    assert_eq!(
        added.status.as_u16(),
        404,
        "diary rejects shared membership route"
    );
    for (_, who, _) in COLUMNS.iter().filter(|(_, who, _)| *who != "admin") {
        for ws in [own.as_str(), TEST_WS] {
            for (real, fake) in [
                (
                    format!("containers/{diary}"),
                    format!("containers/{UNKNOWN_ID}"),
                ),
                (
                    format!("diaries/{diary}/entries/{entry}"),
                    format!("diaries/{UNKNOWN_ID}/entries/{UNKNOWN_ID}"),
                ),
            ] {
                let client = &people.clients[who];
                let got = client.get(&format!("{ws}/{real}")).await;
                let miss = client.get(&format!("{ws}/{fake}")).await;
                assert_eq!(got.status.as_u16(), 404, "{who} {ws}/{real}");
                assert_eq!(got.problem(), miss.problem(), "{who} {ws}/{real}");
            }
        }
    }
}

/// The answers of a board and a wiki are their files, and live HTTP answers of a course, a
/// template and a diary match them across every role and scope.
#[tokio::test]
async fn every_kind_of_container_answers_each_role_as_its_table_says() {
    let (ts, fake) = table_server().await;
    let people = People::of(&ts).await;
    let board = Table::of(&people, Kind::Board).await;
    let wiki = Table::of(&people, Kind::Wiki).await;
    check_board_and_wiki(&board, &wiki);
    check_course(&Table::of(&people, Kind::Course).await, &wiki);
    check_template(&Table::of(&people, Kind::Template).await, &board);
    check_diary(&ts, &people).await;
    ts.teardown().await;
    fake.stop();
}

/// Expected permission set for `(actor, role, scope)` in the pure permission matrix.
fn expected_permissions(
    actor: &str,
    role: Option<ContainerRole>,
    scope: ContainerScope,
) -> Vec<ContainerPermission> {
    use ContainerPermission::{
        CommentCards, Delete, Join, ListMembers, ManageCards, ManageOthersComments,
        ManageProperties, ManageRoles, ManageType, See, Share, View,
    };
    let works_there = matches!(actor, "member" | "ws-admin");
    if scope == BuiltIn {
        return if works_there {
            vec![See, View, ListMembers]
        } else {
            Vec::new()
        };
    }
    if matches!(actor, "org-admin" | "stranger") {
        return Vec::new();
    }
    let role = role.map(|role| {
        if actor == "guest" {
            role.min(Editor)
        } else {
            role
        }
    });
    let mut set = Vec::new();
    if role.is_some() {
        set.extend([See, View, ListMembers]);
    }
    if role >= Some(Commenter) {
        set.push(CommentCards);
    }
    if role >= Some(Editor) {
        set.extend([ManageCards, ManageProperties]);
    }
    if role >= Some(Admin) {
        set.extend([ManageType, ManageRoles, Delete, Share, ManageOthersComments]);
    }
    if works_there && scope == OpenToRead {
        set.push(Join);
    }
    if works_there && matches!(scope, OpenToRead | OpenTemplate) {
        set.extend([See, View, ListMembers]);
    }
    if actor == "ws-admin" {
        set.extend([See, ListMembers, ManageRoles, Delete]);
    }
    let all = ContainerPermission::ALL.into_iter();
    all.filter(|p| set.contains(p)).collect()
}

/// Every container shape: its kind, whether it is a template and a built-in one, its
/// visibility, and the scope it has.
const SHAPES: [(
    ContainerKind,
    bool,
    bool,
    ContainerVisibility,
    ContainerScope,
); 13] = {
    use ContainerKind::{Board, Course, Diary, Wiki};
    [
        (Board, false, false, Private, InvitedOnly),
        (Board, false, false, Open, OpenToRead),
        (Wiki, false, false, Private, InvitedOnly),
        (Wiki, false, false, Open, OpenToRead),
        (Course, false, false, Private, InvitedOnly),
        (Course, false, false, Open, OpenToRead),
        (Diary, false, false, Private, InvitedOnly),
        (Diary, false, false, Open, InvitedOnly),
        (Board, true, false, Private, InvitedOnlyTemplate),
        (Board, true, false, Open, OpenTemplate),
        (Course, true, false, Private, InvitedOnlyTemplate),
        (Course, true, false, Open, OpenTemplate),
        (Board, true, true, Open, BuiltIn),
    ]
};

/// Every workspace and organization actor shape.
const ACTORS: [(&str, Option<OrgRole>, Option<WorkspaceRole>); 5] = [
    ("member", Some(OrgRole::Member), Some(WorkspaceRole::Member)),
    ("guest", None, Some(WorkspaceRole::Guest)),
    (
        "ws-admin",
        Some(OrgRole::Member),
        Some(WorkspaceRole::Admin),
    ),
    ("org-admin", Some(OrgRole::Admin), None),
    ("stranger", None, None),
];

/// Every role (`admin`, `editor`, `commenter`, `viewer`, `guest`, `unjoined`) across
/// every container kind (`board`, `wiki`, `course`, `diary`, `template`) yields the
/// exact permission set, collab document mode, management-only flag, and guest-invite
/// rule.
#[test]
fn role_and_scope_permission_matrix_matches_across_every_container_kind() {
    let roles = [
        None,
        Some(Viewer),
        Some(Commenter),
        Some(Editor),
        Some(Admin),
    ];
    let ws = fvoci_model::Workspace {
        guest_invitations: true,
        ..Default::default()
    };
    for (kind, is_template, is_builtin, visibility, expected_scope) in SHAPES {
        let container = fvoci_model::Container {
            kind,
            is_template,
            is_builtin,
            visibility,
            ..Default::default()
        };
        let scope = ContainerScope::of(&container);
        let label = format!("{kind:?} {visibility:?} template={is_template} {is_builtin}");
        assert_eq!(scope, expected_scope, "{label}");
        for (name, org, workspace) in ACTORS {
            // A team is no admin of a container.
            let of_team = roles.iter().filter(|role| **role != Some(Admin));
            for (role, team_role) in roles
                .iter()
                .flat_map(|r| of_team.clone().map(move |t| (*r, *t)))
            {
                let label = format!("{label} actor={name} role={role:?} team={team_role:?}");
                let facts = permissions::ContainerFacts {
                    scope,
                    role,
                    team_role,
                };
                let granted = permissions::grant(Actor { org, workspace }, facts);
                let actual: Vec<ContainerPermission> = ContainerPermission::ALL
                    .into_iter()
                    .filter(|p| granted.allows(*p))
                    .collect();
                let works_there = matches!(name, "member" | "ws-admin");
                let effective = if works_there {
                    role.max(team_role)
                } else {
                    role
                };
                assert_eq!(
                    actual,
                    expected_permissions(name, effective, scope),
                    "{label}"
                );
                let doc = if actual.contains(&ContainerPermission::ManageCards) {
                    Some(DocMode::Write)
                } else {
                    actual
                        .contains(&ContainerPermission::View)
                        .then_some(DocMode::Read)
                };
                assert_eq!(permissions::doc_mode(granted), doc, "{label}");
                let manages = actual.contains(&ContainerPermission::ManageRoles);
                let invites = !is_template && !is_builtin && manages;
                assert_eq!(
                    permissions::invites_guests(granted, scope, &ws),
                    invites,
                    "{label}"
                );
            }
        }
    }
}
