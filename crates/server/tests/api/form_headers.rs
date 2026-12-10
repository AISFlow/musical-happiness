//! The bound on a form's header sections, on every operation that takes a multipart
//! form: a part's header section that never ends, or a preamble, is refused with 400
//! once it passes 16 KiB, rather than searched for its end for as long as it is sent,
//! and a boundary longer than 70 bytes is refused with 400 before the body is read.

use std::time::{Duration, Instant};

use futures_util::stream;
use reqwest::{Body, Method, StatusCode};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;

use crate::common::{ApiResponse, Client, Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer};
use crate::trips::create_trip;
use crate::websocket::read_contract;

/// The boundary of the forms that are sent.
const BOUNDARY: &str = "X-FORM-BOUNDARY";

/// How much of a header section that never ends is sent: well past the bound, and under
/// what is read of a refused request before the answer (16 MiB).
const UNENDING: usize = 8 * 1024 * 1024;

/// How long the answer may take: the bound refuses after 16 KiB, then reads the rest.
const IN_TIME: Duration = Duration::from_secs(5);

/// Every operation of the contract that takes a multipart form: its id, method and path
/// under the API's prefix.
fn form_operations() -> Vec<(String, Method, String)> {
    let contract = read_contract("openapi.json");
    let mut operations = Vec::new();
    for (path, item) in contract["paths"].as_object().expect("paths") {
        for (method, operation) in item.as_object().expect("an item of paths") {
            if operation["requestBody"]["content"]
                .get("multipart/form-data")
                .is_some()
            {
                let method =
                    Method::from_bytes(method.to_uppercase().as_bytes()).expect("a method");
                let id = operation["operationId"].as_str().expect("an id").to_owned();
                let path = path.strip_prefix("/api/v1").expect("a path of the API");
                operations.push((id, method, path.to_owned()));
            }
        }
    }
    operations
}

/// What the paths of the operations name: a board, a wiki and a trip of the first user;
/// a cover is put on the board.
struct Scene {
    board: String,
    wiki: String,
    trip: String,
}

impl Scene {
    async fn new(th: &TestServer) -> Self {
        let board = th
            .create_board(TEST_WORKSPACE_ID, fvoci_model::ContainerVisibility::Open)
            .await;
        let wiki: Value = th
            .client
            .post(
                &format!("{TEST_WS}/wikis"),
                &json!({"visibility": "open", "title": "Forms"}),
            )
            .await
            .created_json();
        let trip = create_trip(&th.client, TEST_WS, "Forms", "open").await;
        Self {
            board: board.id,
            wiki: wiki["id"].as_str().expect("an id").to_owned(),
            trip: trip.id,
        }
    }

    /// `path` with its parameters filled in.
    fn fill(&self, path: &str) -> String {
        let filled = path
            .replace("{workspaceId}", TEST_WORKSPACE_ID)
            .replace("{containerId}", &self.board)
            .replace("{boardId}", &self.board)
            .replace("{wikiId}", &self.wiki)
            .replace("{tripId}", &self.trip)
            .replace("{targetKind}", "container")
            .replace("{targetId}", &self.board);
        assert!(
            !filled.contains('{'),
            "a parameter of {path} the test does not fill: name what it is"
        );
        filled
    }
}

/// Sends `head` and then `filler` in 1 KiB chunks up to [`UNENDING`] bytes, as a chunked
/// body; answers with the answer and how long it took.
async fn send_unending(
    client: &Client,
    method: Method,
    path: &str,
    head: &str,
    filler: &str,
) -> (ApiResponse, Duration) {
    let chunk = filler.repeat(1024 / filler.len());
    let chunks = std::iter::once(head.to_owned())
        .chain(std::iter::repeat_n(chunk, UNENDING / 1024))
        .map(Ok::<_, std::io::Error>);
    let request = client
        .request(method, path)
        .header(
            "Content-Type",
            format!("multipart/form-data; boundary={BOUNDARY}"),
        )
        .body(Body::wrap_stream(stream::iter(chunks)));
    let sent = Instant::now();
    let response = Client::send(request).await;
    (response, sent.elapsed())
}

/// The head of a form whose first part's header section never ends.
fn unending_header() -> String {
    format!(
        "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a.xlsx\"\r\nX-Pad: "
    )
}

/// Every operation that takes a form refuses a part header that never ends with 400,
/// and in time: the parser behind them would search it for its end once for each chunk.
#[tokio::test]
async fn every_form_operation_refuses_a_part_header_that_never_ends() {
    let th = Setup::native().start().await.init_basic().await;
    let scene = Scene::new(&th).await;
    let operations = form_operations();
    assert!(
        operations.len() >= 8,
        "the operations that take a form: {operations:?}"
    );
    for (id, method, path) in operations {
        let path = scene.fill(&path);
        let (response, took) = send_unending(
            &th.client,
            method.clone(),
            &path,
            &unending_header(),
            "\r\nx",
        )
        .await;
        assert_eq!(
            response.status,
            StatusCode::BAD_REQUEST,
            "{id}: {}",
            response.text()
        );
        assert!(took < IN_TIME, "{id} answered after {took:?}");
        let (response, took) =
            send_unending(&th.client, method, &path, "", &format!("x-{BOUNDARY}")).await;
        assert_eq!(
            response.status,
            StatusCode::BAD_REQUEST,
            "{id}, a preamble: {}",
            response.text()
        );
        assert!(took < IN_TIME, "{id}, a preamble, answered after {took:?}");
    }
    th.teardown().await;
}

/// A file with ordinary headers is stored byte for byte through the bound.
#[tokio::test]
async fn a_file_passes_the_bound_byte_for_byte() {
    let th = Setup::native().start().await.init_basic().await;
    let board = th
        .create_board(TEST_WORKSPACE_ID, fvoci_model::ContainerVisibility::Open)
        .await;
    let bytes: Vec<u8> = (0..3 * 1024 * 1024 + 7)
        .map(|at: u32| u8::try_from(at % 251).expect("under 251"))
        .collect();
    let part = reqwest::multipart::Part::bytes(bytes.clone())
        .file_name("데이터 파일.bin")
        .mime_str("application/octet-stream")
        .expect("a type");
    let form = reqwest::multipart::Form::new()
        .text("note", "before the file")
        .part("file", part);
    let response = Client::send(
        th.client
            .request(
                Method::POST,
                &format!("{TEST_WS}/containers/{}/files", board.id),
            )
            .multipart(form),
    )
    .await;
    let stored: Value = response.created_json();
    let file_id = stored["fileId"].as_str().expect("a file id");
    let read = th
        .client
        .get(&format!(
            "{TEST_WS}/containers/{}/files/{file_id}",
            board.id
        ))
        .await;
    read.check_status(StatusCode::OK);
    assert!(read.body == bytes, "the file is stored byte for byte");
    th.teardown().await;
}

/// Sends `uploadFile` a form of `notes` text fields and the file, and answers with the
/// answer.
async fn upload_with_notes(th: &TestServer, board: &str, notes: usize) -> ApiResponse {
    let mut form = reqwest::multipart::Form::new();
    for at in 0..notes {
        form = form.text(format!("note{at}"), "x");
    }
    form = form.part(
        "file",
        reqwest::multipart::Part::bytes(b"x".to_vec()).file_name("a.txt"),
    );
    Client::send(
        th.client
            .request(Method::POST, &format!("{TEST_WS}/containers/{board}/files"))
            .multipart(form),
    )
    .await
}

/// `uploadFile` reads no more than eight fields, as the other forms: seven notes and the
/// file are stored, eight notes and the file are refused.
#[tokio::test]
async fn an_upload_with_a_ninth_field_is_refused() {
    let th = Setup::native().start().await.init_basic().await;
    let board = th
        .create_board(TEST_WORKSPACE_ID, fvoci_model::ContainerVisibility::Open)
        .await;
    upload_with_notes(&th, &board.id, 7)
        .await
        .check_status(StatusCode::CREATED);
    let response = upload_with_notes(&th, &board.id, 8).await;
    response.check_status(StatusCode::BAD_REQUEST);
    assert!(response.text().contains("too many"), "{}", response.text());
    th.teardown().await;
}

/// The first line of what the server answers a request of `token`'s to `path` that sends
/// only its head: a form of `length` bytes with `boundary`, whose body it sends once the
/// server asks for it (`Expect: 100-continue`).
pub(crate) async fn first_answer_to_a_waiting_form(
    th: &TestServer,
    method: &Method,
    path: &str,
    boundary: &str,
    length: usize,
) -> String {
    let address = th.base_url.trim_start_matches("http://");
    let (host, base) = match address.split_once('/') {
        Some((host, base)) => (host, format!("/{base}")),
        None => (address, String::new()),
    };
    let mut socket = TcpStream::connect(host).await.expect("the server is there");
    let head = format!(
        "{method} {base}/api/v1{path} HTTP/1.1\r\nHost: {host}\r\n\
         Authorization: Bearer {}\r\n\
         Content-Type: multipart/form-data; boundary={boundary}\r\n\
         Content-Length: {length}\r\nExpect: 100-continue\r\n\r\n",
        th.client.token
    );
    socket
        .write_all(head.as_bytes())
        .await
        .expect("the head is sent");
    let mut answer = Vec::new();
    let mut buffer = [0u8; 1024];
    while !answer.windows(2).any(|pair| pair == b"\r\n") {
        let read = tokio::time::timeout(IN_TIME, socket.read(&mut buffer))
            .await
            .expect("the server answers in time")
            .expect("the answer is read");
        assert!(read > 0, "the server closed without an answer");
        answer.extend_from_slice(&buffer[..read]);
    }
    let text = String::from_utf8_lossy(&answer);
    text.lines().next().unwrap_or_default().to_owned()
}

/// Every operation that takes a form refuses a boundary longer than 70 bytes with 400
/// before it asks for the body, as a form behind the bound is: a route that reads a form
/// without the bound asks for the body (`100 Continue`) and searches it with a boundary
/// of any length.
#[tokio::test]
async fn every_form_operation_refuses_a_boundary_over_70_bytes_unread() {
    let th = Setup::native().start().await.init_basic().await;
    let scene = Scene::new(&th).await;
    let operations = form_operations();
    assert!(
        operations.len() >= 8,
        "the operations that take a form: {operations:?}"
    );
    let boundary = "b".repeat(71);
    for (id, method, path) in operations {
        let path = scene.fill(&path);
        let first = first_answer_to_a_waiting_form(&th, &method, &path, &boundary, 512).await;
        assert!(first.starts_with("HTTP/1.1 400"), "{id}: {first}");
    }
    th.teardown().await;
}

/// A boundary of 70 bytes is a boundary: a file sent with one is stored.
#[tokio::test]
async fn a_boundary_of_70_bytes_is_read() {
    let th = Setup::native().start().await.init_basic().await;
    let board = th
        .create_board(TEST_WORKSPACE_ID, fvoci_model::ContainerVisibility::Open)
        .await;
    let boundary = "b".repeat(70);
    let form = format!(
        "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a.txt\"\r\n\
         Content-Type: text/plain\r\n\r\nseventy\r\n--{boundary}--\r\n"
    );
    let response = Client::send(
        th.client
            .request(
                Method::POST,
                &format!("{TEST_WS}/containers/{}/files", board.id),
            )
            .header(
                "Content-Type",
                format!("multipart/form-data; boundary={boundary}"),
            )
            .body(form),
    )
    .await;
    response.check_status(StatusCode::CREATED);
    th.teardown().await;
}
