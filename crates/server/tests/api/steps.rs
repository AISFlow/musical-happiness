//! What is asked of the server and what it answers, as text, a step to a line:
//!
//! ```text
//! [who[, who]…:] METHOD path [body] => status [| check]…
//! ```
//!
//! Who asks is the server's first user where a step names nobody. `{name}` stands for
//! what was named before ([`Steps::name`], or a check of a step before), `{password}` for
//! the password of the tests' accounts, and `{says some words}` for the body of a document
//! of one paragraph. A name in a path has no blank. An indented line goes on with the step
//! before it, and one that starts with `#` is a comment. The checks:
//!
//! - `name=/pointer`: the value there is named `name` for the steps that follow, and the
//!   whole answer by `name=/`;
//! - `is JSON` and `/pointer is JSON`: the whole answer, or the value there, which is
//!   null where the answer has nothing. `*` in a pointer is each of a list: `/*/id` are
//!   the identifiers of a list;
//! - `/pointer not JSON`: the value there is another one, and there is one;
//! - `/pointer number`: there is a whole number, as a time is;
//! - `has {…}` and `/pointer has {…}`: it has these members, whatever else it has;
//! - `/pointer >= /other` and `/pointer >= 5`: a number, and one that is not above it;
//! - `lacks name` and `/pointer lacks name`: it has no member of that name;
//! - `/pointer some {…}` and `/pointer no {…}`: one in the list there has these members, or
//!   none has them; `/pointer holds JSON`: the value is one of the list there;
//! - `len 3` and `/pointer len 3`: a list of so many;
//! - `at /pointer`: the one place the refusal names; `because reason`: its reason;
//!   `refuses /title too_long, /icon invalid`: all it refuses, in this order;
//! - `with text` and `without text`: whether the text of the answer has these words, and
//!   after a pointer whether what is there has them.
//!
//! The method `TOOL` calls a tool of the MCP server, whose name is where a path is: its
//! answer is what the tool says, with 200, or the problem it refuses the call with, with
//! the status of the problem. `MISCALL` is a call that is none of the tool: its answer is
//! the error of the protocol, with 200.
//!
//! What a step stands for is never printed: a check that fails shows the step as it is
//! written here, and the answer.

use std::collections::BTreeMap;

use reqwest::StatusCode;
use reqwest::header::HeaderMap;
use serde_json::{Value, json};

use crate::common::{
    ApiResponse, Client, PASSWORD, ROOT_WS, TEST_WORKSPACE_ID, TEST_WS, TestServer, UNKNOWN_ID,
};
use crate::mcp::{call, request, send};

/// Who asks, and what the steps have named so far.
#[derive(Clone)]
pub(crate) struct Steps {
    clients: BTreeMap<String, Client>,
    /// The header that who asks sends with every step, its name and its value.
    headers: BTreeMap<String, (&'static str, &'static str)>,
    names: BTreeMap<String, String>,
}

/// The first user of the server, whom a step that names nobody is asked by.
const FIRST: &str = "";

/// The method of a step that calls a tool of the MCP server.
const TOOL: &str = "TOOL";

/// The method of a step whose call the protocol refuses, before it is one of a tool.
const MISCALL: &str = "MISCALL";

impl Steps {
    /// The people of a server: its first user, `member`, who is the second, and
    /// `nobody`, who has no session. `ws` and `root` are the paths of the two
    /// workspaces, `workspace` the identifier of the first, and `unknown` one of nothing.
    pub(crate) fn of(ts: &TestServer) -> Self {
        let mut steps = Self::asked_by(&ts.client);
        steps
            .person("member", &ts.client2)
            .person("nobody", &ts.anonymous());
        steps
    }

    /// The steps that `client` asks where they name nobody.
    pub(crate) fn asked_by(client: &Client) -> Self {
        let named = [
            ("ws", TEST_WS),
            ("workspace", TEST_WORKSPACE_ID),
            ("root", ROOT_WS),
            ("unknown", UNKNOWN_ID),
        ];
        let named = named.map(|(name, value)| (name.to_owned(), value.to_owned()));
        Self {
            clients: BTreeMap::from([(FIRST.to_owned(), client.clone())]),
            headers: BTreeMap::new(),
            names: BTreeMap::from(named),
        }
    }

    /// Lets `client` ask under `who`.
    pub(crate) fn person(&mut self, who: &str, client: &Client) -> &mut Self {
        self.clients.insert(who.to_owned(), client.clone());
        self
    }

    /// Lets `client` ask under `who` with a header.
    pub(crate) fn person_with(
        &mut self,
        who: &str,
        client: &Client,
        header: (&'static str, &'static str),
    ) -> &mut Self {
        self.headers.insert(who.to_owned(), header);
        self.person(who, client)
    }

    /// Makes a new account, which asks as `who` and whose identifier has that name.
    pub(crate) async fn new_person(&mut self, ts: &TestServer, who: &str) {
        let client = ts.add_user(who).await;
        self.person(who, &client).identify(who).await;
    }

    /// As [`Self::new_person`], who is a guest of the workspace of the tests.
    pub(crate) async fn new_guest(&mut self, ts: &TestServer, who: &str) {
        self.new_person(ts, who).await;
        let guest = format!(
            "UPDATE workspace_members SET role = 'guest' WHERE user_id = '{}' \
             AND workspace_id = '{TEST_WORKSPACE_ID}'",
            self.named(who)
        );
        let set = ts.app.store().execute_unchecked(&guest).await;
        assert_eq!(set.expect("the role is set"), 1, "one guest");
    }

    /// Names the identifier of the account of `who` as they are named.
    pub(crate) async fn identify(&mut self, who: &str) {
        let id = self.client(who).me().await.id;
        self.name(who, id);
    }

    /// Lets `who` give their password once more, which their session is renewed for.
    pub(crate) async fn confirm_password(&mut self, ts: &TestServer, who: &str) {
        let answer = r#"POST /users/me/password/confirm {"password": "{password}"}"#;
        let answer = self.ask_as(who, answer).await;
        answer.check_no_content();
        self.goes_on(ts, who, &answer);
    }

    /// Lets `who` ask from now on with the session of an answer.
    #[track_caller]
    pub(crate) fn goes_on(&mut self, ts: &TestServer, who: &str, answer: &ApiResponse) {
        let session = answer.session_cookie().expect("a session");
        self.person(who, &ts.client_with_token(&session));
    }

    pub(crate) fn name(&mut self, name: &str, value: impl Into<String>) {
        self.names.insert(name.to_owned(), value.into());
    }

    /// What `name` stands for.
    #[track_caller]
    pub(crate) fn named(&self, name: &str) -> &str {
        let named = self.names.get(name);
        named.unwrap_or_else(|| panic!("nothing is named {name:?}"))
    }

    #[track_caller]
    pub(crate) fn client(&self, who: &str) -> &Client {
        let client = self.clients.get(who);
        client.unwrap_or_else(|| panic!("nobody is {who:?}"))
    }

    /// The text with what its `{…}` stand for. A brace before anything but a name is one
    /// of JSON.
    #[track_caller]
    pub(crate) fn filled(&self, text: &str) -> String {
        let mut filled = String::new();
        let mut rest = text;
        while let Some(at) = rest.find('{') {
            filled.push_str(&rest[..at]);
            rest = &rest[at..];
            let inside = rest.find('}').map(|end| &rest[1..end]);
            let name = inside.filter(|inside| inside.starts_with(char::is_alphabetic));
            let Some(name) = name else {
                filled.push('{');
                rest = &rest[1..];
                continue;
            };
            if let Some(words) = name.strip_prefix("says ") {
                filled.push_str(&says(words).to_string());
            } else if name == "password" {
                filled.push_str("{password}");
            } else {
                filled.push_str(self.named(name));
            }
            rest = &rest[name.len() + 2..];
        }
        filled.push_str(rest);
        filled
    }

    /// The JSON of the text with what its `{…}` stand for.
    #[track_caller]
    pub(crate) fn json(&self, text: &str) -> Value {
        let filled = serde_json::from_str(&self.filled(text));
        filled.unwrap_or_else(|error| panic!("{error} in {text}"))
    }

    /// What is answered to a step without its `=>`.
    pub(crate) async fn ask(&self, step: &str) -> ApiResponse {
        let (who, call) = asked_by(step);
        self.ask_as(who, call).await
    }

    async fn ask_as(&self, who: &str, call: &str) -> ApiResponse {
        let mut words = call.splitn(3, ' ');
        let method = words.next().unwrap_or_default();
        let path = self.filled(words.next().unwrap_or_default());
        if method == TOOL || method == MISCALL {
            let arguments = self.json(words.next().unwrap_or_default());
            let (status, body) = if method == TOOL {
                self.call_tool(who, &path, &arguments).await
            } else {
                self.miscall_tool(who, &path, &arguments).await
            };
            return ApiResponse {
                path,
                status,
                headers: HeaderMap::new(),
                body: body.into_bytes(),
            };
        }
        let method = method.parse();
        let mut request = self.client(who).request(method.expect("a method"), &path);
        if let Some((name, value)) = self.headers.get(who) {
            request = request.header(*name, *value);
        }
        if let Some(body) = words.next() {
            let body = self.filled(body).replace("{password}", PASSWORD);
            let json: Option<Value> = serde_json::from_str(&body).ok();
            request = request.json(&json.unwrap_or_else(|| panic!("no JSON in {call}")));
        }
        Client::send(request).await
    }

    async fn call_tool(&self, who: &str, tool: &str, arguments: &Value) -> (StatusCode, String) {
        let result = call(self.client(who), tool, arguments).await;
        let said = result["content"][0]["text"].as_str().expect("a text");
        if result["isError"] == json!(false) {
            return (StatusCode::OK, said.to_owned());
        }
        let problem: Value = serde_json::from_str(said).expect("the text is JSON");
        let status = problem["status"].as_u64().map(u16::try_from);
        let status = status.expect("a status").expect("one of HTTP");
        assert!(status >= 400, "{tool} is refused: {result}");
        let status = StatusCode::from_u16(status).expect("a status of HTTP");
        (status, said.to_owned())
    }

    async fn miscall_tool(&self, who: &str, tool: &str, arguments: &Value) -> (StatusCode, String) {
        let params = json!({"name": tool, "arguments": arguments});
        let answer = send(self.client(who), &request("tools/call", &params)).await;
        let error = answer.value()["error"].clone();
        assert!(error.is_object(), "{tool}: no error: {}", answer.text());
        (answer.status, error.to_string())
    }

    /// Asks each step in its turn, and returns the last answer.
    pub(crate) async fn run(&mut self, steps: &str) -> ApiResponse {
        let mut lines: Vec<String> = Vec::new();
        for line in steps.lines().filter(|line| !line.trim().is_empty()) {
            match lines.last_mut() {
                Some(step) if line.starts_with(' ') => {
                    step.push(' ');
                    step.push_str(line.trim());
                }
                _ => lines.push(line.to_owned()),
            }
        }
        let mut last = None;
        for step in lines.iter().filter(|step| !step.starts_with('#')) {
            let told = step.split_once(" => ");
            let (asked, told) = told.unwrap_or_else(|| panic!("no `=>` in {step}"));
            let (who, call) = asked_by(asked);
            for who in who.split(", ") {
                let answer = self.ask_as(who, call).await;
                self.check(&format!("{who}: {step}"), &answer, told);
                last = Some(answer);
            }
        }
        last.expect("a step")
    }

    /// Runs the steps for each of `values`, which `name` stands for.
    pub(crate) async fn each(&mut self, name: &str, values: &[&str], steps: &str) {
        for value in values {
            self.name(name, *value);
            self.run(steps).await;
        }
    }

    /// Holds `answer` to what a step says after its `=>`.
    #[track_caller]
    pub(crate) fn check(&mut self, step: &str, answer: &ApiResponse, told: &str) {
        let mut checks = told.split(" | ");
        let status = checks.next().unwrap_or_default().trim();
        let is = answer.status.as_str();
        assert_eq!(is, status, "{step}: {}", answer.text());
        if answer.status == StatusCode::NO_CONTENT {
            answer.check_no_content();
        } else if answer.path.starts_with('/') {
            // What a tool answers has no path, nor the headers of a problem.
            answer.check_status(answer.status);
        }
        for check in checks {
            self.hold(step, answer, check.trim());
        }
    }

    #[track_caller]
    fn hold(&mut self, step: &str, answer: &ApiResponse, check: &str) {
        let (place, check) = match check.split_once(' ') {
            Some((place, check)) if place.starts_with('/') => (place, check),
            _ => ("", check),
        };
        let place = self.filled(place);
        let place = place.as_str();
        let (word, rest) = check.split_once(' ').unwrap_or((check, ""));
        let there = || value_at(&answer.value(), place);
        let list = || there().as_array().cloned().unwrap_or_default();
        let text = || match there() {
            Value::String(text) => text,
            Value::Null => panic!("{step}: nothing is at {place}: {}", answer.text()),
            other => other.to_string(),
        };
        // The whole of an answer need not be JSON.
        let has_text = |words: String| match place {
            "" => answer.text().contains(&words),
            _ => text().contains(&words),
        };
        let holds = match word {
            "is" => is_there(&answer.value(), place) && there() == self.json(rest),
            "not" => !there().is_null() && there() != self.json(rest),
            "number" => there().is_i64(),
            "lacks" => there().is_object() && there().get(rest).is_none(),
            ">=" => {
                let least = if rest.starts_with('/') {
                    value_at(&answer.value(), rest)
                } else {
                    self.json(rest)
                };
                least.is_i64() && there().as_i64() >= least.as_i64()
            }
            "has" => has(&there(), &self.json(rest)),
            "some" => list().iter().any(|one| has(one, &self.json(rest))),
            "no" => there().is_array() && !list().iter().any(|one| has(one, &self.json(rest))),
            "holds" => list().contains(&self.json(rest)),
            "len" => there().is_array() && list().len().to_string() == self.filled(rest),
            "at" => answer.refused_at() == rest,
            "refuses" => refusals(answer) == self.filled(rest),
            "because" => answer.error_reason() == rest,
            "with" => has_text(self.filled(rest)),
            "without" => !has_text(self.filled(rest)),
            _ => {
                let named = check.split_once("=/");
                let (name, place) = named.unwrap_or_else(|| panic!("{step}: what is {check:?}?"));
                let place = if place.is_empty() {
                    place
                } else {
                    &check[name.len() + 1..]
                };
                let value = value_at(&answer.value(), place);
                let text = value.as_str().map(str::to_owned);
                self.name(name, text.unwrap_or_else(|| value.to_string()));
                !value.is_null()
            }
        };
        assert!(holds, "{step}: {place} {check}: {}", answer.text());
    }
}

/// Whether `value` has the members of `wanted`, each as it is there.
#[track_caller]
fn has(value: &Value, wanted: &Value) -> bool {
    let mut wanted = wanted.as_object().expect("members").iter();
    value.is_object()
        && wanted.all(|(member, wanted)| value.get(member).unwrap_or(&Value::Null) == wanted)
}

/// Whether there is what a pointer names a member of: a null of nothing is no null.
fn is_there(value: &Value, place: &str) -> bool {
    let of = place.rsplit_once('/').map(|(of, _)| value_at(value, of));
    of.is_none_or(|of| !of.is_null())
}

/// The value at a pointer, in which `*` is each of a list; null where there is none.
fn value_at(value: &Value, place: &str) -> Value {
    let Some((list, rest)) = place.split_once("/*") else {
        return value.pointer(place).cloned().unwrap_or_default();
    };
    let list = value.pointer(list).and_then(Value::as_array);
    let each = list.map(|list| list.iter().map(|one| value_at(one, rest)).collect());
    each.unwrap_or_default()
}

/// Each place a refusal names with the reason there.
#[track_caller]
fn refusals(answer: &ApiResponse) -> String {
    let reasons = value_at(&answer.value(), "/errors/*/reason");
    let reasons = reasons.as_array().expect("the reasons").iter();
    let of = reasons.map(|reason| reason.as_str().unwrap_or_default());
    let places = answer.refused_places();
    assert_eq!(
        places.len(),
        of.len(),
        "a reason for each: {}",
        answer.text()
    );
    let each = places
        .iter()
        .zip(of)
        .map(|(place, reason)| format!("{place} {reason}"));
    each.collect::<Vec<_>>().join(", ")
}

/// Who asks a step, and what.
fn asked_by(step: &str) -> (&str, &str) {
    let who = step.split_once(": ");
    // A method is in capitals: a colon after it is one of the body.
    who.filter(|(who, _)| !who.starts_with(char::is_uppercase))
        .unwrap_or((FIRST, step))
}

/// The body of a document of one paragraph.
pub(crate) fn says(words: &str) -> Value {
    json!({"type": "doc", "content": [
        {"type": "paragraph", "content": [{"type": "text", "text": words}]},
    ]})
}
