//! Diaries through the routes: a space has its first diary once and so many at most, a
//! day has one entry however it is asked for, a day is a day of the calendar that is
//! not far ahead, an entry is changed, deleted and brought back to a day that is free,
//! and a diary goes into an archive and comes out of one as a new diary, in a space
//! alone.

use fvoci_model::{
    BODY_MAX_BYTES, BODY_MAX_NODES, Block, BlockType, Container, ContainerKind,
    ContainerVisibility, ContainersAndBlocks, DIARIES_PER_SPACE, DiaryDate, new_id,
};
use fvoci_store::NewContainers;
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::common::{Client, ROOT_WORKSPACE_ID, Setup, TestServer};
use crate::export::import;
use crate::rooms::paragraphs;
use crate::steps::Steps;

/// A server, and the path of the workspace of its first user's own space.
pub(crate) async fn in_a_space() -> (TestServer, String) {
    let th = Setup::local_mode().start().await.init_basic().await;
    let own = crate::own_space::own_workspace(&th.client).await.id;
    (th, format!("/w/{own}"))
}

/// As [`in_a_space`], where the steps name the space `ws` and a diary of it `D`.
async fn with_a_diary() -> (TestServer, Steps) {
    let (th, ws) = in_a_space().await;
    let mut steps = Steps::of(&th);
    steps.name("own", last_of(&ws));
    steps.name("ws", ws);
    steps.name("most", DIARIES_PER_SPACE.to_string());
    steps.name("D", a_diary(&th.client, steps.named("ws")).await);
    (th, steps)
}

pub(crate) fn text_of(value: &Value, member: &str) -> String {
    let text = value[member].as_str();
    text.unwrap_or_else(|| panic!("{member} in {value}"))
        .to_owned()
}

/// Makes a diary in the space and returns its path.
pub(crate) async fn a_diary(client: &Client, ws: &str) -> String {
    let made: Value = client
        .post(&format!("{ws}/diaries"), &json!({}))
        .await
        .created_json();
    format!("{ws}/diaries/{}", text_of(&made, "id"))
}

/// The identifier a path ends with.
pub(crate) fn last_of(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// Makes the entry of the day, which had none, and returns it.
pub(crate) async fn written(client: &Client, diary: &str, entry: &Value) -> Value {
    client
        .post(&format!("{diary}/entries"), entry)
        .await
        .created_json()
}

/// Writes the body of the entry `made`, as who read it as it was made.
pub(crate) async fn write_body(client: &Client, entry: &str, made: &Value, text: &str) -> Value {
    let patch = json!({"readAt": made["updatedAt"], "body": paragraphs(&[text])});
    client.patch(entry, &patch).await.ok_json()
}

/// Asks twice at once, and names what both are answered with: one made it, and the other
/// found it.
async fn made_once(steps: &mut Steps, name: &str, step: &str) {
    let (one, other) = tokio::join!(steps.ask(step), steps.ask(step));
    let mut statuses = [one.status, other.status];
    statuses.sort();
    let expected = [StatusCode::OK, StatusCode::CREATED];
    assert_eq!(statuses, expected, "made once");
    let id = text_of(&one.value(), "id");
    assert_eq!(id, text_of(&other.value(), "id"), "one for both");
    steps.name(name, id);
}

/// What opens "the diary" of a space makes it once, whoever asks first, and a space
/// has so many diaries: one more is refused with the limit, until one goes to the
/// trash. One in the trash is not counted, and does not come back to a full space.
#[tokio::test]
async fn a_space_has_its_first_diary_once_and_so_many_at_most() {
    let (th, ws) = in_a_space().await;
    let mut steps = Steps::of(&th);
    steps.name("ws", ws);
    steps.name("most", DIARIES_PER_SPACE.to_string());
    made_once(&mut steps, "d", r#"POST {ws}/diaries {"ifNone": true}"#).await;
    let asked = r#"
POST {ws}/diaries {"ifNone": true} => 200 | /id is "{d}"
  | has {"kind": "diary", "visibility": "private", "title": ""}
POST {ws}/diaries {"kind": "wiki"} => 400"#;
    steps.run(asked).await;
    for _ in 1..DIARIES_PER_SPACE {
        steps
            .run(r#"POST {ws}/diaries {"title": "Volume"} => 201"#)
            .await;
    }
    let asked = r#"
GET {ws}/diaries => 200 | len {most} | /0/id is "{d}"
POST {ws}/diaries {} => 400 | because too_many_diaries | /limit is {most}
DELETE {ws}/containers/{d} => 204
POST {ws}/diaries {} => 201
POST {ws}/containers/{d}/restore {} => 400 | because too_many_diaries"#;
    steps.run(asked).await;
    th.teardown().await;
}

/// A day has one entry: who asks for the entry of a day that has one is answered with
/// it, and nothing of the request is stored. A day says its entry and its mood, and
/// nothing else.
#[tokio::test]
async fn a_day_has_one_entry_whoever_asks_for_it() {
    let (th, mut steps) = with_a_diary().await;
    let leap = r#"POST {D}/entries {"date": "2024-02-29", "mood": "good", "weather": "맑음", "place": "집"}"#;
    made_once(&mut steps, "e", leap).await;
    steps.name("d", last_of(steps.named("D")).to_owned());
    let asked = r#"
POST {D}/entries {"date": "2024-02-29", "mood": "awful", "weather": "비"} => 200
  | has {"mood": "good", "weather": "맑음", "place": "집"}
  | has {"diaryId": "{d}", "body": null, "date": "2024-02-29"}
GET {D}/days?from=2024-02-01&to=2024-02-29 => 200
  | is [{"date": "2024-02-29", "entryId": "{e}", "mood": "good"}]"#;
    steps.run(asked).await;
    th.teardown().await;
}

/// The day of an entry is a day of the calendar, written as one, and no more than two
/// days after the server's own; the mood, the weather and the place are what they may
/// be, and an entry is made with nothing else.
#[tokio::test]
async fn the_day_of_an_entry_is_a_day_of_the_calendar_not_far_ahead() {
    let (th, mut steps) = with_a_diary().await;
    // The server does not know where the writer is: every time zone's today is within
    // two days of its own day.
    let now = jiff::Timestamp::now().as_millisecond();
    let today = DiaryDate::of_utc_millis(now).expect("today");
    let ahead = |days: i32| today.plus_days(days).expect("a day").to_string();
    let far = [ahead(3), ahead(400)];
    let days = "2026-02-30, 2025-02-29, 2026-13-01, 2026-00-10, 0000-01-01, 20260101, 2026-1-1, \
                2026-11-21T00:00:00Z,  2026-11-21, 어제, ";
    for day in days.split(", ").chain(far.iter().map(String::as_str)) {
        steps.name("day", day);
        steps
            .run(r#"POST {D}/entries {"date": "{day}"} => 400 | at /date"#)
            .await;
    }
    steps.name("longest", "가".repeat(100));
    for member in [
        r#""date": 20261121"#,
        r#""date": "2024-03-01", "mood": "ecstatic""#,
        r#""date": "2024-03-01", "mood": 3"#,
        r#""date": "2024-03-01", "weather": "{longest}가""#,
        r#""date": "2024-03-01", "place": "{longest}p""#,
        r#""date": "2024-03-01", "title": "a title of its own""#,
        r#""date": "2024-03-01", "body": {says not written here}"#,
    ] {
        steps
            .run(&format!("POST {{D}}/entries {{{member}}} => 400"))
            .await;
    }
    for (name, days) in [("yesterday", -1), ("today", 0), ("last", 2)] {
        steps.name(name, ahead(days));
        steps
            .run(&format!(
                r#"POST {{D}}/entries {{"date": "{{{name}}}"}} => 201"#
            ))
            .await;
    }
    let asked = r#"
POST {D}/entries {"date": "2024-03-01", "weather": "{longest}", "mood": null} => 201
POST {D}/entries {"date": "1987-06-10"} => 201
GET {D}/days?from={yesterday}&to={last} => 200 | len 3
GET {D}/days?from=1987-06-10&to=1987-06-10 => 200 | len 1
GET {D}/days?from=2024-03-01&to=2024-03-01 => 200 | len 1"#;
    steps.run(asked).await;
    th.teardown().await;
}

/// The page of a day lists its entries in every year, the latest first, and the 29th of
/// February those of leap years; the days that are written are listed the earliest
/// first, as far as they are asked: a year at most, both of its ends counted, and a range
/// that ends before it begins is of no days.
#[tokio::test]
async fn the_days_of_a_diary_are_read_by_month_and_day_and_by_range() {
    let (th, mut steps) = with_a_diary().await;
    steps.name("other", a_diary(&th.client, steps.named("ws")).await);
    steps.name("limit", fvoci_model::DAYS_PER_LIST.to_string());
    let asked = r#"
POST {D}/entries {"date": "2023-02-28"} => 201
POST {D}/entries {"date": "2020-02-29"} => 201
POST {D}/entries {"date": "2024-02-29"} => 201
POST {D}/entries {"date": "2020-02-28"} => 201
POST {other}/entries {"date": "2016-02-29"} => 201
GET {D}/days/02-29 => 200 | /*/date is ["2024-02-29", "2020-02-29"]
GET {D}/days/02-28 => 200 | /*/date is ["2023-02-28", "2020-02-28"]
GET {D}/days/12-25 => 200 | is []
GET {D}/days?from=2020-01-01&to=2020-12-31 => 200 | /*/date is ["2020-02-28", "2020-02-29"]
GET {D}/days?from=2024-02-01&to=2024-02-29 => 200 | /*/date is ["2024-02-29"]
GET {D}/days?from=2023-02-28&to=2024-02-28 => 200 | /*/date is ["2023-02-28"]
GET {D}/days?from=2024-03-01&to=2024-03-31 => 200 | is []
GET {D}/days?from=2024-03-01&to=2020-01-01 => 200 | is []
GET {D}/days?from=2024-02-30&to=2024-03-01 => 400 | at parameter from
GET {D}/days?from=2024-02-01&to=march => 400 | at parameter to
GET {D}/days => 400 | at parameter from
GET {D}/days?to=2024-02-01 => 400 | at parameter from
GET {D}/days?from=2024-02-01 => 400 | at parameter to
GET {D}/days?from=2023-02-28&to=2024-02-29 => 400 | at parameter to | /limit is {limit}"#;
    steps.run(asked).await;
    for no_day in ["02-30", "2-29", "13-01", "0229", "2024-02-29", "today"] {
        steps.name("no-day", no_day);
        steps
            .run("GET {D}/days/{no-day} => 400 | at parameter monthDay")
            .await;
    }
    th.teardown().await;
}

/// The runs of a diary are its written days one after the other, across the ends of
/// months and years and through 29 February, of that diary alone; an entry in the trash
/// breaks its run, and one brought back joins it again. 2025 has no 29 February.
#[tokio::test]
async fn the_runs_of_a_diary_are_its_written_days_one_after_the_other() {
    let (th, mut steps) = with_a_diary().await;
    steps.name("other", a_diary(&th.client, steps.named("ws")).await);
    let asked = r#"
GET {D}/runs => 200 | is []
POST {D}/entries {"date": "2024-03-03"} => 201
POST {D}/entries {"date": "2023-12-31"} => 201
POST {D}/entries {"date": "2024-02-28"} => 201
POST {D}/entries {"date": "2024-01-01"} => 201
POST {D}/entries {"date": "2024-02-29", "mood": "good"} => 201 | leap=/id
POST {D}/entries {"date": "2024-03-01"} => 201
POST {D}/entries {"date": "2025-02-28"} => 201
POST {D}/entries {"date": "2025-03-01"} => 201
POST {other}/entries {"date": "2024-03-02"} => 201
GET {D}/runs => 200 | /*/from is ["2023-12-31", "2024-02-28", "2024-03-03", "2025-02-28"]
  | /*/to is ["2024-01-01", "2024-03-01", "2024-03-03", "2025-03-01"] | /*/days is [2, 3, 1, 2]
DELETE {D}/entries/{leap} => 204
GET {D}/runs => 200 | /*/days is [2, 1, 1, 1, 2]
  | /*/from is ["2023-12-31", "2024-02-28", "2024-03-01", "2024-03-03", "2025-02-28"]
  | /*/to is ["2024-01-01", "2024-02-28", "2024-03-01", "2024-03-03", "2025-03-01"]
POST {D}/entries/{leap}/restore {} => 200
GET {D}/runs => 200 | /1 has {"from": "2024-02-28", "to": "2024-03-01", "days": 3}"#;
    steps.run(asked).await;
    th.teardown().await;
}

/// The body and the notes of a day go in one patch under one `readAt`, as a page sends
/// them when it goes: both are written, or, where the entry changed since it was read,
/// neither.
#[tokio::test]
async fn the_body_and_the_notes_are_written_together_or_not_at_all() {
    let (th, mut steps) = with_a_diary().await;
    let asked = r#"
POST {D}/entries {"date": "2024-03-01"} => 201 | e=/id | /updatedAt number | made=/updatedAt
PATCH {D}/entries/{e} {"readAt": {made}, "body": {says 함께}, "mood": "good", "weather": "비"} => 200
  | has {"body": {says 함께}, "mood": "good", "weather": "비"}
PATCH {D}/entries/{e} {"readAt": {made}, "body": {says 늦게}, "mood": "awful", "place": "집"} => 409
GET {D}/entries/{e} => 200 | has {"body": {says 함께}, "mood": "good", "place": ""}"#;
    steps.run(asked).await;
    th.teardown().await;
}

/// An entry is changed by its patch, which has no member for its day, and its body is
/// kept in versions as a card's is. The entry of another diary, and of nothing, is no
/// entry of this one.
#[tokio::test]
async fn an_entry_is_changed_by_its_patch_and_keeps_its_day() {
    let (th, mut steps) = with_a_diary().await;
    steps.name("other", a_diary(&th.client, steps.named("ws")).await);
    steps.name("long", "w".repeat(101));
    // The body is written whole by who read the entry as it is.
    let asked = r#"
POST {D}/entries {"date": "2024-02-29", "mood": "bad"} => 201 | e=/id
PATCH {D}/entries/{e} {"mood": "great", "weather": "눈", "place": "속초"} => 200
  | has {"mood": "great", "weather": "눈", "place": "속초"}
PATCH {D}/entries/{e} {"mood": null, "place": ""} => 200 | has {"mood": null, "weather": "눈", "place": ""}
PATCH {D}/entries/{e} {"date": "2024-03-01"} => 400
PATCH {D}/entries/{e} {"title": "2024-03-01"} => 400
PATCH {D}/entries/{e} {"fields": {"date": "2024-03-01"}} => 400
PATCH {D}/entries/{e} {"mood": "ecstatic"} => 400
PATCH {D}/entries/{e} {"weather": "{long}"} => 400
PATCH {D}/entries/{e} {"body": {says without having read it}} => 400
GET {D}/entries/{e} => 200 | /date is "2024-02-29" | /updatedAt number | read=/updatedAt
PATCH {D}/entries/{e} {"readAt": {read}, "body": {says 첫 줄}} => 200 | /body is {says 첫 줄} | /updatedAt number | first=/updatedAt
PATCH {D}/entries/{e} {"readAt": {read}, "body": {says 늦은 줄}} => 409
PATCH {D}/entries/{e} {"readAt": {first}, "body": {says 둘째 줄}} => 200
GET {D}/entries/{e}/body-versions => 200"#;
    let versions = steps.run(asked).await;
    let versions: Vec<Value> = versions.json();
    let oldest = versions
        .iter()
        .filter_map(|version| version["version"].as_i64())
        .min();
    steps.name("v", oldest.expect("the body has versions").to_string());
    let asked = r#"
GET {D}/entries/{e}/body-versions/{v} => 200 | kept=/body
POST {D}/entries/{e}/body-versions/{v}/restore {} => 200 | has {"body": {kept}, "date": "2024-02-29"}
GET {D}/entries/{e}/body-versions/999 => 404"#;
    steps.run(asked).await;
    for elsewhere in [
        "{other}/entries/{e}",
        "{D}/entries/{unknown}",
        "{ws}/diaries/{unknown}/entries/{e}",
    ] {
        steps.name("elsewhere", steps.filled(elsewhere));
        let asked = r#"
GET {elsewhere} => 404
PATCH {elsewhere} {"mood": "great", "weather": "눈", "place": "속초"} => 404
DELETE {elsewhere} => 404"#;
        steps.run(asked).await;
    }
    steps
        .run("GET {other}/days?from=2024-01-01&to=2024-12-31 => 200 | is []")
        .await;
    th.teardown().await;
}

/// An entry in the trash holds no day: the day takes another entry, and then the first
/// does not come back until the day is free again.
#[tokio::test]
async fn an_entry_in_the_trash_holds_no_day_and_comes_back_to_a_free_one() {
    let (th, mut steps) = with_a_diary().await;
    let asked = r#"
POST {D}/entries {"date": "2024-02-29", "mood": "bad"} => 201 | e=/id | /updatedAt number | made=/updatedAt
PATCH {D}/entries/{e} {"readAt": {made}, "body": {says 남겨 둔 글}} => 200
DELETE {D}/entries/{e} => 204
GET {D}/entries/{e} => 404
GET {D}/days?from=2024-01-01&to=2024-12-31 => 200 | is []
GET {D}/trash/entries => 200 | len 1 | /0 has {"id": "{e}", "date": "2024-02-29", "mood": "bad"}
POST {D}/entries {"date": "2024-02-29"} => 201 | /id not "{e}" | anew=/id
POST {D}/entries/{e}/restore {} => 409 | because day_taken | /type is "/problems/day-taken"
DELETE {D}/entries/{anew} => 204
POST {D}/entries/{e}/restore {} => 200 | /body is {says 남겨 둔 글}
GET {D}/days?from=2024-01-01&to=2024-12-31 => 200 | /*/date is ["2024-02-29"] | /*/entryId is ["{e}"]
POST {D}/entries/{e}/restore {} => 404
POST {D}/entries/{unknown}/restore {} => 404"#;
    steps.run(asked).await;
    th.teardown().await;
}

/// Writes in the diary `D` the entries of two days, `e` with a body, and an entry in the
/// trash, and returns its archive.
async fn an_archived_diary(steps: &mut Steps) -> Vec<u8> {
    steps.name("d", last_of(steps.named("D")).to_owned());
    let asked = r#"
POST {D}/entries {"date": "2024-02-29", "mood": "good"} => 201 | e=/id | /updatedAt number | made=/updatedAt
PATCH {D}/entries/{e} {"readAt": {made}, "body": {says 보름달을 봤다}} => 200
POST {D}/entries {"date": "2024-03-01", "place": "강릉"} => 201
POST {D}/entries {"date": "2024-03-02", "mood": "okay"} => 201 | gone=/id
DELETE {D}/entries/{gone} => 204
GET {ws}/containers/{d}/archive/export => 200"#;
    let archive = steps.run(asked).await;
    archive.body
}

/// A diary goes into an archive with its entries and comes out of one as a new diary of
/// the space, beside the one it was taken of. What is asked of one diary is of that diary
/// alone.
#[tokio::test]
async fn a_diary_is_archived_and_comes_back_as_a_new_one() {
    let (th, mut steps) = with_a_diary().await;
    let archive = an_archived_diary(&mut steps).await;
    import(&th.client, steps.named("own"), &archive)
        .await
        .check_ok();
    let listed: Vec<Value> = steps.run("GET {ws}/diaries => 200 | len 2").await.json();
    let copy = listed
        .iter()
        .find(|listed| listed["id"] != steps.named("d"));
    let copy = copy.expect("a new diary beside the first");
    assert_eq!(copy["kind"], "diary", "{copy}");
    steps.name(
        "copy",
        format!("{}/diaries/{}", steps.named("ws"), text_of(copy, "id")),
    );
    let asked = r#"
GET {D}/days?from=2024-01-01&to=2024-12-31 => 200 | /*/date is ["2024-02-29", "2024-03-01"]
  | first=/0/entryId | second=/1/entryId
GET {copy}/days?from=2024-01-01&to=2024-12-31 => 200 | /*/date is ["2024-02-29", "2024-03-01"]
  | without {first} | without {second}
GET {copy}/days/02-29 => 200 | /0 has {"mood": "good", "body": {says 보름달을 봤다}}
GET {D}/days/02-29 => 200 | /*/id is ["{e}"]"#;
    steps.run(asked).await;
    th.teardown().await;
}

/// The files of an archive, each with its lines.
type Files = Vec<(String, Vec<Value>)>;

fn archive_lines(bytes: &[u8]) -> Files {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).expect("an archive");
    let mut files = Vec::new();
    for index in 0..zip.len() {
        let mut file = zip.by_index(index).expect("a file");
        let name = file.name().expect("its name").into_owned();
        let text = std::io::read_to_string(&mut file).expect("its text");
        let lines = text
            .lines()
            .map(|line| serde_json::from_str(line).expect("a line of JSON"));
        files.push((name, lines.collect()));
    }
    files
}

/// The lines as a file has them.
fn lines_of(lines: &[Value]) -> Vec<u8> {
    let lines: Vec<String> = lines.iter().map(Value::to_string).collect();
    let mut text = lines.join("\n");
    text.push('\n');
    text.into_bytes()
}

fn archive_of_lines(files: &Files) -> Vec<u8> {
    let files = files
        .iter()
        .map(|(name, lines)| (name.as_str(), lines_of(lines)));
    zip_of(files)
}

/// An archive of these files.
fn zip_of<'a>(files: impl IntoIterator<Item = (&'a str, Vec<u8>)>) -> Vec<u8> {
    use std::io::Write as _;

    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default();
    let options = options.compression_method(zip::CompressionMethod::Stored);
    for (name, bytes) in files {
        zip.start_file(name, options).expect("a file");
        zip.write_all(&bytes).expect("its bytes");
    }
    zip.finish().expect("the archive").into_inner()
}

/// The archive with one more entry in each of its diaries: a copy of an entry of it
/// under a new identifier, changed by `change`, which is given the entry it copies.
fn spoiled(archive: &[u8], change: &dyn Fn(&mut Value, &Value)) -> Vec<u8> {
    let mut files = archive_lines(archive);
    for (_, lines) in &mut files {
        let Some(entry) = lines.iter().find(|line| line["data"]["type"] == "entry") else {
            continue;
        };
        let mut more = entry.clone();
        more["data"]["id"] = json!(new_id());
        change(&mut more, entry);
        lines.push(more);
    }
    archive_of_lines(&files)
}

/// How many rows the server has of `from`, of every organization: the space is none of the
/// server's own.
async fn stored(th: &TestServer, from: &str) -> i64 {
    let count = format!("SELECT CAST(count(*) AS TEXT) FROM {from}");
    let counted = th.app.store().system().texts_unchecked(&count).await;
    counted.expect("counted")[0].parse().expect("a count")
}

/// No workspace of an organization takes a diary from an archive, and an archive in
/// which a day has two entries, an entry is below another, a diary holds a card or a
/// day is none is taken nowhere: nothing of any of them is stored.
#[tokio::test]
async fn an_archive_puts_a_diary_in_a_space_alone_and_as_a_diary_is() {
    const DIARIES: &str = "containers WHERE kind = 'diary'";

    let (th, mut steps) = with_a_diary().await;
    let archive = an_archived_diary(&mut steps).await;
    let own = steps.named("own").to_owned();
    assert_eq!(stored(&th, DIARIES).await, 1);
    let whole = steps.run("GET {ws}/archive/export => 200").await.body;
    for archive in [&archive, &whole] {
        import(&th.client, ROOT_WORKSPACE_ID, archive)
            .await
            .check_bad_request();
    }
    assert_eq!(
        stored(&th, DIARIES).await,
        1,
        "an organization takes no diary"
    );

    let another_day = |more: &mut Value, date: &str| {
        more["data"]["title"] = json!(date);
        more["data"]["fields"]["date"] = json!(date);
    };
    let twice = spoiled(&archive, &|_, _| {});
    let below = spoiled(&archive, &|more, entry| {
        another_day(more, "2019-01-01");
        more["data"]["parentId"] = entry["data"]["id"].clone();
    });
    let a_card = spoiled(&archive, &|more, _| more["data"]["type"] = json!("card"));
    let no_day = spoiled(&archive, &|more, _| another_day(more, "2019-02-30"));
    let to_come = spoiled(&archive, &|more, _| another_day(more, "9999-12-31"));
    for (what, spoiled) in [
        ("a day twice", twice),
        ("an entry below an entry", below),
        ("a card", a_card),
        ("a day that is none", no_day),
        ("a day yet to come", to_come),
    ] {
        let refused = import(&th.client, &own, &spoiled).await;
        let (status, text) = (refused.status, refused.text());
        assert_eq!(status, StatusCode::BAD_REQUEST, "{what}: {text}");
        assert_eq!(stored(&th, DIARIES).await, 1, "{what}: nothing was stored");
    }
    // One more entry of a day of its own is taken, as the archive itself is.
    let one_more = spoiled(&archive, &|more, _| another_day(more, "2019-01-01"));
    for archive in [&one_more, &archive] {
        import(&th.client, &own, archive).await.check_ok();
    }
    assert_eq!(stored(&th, DIARIES).await, 3);
    th.teardown().await;
}

/// An archive whose diaries the workspace does not take stores nothing, not the board
/// that comes before a diary in it either: no workspace of an organization of people
/// takes a diary, and a space takes no more diaries than it may have.
#[tokio::test]
async fn an_archive_with_diaries_a_workspace_does_not_take_stores_nothing() {
    let (th, mut steps) = with_a_diary().await;
    let client = &th.client;
    let (own, ws) = (steps.named("own").to_owned(), steps.named("ws").to_owned());
    let board =
        r#"POST {ws}/boards {"visibility": "private", "title": "Beside the diaries"} => 201"#;
    steps.run(board).await;
    let one_diary = an_archived_diary(&mut steps).await;
    a_diary(client, &ws).await;
    let whole = steps.run("GET {ws}/archive/export => 200").await;
    // The board first, as an archive may have it: it would be stored before a diary
    // is refused.
    let of_a_diary = |lines: &[Value]| lines.iter().any(|line| line["data"]["kind"] == "diary");
    let mut files = archive_lines(&whole.body);
    files.sort_by_key(|(_, lines)| of_a_diary(lines));
    let diaries = files.iter().filter(|(_, lines)| of_a_diary(lines)).count();
    let all = files
        .iter()
        .filter(|(name, _)| name.ends_with("container.jsonl"))
        .count();
    assert_eq!((all, diaries), (3, 2), "a board and two diaries");
    let whole = archive_of_lines(&files);

    let before = stored(&th, "containers").await;
    import(client, ROOT_WORKSPACE_ID, &whole)
        .await
        .check_bad_request();
    assert_eq!(stored(&th, "containers").await, before, "nor the board");
    // One diary short of full, the space has no room for the two of the archive.
    for _ in 2..DIARIES_PER_SPACE - 1 {
        a_diary(client, &ws).await;
    }
    let before = stored(&th, "containers").await;
    let refused = import(client, &own, &whole).await;
    steps.check(
        "the whole archive",
        &refused,
        "400 | because too_many_diaries",
    );
    assert_eq!(stored(&th, "containers").await, before, "nor the board");
    import(client, &own, &one_diary).await.check_ok();
    steps.run("GET {ws}/diaries => 200 | len {most}").await;
    th.teardown().await;
}

/// An entry is found by what its body says, in the search of its space, as an entry of
/// its diary, which is titled by its day; and the account's deletion counts the diaries
/// of its space. The workspace of the organization the user works in finds nothing of it,
/// and no reference names an entry.
#[tokio::test]
async fn an_entry_is_searched_and_a_diary_is_counted_in_its_space() {
    let (th, mut steps) = with_a_diary().await;
    steps.name("d", last_of(steps.named("D")).to_owned());
    let asked = r#"
POST {D}/entries {"date": "2024-02-29"} => 201 | e=/id | /updatedAt number | made=/updatedAt
PATCH {D}/entries/{e} {"readAt": {made}, "body": {says 보름달을 봤다}} => 200"#;
    steps.run(asked).await;
    let told = th.app.finish_background(std::time::Duration::from_secs(5));
    assert!(told.await, "the background work ends");
    let asked = r#"
GET {ws}/search?q=보름달 => 200 | len 1 | /0 has {"id": "{e}", "kind": "entry", "containerKind": "diary",
  "containerId": "{d}", "title": "2024-02-29"}
GET {ws}/search?q=보름달&kind=entry => 200 | len 1
GET {ws}/search?q=보름달&kind=card => 200 | len 0
GET {ws}/search?q=보름달&kind=page => 200 | len 0
GET {root}/search?q=보름달 => 200 | is []
POST {ws}/references/resolve ["{e}"] => 200 | without 2024-02-29
GET /users/me/deletion => 200"#;
    let deletion: Value = steps.run(asked).await.value();
    let organizations = deletion["organizations"].as_array().expect("a list");
    let space = organizations
        .iter()
        .find(|organization| organization["kind"] == "personal");
    let space = space.expect("the space");
    assert_eq!(
        (&space["diaries"], &space["boards"]),
        (&json!(1), &json!(0)),
        "{deletion}"
    );
    th.teardown().await;
}

/// The number at a name of the steps, and what is added to it.
fn plus(steps: &Steps, name: &str, more: i64) -> i64 {
    steps.named(name).parse::<i64>().expect("a number") + more
}

/// Conditional body writes compare `readAt` against when the entry's body last changed:
/// metadata patches (`mood`, `weather`, `place`) do not cause 409 conflicts, while any
/// body write (patch or collaborative edit) or forged timestamp still returns 409.
#[tokio::test]
async fn metadata_patches_do_not_conflict_with_conditional_body_writes() {
    let (th, mut steps) = with_a_diary().await;
    // Notes advance `updatedAt` without advancing the time of the body, so that what was
    // read before them still writes it, but not what was read before the body changed.
    let asked = r#"
POST {D}/entries {"date": "2024-05-01"} => 201 | e=/id | /updatedAt number | made=/updatedAt
PATCH {D}/entries/{e} {"mood": "good"} => 200
PATCH {D}/entries/{e} {"weather": "맑음"} => 200
PATCH {D}/entries/{e} {"place": "서울"} => 200
GET {D}/entries/{e} => 200 | /updatedAt number | noted=/updatedAt
PATCH {D}/entries/{e} {"readAt": {made}, "body": {says 본문 첫 저장}} => 200 | /updatedAt number | first=/updatedAt
  | has {"mood": "good", "weather": "맑음", "place": "서울"}
PATCH {D}/entries/{e} {"mood": "great"} => 200 | /updatedAt number | noted again=/updatedAt
PATCH {D}/entries/{e} {"readAt": {first}, "body": {says 본문 둘째}} => 200 | /updatedAt number | second=/updatedAt
PATCH {D}/entries/{e} {"readAt": {first}, "body": {says stale}} => 409"#;
    steps.run(asked).await;
    assert!(plus(&steps, "noted", 0) > plus(&steps, "made", 0));
    assert!(plus(&steps, "noted again", 0) > plus(&steps, "first", 0));
    steps.name("to come", plus(&steps, "second", 60_000).to_string());
    steps
        .run(r#"PATCH {D}/entries/{e} {"readAt": {to come}, "body": {says future}} => 409"#)
        .await;

    // Collaborative body edit advances the body timestamp and blocks stale readAt.
    let mut peer = crate::rooms::Peer::connect(&th.client, 201).await;
    peer.joined(steps.named("own"), steps.named("e")).await;
    peer.write_acked("방에서 추가").await;
    steps
        .run(r#"PATCH {D}/entries/{e} {"readAt": {second}, "body": {says overwrite}} => 409"#)
        .await;
    peer.leave().await;
    th.teardown().await;
}

/// `appendBody` enforces `BODY_MAX_BYTES` and `BODY_MAX_NODES` across existing + appended
/// content, and refuses a file that is not there, at `/appendBody` (not `/body`); what is
/// refused changes no notes.
async fn assert_append_body_limits(steps: &mut Steps) {
    steps.name(
        "half the bytes",
        paragraphs(&[&"a".repeat(BODY_MAX_BYTES / 2 + 1024)]).to_string(),
    );
    let rules = vec![json!({"type": "horizontalRule"}); BODY_MAX_NODES / 2];
    steps.name(
        "half the nodes",
        json!({"type": "doc", "content": rules}).to_string(),
    );
    let asked = r#"
POST {D}/entries {"date": "2024-06-02"} => 201 | e=/id
PATCH {D}/entries/{e} {"appendBody": {half the bytes}} => 200
PATCH {D}/entries/{e} {"appendBody": {half the bytes}, "place": "저장되면 안 됨"} => 400 | at /appendBody
GET {D}/entries/{e} => 200 | /place is ""
POST {D}/entries {"date": "2024-06-03"} => 201 | e=/id
PATCH {D}/entries/{e} {"appendBody": {half the nodes}} => 200
PATCH {D}/entries/{e} {"appendBody": {half the nodes}} => 400 | at /appendBody
PATCH {D}/entries/{e} {"appendBody": {"type": "doc",
  "content": [{"type": "image", "attrs": {"fileId": "does-not-exist.png"}}]}} => 400 | at /appendBody"#;
    steps.run(asked).await;
}

/// `appendBody` appends blocks atomically without `readAt`, coordinates with open
/// collaborative rooms, and rejects simultaneous `body` + `appendBody`.
#[tokio::test]
async fn append_body_appends_atomically_coordinates_with_room_and_enforces_limits() {
    let (th, mut steps) = with_a_diary().await;
    let paragraphs = |texts: &[&str]| paragraphs(texts).to_string();
    steps.name("two", paragraphs(&["첫 문단", "둘째 문단"]));
    let four = ["첫 문단", "둘째 문단", "방에서 쓴 줄", "초안 덧붙임"];
    steps.name("four", paragraphs(&four));
    let asked = r#"
POST {D}/entries {"date": "2024-06-01"} => 201 | e=/id
PATCH {D}/entries/{e} {"appendBody": {says 첫 문단}, "weather": "비"} => 200
  | has {"body": {says 첫 문단}, "weather": "비"}
PATCH {D}/entries/{e} {"appendBody": {says 둘째 문단}} => 200 | /body is {two} | /updatedAt number | second=/updatedAt
PATCH {D}/entries/{e} {"appendBody": null, "mood": "okay"} => 200
GET {D}/entries/{e} => 200 | /body is {two}
PATCH {D}/entries/{e} {"readAt": {second}, "body": {says a}, "appendBody": {says b}} => 400 | at /appendBody"#;
    steps.run(asked).await;
    // Open collaborative room: pending edits flush first, then appendBody adds after them
    // and resets the room to the combined document.
    let mut peer = crate::rooms::Peer::connect(&th.client, 202).await;
    peer.joined(steps.named("own"), steps.named("e")).await;
    peer.write_acked("방에서 쓴 줄").await;
    steps
        .run(r#"PATCH {D}/entries/{e} {"appendBody": {says 초안 덧붙임}} => 200 | /body is {four}"#)
        .await;
    peer.leave().await;
    assert_append_body_limits(&mut steps).await;
    th.teardown().await;
}

/// Deleting a completely empty entry (no body, no mood, no weather, no place) purges it
/// directly without leaving a shell in the diary trash, while entries carrying any body
/// or metadata still move to the trash and restore cleanly.
#[tokio::test]
async fn deleting_an_empty_entry_purges_it_while_non_empty_entries_go_to_trash() {
    let (th, mut steps) = with_a_diary().await;
    // A new entry, and one written and then cleared, whose versions go with it.
    let asked = r#"
POST {D}/entries {"date": "2024-07-01"} => 201 | e=/id
DELETE {D}/entries/{e} => 204
GET {D}/trash/entries => 200 | is []
POST {D}/entries/{e}/restore {} => 404
POST {D}/entries {"date": "2024-07-02"} => 201 | e=/id | /updatedAt number | made=/updatedAt
PATCH {D}/entries/{e} {"readAt": {made}, "body": {says 지울 글}} => 200 | /updatedAt number | read=/updatedAt
PATCH {D}/entries/{e} {"readAt": {read}, "body": null} => 200
DELETE {D}/entries/{e} => 204
GET {D}/trash/entries => 200 | is []"#;
    steps.run(asked).await;
    let versions = format!("body_versions WHERE block_id = '{}'", steps.named("e"));
    assert_eq!(stored(&th, &versions).await, 0, "no body versions are left");
    // Entries with only a mood, a weather, a place or a body.
    for (day, note, body) in [
        ("2024-07-03", r#", "mood": "good""#, "null"),
        ("2024-07-04", r#", "weather": "맑음""#, "null"),
        ("2024-07-05", r#", "place": "부산""#, "null"),
        ("2024-07-06", "", "{says 남겨야 할 본문}"),
    ] {
        steps
            .run(&format!(
                r#"POST {{D}}/entries {{"date": "{day}"{note}}} => 201 | e=/id | /updatedAt number | made=/updatedAt"#
            ))
            .await;
        if body != "null" {
            steps
                .run(&format!(
                    r#"PATCH {{D}}/entries/{{e}} {{"readAt": {{made}}, "body": {body}}} => 200"#
                ))
                .await;
        }
        let asked = r#"
DELETE {D}/entries/{e} => 204
GET {D}/trash/entries => 200 | /*/id is ["{e}"]
POST {D}/entries/{e}/restore {} => 200"#;
        steps.run(asked).await;
    }
    th.teardown().await;
}

/// An archive of two diaries, `d1` with an image in the body of its entry, and `d2` with
/// these entries and a file.
fn two_diaries(own_ws: &str, entries: &[Value], file: Option<(&str, &[u8])>) -> Vec<u8> {
    let diary = |id: &str| {
        json!({"type": "container", "data": {
            "id": id, "workspaceId": own_ws, "visibility": "private", "kind": "diary",
            "title": id, "createdAt": 1, "updatedAt": 1,
        }})
    };
    let mut first = diary("d1");
    first["data"]["fileNames"] = json!({"photo1.png": "photo1.png"});
    let pictured = json!({"type": "block", "data": {
        "id": "e1", "containerId": "d1", "parentId": "", "type": "entry", "title": "2024-08-01",
        "fields": {"date": "2024-08-01", "mood": "good"},
        "body": {"type": "doc", "content": [{"type": "image", "attrs": {"fileId": "photo1.png"}}]},
        "createdAt": 1, "updatedAt": 1,
    }});
    let second: Vec<Value> = [diary("d2")]
        .into_iter()
        .chain(entries.iter().cloned())
        .collect();
    let mut files = vec![
        ("version.json", br#"{"version":0,"date":1}"#.to_vec()),
        ("d1/container.jsonl", lines_of(&[first, pictured])),
        ("d1/photo1.png", b"png-bytes-1".to_vec()),
        ("d2/container.jsonl", lines_of(&second)),
    ];
    files.extend(file.map(|(name, bytes)| (name, bytes.to_vec())));
    zip_of(files)
}

/// What a server stores of diaries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct Stored {
    diaries: i64,
    days: i64,
    files: i64,
    loose_objects: i64,
    stages: usize,
    objects: usize,
}

impl Stored {
    async fn of(th: &TestServer) -> Self {
        use futures_util::TryStreamExt as _;

        let staged = std::fs::read_dir(th.app.config().tmp_dir()).map_or(0, |read| {
            let names = read.filter_map(Result::ok).map(|entry| entry.file_name());
            names
                .filter(|name| name.to_string_lossy().starts_with("import-stage-"))
                .count()
        });
        let objects = th.app.files().list().try_collect::<Vec<_>>().await;
        Self {
            diaries: stored(th, "containers WHERE kind = 'diary'").await,
            days: stored(th, "diary_days").await,
            files: stored(th, "files").await,
            loose_objects: stored(th, "loose_objects").await,
            stages: staged,
            objects: objects.expect("list files").len(),
        }
    }
}

/// The store refuses, at the commit, two diaries and a file: for the day of an entry that
/// is there twice, on the day `twice`, or else for the number of diaries. What is stored is as
/// before.
async fn assert_commit_time_diary_rollback(
    th: &TestServer,
    own: &fvoci_model::UserWorkspace,
    twice: Option<&str>,
) {
    let before = Stored::of(th).await;
    let diary = || Container {
        id: new_id(),
        workspace_id: own.id.clone(),
        visibility: ContainerVisibility::Private,
        kind: ContainerKind::Diary,
        ..Container::default()
    };
    let entry = |diary: &Container, date: &str| Block {
        id: new_id(),
        container_id: diary.id.clone(),
        block_type: BlockType::Entry,
        title: date.to_owned(),
        fields: serde_json::from_value(json!({"date": date})).expect("an object"),
        ..Block::default()
    };
    let (first, second) = (diary(), diary());
    let files = [fvoci_model::FileRecord {
        id: new_id(),
        name: "photo1.png".to_owned(),
        stored_name: "stored-photo1.png".to_owned(),
        extension: ".png".to_owned(),
        size: 12,
        container_id: first.id.clone(),
        path: format!("{}/{}/stored-photo1.png", own.org_id, first.id),
        created_at: 1,
        ..fvoci_model::FileRecord::default()
    }];
    let mut blocks = vec![entry(&first, "2024-08-05")];
    if let Some(day) = twice {
        blocks.extend([entry(&second, day), entry(&second, day)]);
    }
    let mut both = ContainersAndBlocks {
        containers: vec![first, second],
        blocks,
    };
    let store = th.app.store().for_org(&own.org_id).expect("own store");
    let new = NewContainers::whole(&mut both).recording(&files);
    let refused = store.create_containers(new, &th.client.me().await.id).await;
    let refused = refused.expect_err("the commit fails").to_string();
    assert!(
        twice.is_some() || refused.contains("20"),
        "too many diaries: {refused}"
    );
    assert_eq!(Stored::of(th).await, before, "nothing is left of either");
}

/// Multi-diary archive import failure (second diary violating limits, duplicate/future
/// date, post-staging storage write failure, or DB commit-time failure) rolls back the
/// first diary, all blocks, `diary_days`, `files`, staged `FileBackend` objects,
/// `loose_objects`, and temporary staging directories.
#[tokio::test]
async fn multi_diary_archive_failure_rolls_back_all_diaries_and_staged_files() {
    let (th, ws) = in_a_space().await;
    let client = &th.client;
    let (_, own) = crate::own_space::workspaces_and_own(client).await;
    let on = |id: &str, date: &str| {
        json!({"type": "block", "data": {
            "id": id, "boardId": "d2", "parentId": "", "type": "entry", "title": date,
            "fields": {"date": date}, "createdAt": 1, "updatedAt": 1,
        }})
    };
    let entry = [on("e2ok", "2024-08-02")];

    // The second diary has a day twice, one to come, or a file whose bytes are not those
    // of its checksum.
    let before = Stored::of(&th).await;
    assert_eq!(before, Stored::default());
    let twice = [on("e2a", "2024-08-02"), on("e2b", "2024-08-02")];
    let payload = b"payload-corrupt-me";
    let mut corrupt = two_diaries(&own.id, &entry, Some(("d2/d2file.png", payload)));
    let at = corrupt
        .windows(payload.len())
        .position(|bytes| bytes == payload);
    corrupt[at.expect("the payload")] = b'X';
    for (what, archive) in [
        ("duplicate date", two_diaries(&own.id, &twice, None)),
        (
            "future date",
            two_diaries(&own.id, &[on("e2f", "9999-12-31")], None),
        ),
        ("corrupt zip", corrupt),
    ] {
        import(client, &own.id, &archive).await.check_bad_request();
        assert_eq!(Stored::of(&th).await, before, "{what}");
    }

    // The storage fails at the second file: the first diary's object, the rows and the
    // staging directory are gone. The one loose object is the unsettled mark of the write
    // that failed, which a sweep after the write settle window removes too.
    let faults = th.app.files().faults().expect("test storage faults");
    faults.fail_after(fvoci_server::storage::FaultyOp::Write, 1, 1);
    let two_files = two_diaries(&own.id, &entry, Some(("d2/photo2.png", b"png-bytes-2")));
    let failed = import(client, &own.id, &two_files).await;
    failed.check_status(StatusCode::INTERNAL_SERVER_ERROR);
    let unsettled = Stored {
        loose_objects: 1,
        ..before
    };
    assert_eq!(Stored::of(&th).await, unsettled);
    let settled = 2 * fvoci_server::app::WRITING_GRACE_MILLIS;
    crate::loose_objects::remove_doomed(&th, fvoci_server::auth::now_millis() + settled).await;
    assert_eq!(Stored::of(&th).await, before, "after the sweep");

    // Commit-time DB rollback after containers, files, and diary_days are inserted.
    for _ in 0..DIARIES_PER_SPACE - 2 {
        a_diary(client, &ws).await;
    }
    assert_commit_time_diary_rollback(&th, &own, Some("2024-08-06")).await;

    // One short of full: the import is refused with the limit, and what the store is given
    // past that check is rolled back at the commit.
    a_diary(client, &ws).await;
    let at_19 = Stored::of(&th).await;
    let full = import(client, &own.id, &two_diaries(&own.id, &entry, None)).await;
    Steps::of(&th).check("full", &full, "400 | because too_many_diaries");
    assert_eq!(Stored::of(&th).await, at_19, "limit refusal");
    assert_commit_time_diary_rollback(&th, &own, None).await;
    th.teardown().await;
}
