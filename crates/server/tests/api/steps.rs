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
//! in the line before it, and one that starts with `#` is a comment. The checks:
//!
//! - `name=/pointer`: the value there is named `name` for the steps that follow, and the
//!   whole answer by `name=/`;
//! - `is JSON` and `/pointer is JSON`: the whole answer, or the value there, null where there
//!   is nothing. `*` in a pointer is each of a list: `/*/id` are the identifiers of a list;
//! - `/pointer not JSON`: the value there is another one, and there is one;
//! - `/pointer number`: there is a whole number, as a time is;
//! - `has {…}` and `/pointer has {…}`: it has these members, null ones too, whatever else it has;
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
//! The method `TOOL` calls the tool of the MCP server that is named where a path is: its
//! answer is what the tool says, with 200, or the problem it refuses the call with, with its
//! status. `MISCALL` is a call that is none of the tool, answered by the error of the
//! protocol. `BARE` is a GET without the header of the API's clients, as a calendar asks.
//!
//! A check that fails shows the step as it is written here, what [`Steps::each`] ran it for,
//! and the answer: without what lets one in ([`Steps::name_redacted`], [`REDACTED`]).

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};

use reqwest::{Method, StatusCode};
use serde_json::{Value, json};

use crate::common::{
    ApiResponse, Client, PASSWORD, ROOT_WS, TEST_WORKSPACE_ID, TEST_WS, TestServer, UNKNOWN_ID,
};
use crate::mcp_writes::{protocol_error, tool_answer};
use crate::rooms::paragraphs;

/// A header that a person sends with every step: its name and its value.
type Header = (&'static str, &'static str);

/// Who asks, and what the steps have named so far.
#[derive(Clone, Default)]
pub(crate) struct Steps {
    clients: BTreeMap<String, Client>,
    headers: BTreeMap<String, Header>,
    names: BTreeMap<String, String>,
    /// What no failure shows.
    redacted: BTreeSet<String>,
    /// What [`Steps::each`] runs the steps for, as a failure says it after the step.
    case: String,
}

/// The first user of the server, whom a step that names nobody is asked by.
const FIRST: &str = "";

/// How the members of an answer end, in small letters, that hold what lets one in.
const REDACTED: [&str; 6] = ["token", "secret", "password", "apikey", "cookie", "url"];

impl Steps {
    /// The people of a server: its first user, `member`, who is the second, and
    /// `nobody`, who has no session. `ws` and `root` are the paths of the two
    /// workspaces, `workspace` the identifier of the first, and `unknown` one of nothing.
    pub(crate) fn of(ts: &TestServer) -> Self {
        let mut steps = Self::asked_by(&ts.client);
        steps.person("member", &ts.client2);
        steps.person("nobody", &ts.anonymous());
        steps
    }

    /// The steps that `client` asks where they name nobody.
    pub(crate) fn asked_by(client: &Client) -> Self {
        let mut steps = Self::default();
        steps.name("ws", TEST_WS);
        steps.name("workspace", TEST_WORKSPACE_ID);
        steps.name("root", ROOT_WS);
        steps.name("unknown", UNKNOWN_ID);
        steps.redacted.insert(PASSWORD.to_owned());
        steps.person(FIRST, client);
        steps
    }

    /// Lets `client` ask under `who`.
    pub(crate) fn person(&mut self, who: &str, client: &Client) -> &mut Self {
        self.clients.insert(who.to_owned(), client.clone());
        self.redacted.insert(client.token.clone());
        self
    }

    /// Lets `client` ask under `who` with a header.
    pub(crate) fn person_with(&mut self, who: &str, client: &Client, header: Header) -> &mut Self {
        self.headers.insert(who.to_owned(), header);
        self.person(who, client)
    }

    pub(crate) fn name(&mut self, name: &str, value: impl Into<String>) {
        self.names.insert(name.to_owned(), value.into());
    }

    /// As [`Self::name`], for a value that no failure shows.
    pub(crate) fn name_redacted(&mut self, name: &str, value: impl Into<String>) {
        let value = value.into();
        self.redacted.insert(value.clone());
        self.name(name, value);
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
                filled.push_str(&paragraphs(&[words]).to_string());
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
        let client = self.client(who);
        let body = words.next();
        let arguments = || self.json(body.unwrap_or_default());
        let mut request = match method {
            "TOOL" => return tool_answer(client, &path, &arguments()).await,
            "MISCALL" => return protocol_error(client, &path, &arguments()).await,
            "BARE" => client.bare_request(Method::GET, &path),
            _ => client.request(method.parse().expect("a method"), &path),
        };
        if let Some((name, value)) = self.headers.get(who) {
            request = request.header(*name, *value);
        }
        if let Some(body) = body {
            let body = self.filled(body).replace("{password}", PASSWORD);
            let json = serde_json::from_str::<Value>(&body);
            request = request.json(&json.unwrap_or_else(|error| panic!("{call}: {error}")));
        }
        Client::send(request).await
    }

    /// Asks each step in its turn, and returns the last answer.
    pub(crate) async fn run(&mut self, steps: &str) -> ApiResponse {
        let mut last = None;
        for step in &joined(steps) {
            let (asked, told) = step.split_once(" => ").expect("one in each");
            let (who, call) = asked_by(asked);
            for who in who.split(", ") {
                let answer = self.ask_as(who, call).await;
                self.check(&format!("{who}: {step}{}", self.case), &answer, told);
                last = Some(answer);
            }
        }
        last.expect("a step")
    }

    /// Runs the steps for each of `values`, which `name` stands for.
    pub(crate) async fn each(&mut self, name: &str, values: &[&str], steps: &str) {
        for value in values {
            self.name(name, *value);
            self.case = format!(" [{name}={:?}]", self.hidden((*value).to_owned()));
            self.run(steps).await;
        }
        self.case.clear();
    }

    /// The text without what no failure shows.
    fn hidden(&self, text: String) -> String {
        let mut redacted: Vec<&String> = self.redacted.iter().collect();
        // The longest first: the address of a server is how that of a feed begins.
        redacted.sort_by_key(|text| Reverse(text.len()));
        let redacted = redacted.iter().filter(|one| !one.is_empty());
        redacted.fold(text, |text, one| text.replace(*one, "[redacted]"))
    }

    /// The answer as a failure may show it, which is what the checks of [`ApiResponse`] are
    /// asked of. What it has of [`REDACTED`] is not shown from then on.
    fn shown(&mut self, answer: &ApiResponse) -> ApiResponse {
        // A body that is no JSON has no members.
        let body = serde_json::from_slice(&answer.body).unwrap_or_default();
        redact(&body, &mut self.redacted);
        ApiResponse {
            path: self.hidden(answer.path.clone()),
            body: self.hidden(answer.text()).into_bytes(),
            ..answer.clone()
        }
    }

    /// Holds `answer` to what a step says after its `=>`.
    #[track_caller]
    pub(crate) fn check(&mut self, step: &str, answer: &ApiResponse, told: &str) {
        let shown = self.shown(answer);
        let mut checks = told.split(" | ");
        let status = checks.next().unwrap_or_default().trim();
        assert_eq!(answer.status.as_str(), status, "{step}: {}", shown.text());
        if answer.status == StatusCode::NO_CONTENT {
            shown.check_no_content();
        } else if answer.path.starts_with('/') {
            // What a tool answers has no path, nor the headers of a problem.
            shown.check_status(answer.status);
        }
        for check in checks {
            self.hold(step, answer, &shown, check.trim());
        }
    }

    #[track_caller]
    fn hold(&mut self, step: &str, answer: &ApiResponse, shown: &ApiResponse, check: &str) {
        let (place, said) = match check.split_once(' ') {
            Some((place, said)) if place.starts_with('/') => (place, said),
            _ => ("", check),
        };
        let place = self.filled(place);
        let (word, rest) = said.split_once(' ').unwrap_or((said, ""));
        let whole = || -> Value {
            let whole = serde_json::from_slice(&answer.body);
            whole.unwrap_or_else(|error| panic!("{step}: {check}: {error}: {}", shown.text()))
        };
        let there = || value_at(&whole(), &place);
        let list = || there().as_array().cloned().unwrap_or_default();
        let text = || match there() {
            Value::String(text) => text,
            Value::Null => panic!("{step}: {check}: nothing is there: {}", shown.text()),
            other => other.to_string(),
        };
        // The whole of an answer need not be JSON.
        let has_text = |words: String| match place.as_str() {
            "" => answer.text().contains(&words),
            _ => text().contains(&words),
        };
        let holds = match word {
            "is" => is_there(&whole(), &place) && there() == self.json(rest),
            "not" => !there().is_null() && there() != self.json(rest),
            "number" => there().is_i64(),
            "lacks" => there().is_object() && there().get(rest).is_none(),
            ">=" => {
                let least = if rest.starts_with('/') {
                    value_at(&whole(), rest)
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
            "at" => shown.refused_at() == rest,
            "refuses" => refusals(shown) == self.filled(rest),
            "because" => shown.error_reason() == rest,
            "with" => has_text(self.filled(rest)),
            "without" => !has_text(self.filled(rest)),
            _ => {
                let named = said.split_once('=');
                let named = named.filter(|(_, place)| place.starts_with('/'));
                let (name, place) = named.unwrap_or_else(|| panic!("{step}: what is {check:?}?"));
                let value = value_at(&whole(), place.trim_end_matches('/'));
                let text = value.as_str().map(str::to_owned);
                self.name(name, text.unwrap_or_else(|| value.to_string()));
                !value.is_null()
            }
        };
        assert!(holds, "{step}: {check}: {}", shown.text());
    }
}

/// The steps of a text, a line to each, without its comments. It panics at what would never be
/// asked: an indented line that goes on with no step, asks one of its own, or lengthens what a
/// step is to be without; and a step with no `=>`, or with two.
#[track_caller]
fn joined(steps: &str) -> Vec<String> {
    let mut joined: Vec<String> = Vec::new();
    let mut after_a_step = false;
    for line in steps.lines().filter(|line| !line.trim().is_empty()) {
        let part = line.trim();
        if !line.starts_with(char::is_whitespace) {
            after_a_step = !line.starts_with('#');
            joined.extend(after_a_step.then(|| part.to_owned()));
            continue;
        }
        let goes_on = after_a_step && !part.starts_with('#') && !asks(part);
        let step = joined
            .last_mut()
            .filter(|step| goes_on && (part.starts_with('|') || !denies(step)));
        let step = step.unwrap_or_else(|| panic!("this goes on with no step: {line}"));
        step.push(' ');
        step.push_str(part);
    }
    for step in &joined {
        assert_eq!(step.matches(" => ").count(), 1, "one `=>` in {step}");
    }
    joined
}

/// Whether the last check of a step is one that holds the better the more it says.
fn denies(step: &str) -> bool {
    let (_, check) = step.rsplit_once(" | ").unwrap_or_default();
    check.contains("lacks ") || check.contains("without ")
}

/// Whether a part of a step is one of its own: it begins with a method, whoever asks.
fn asks(part: &str) -> bool {
    let method = asked_by(part).1.split_once(' ').map(|(method, _)| method);
    method.is_some_and(|method| method.chars().all(|letter| letter.is_ascii_uppercase()))
}

/// Adds to `redacted` what the members of `value` hold that end as [`REDACTED`] says.
fn redact(value: &Value, redacted: &mut BTreeSet<String>) {
    for (name, value) in value.as_object().into_iter().flatten() {
        let name = name.to_lowercase();
        let hides = REDACTED.iter().any(|end| name.ends_with(end));
        redacted.extend(value.as_str().filter(|_| hides).map(str::to_owned));
        redact(value, redacted);
    }
    let list = value.as_array().into_iter().flatten();
    list.for_each(|one| redact(one, redacted));
}

/// Whether `value` has the members of `wanted`, each as it is there.
#[track_caller]
fn has(value: &Value, wanted: &Value) -> bool {
    let mut wanted = wanted.as_object().expect("members").iter();
    value.is_object() && wanted.all(|(member, wanted)| value.get(member) == Some(wanted))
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

/// Each place a refusal names with the reason there, which every one has.
#[track_caller]
fn refusals(answer: &ApiResponse) -> String {
    let places = answer.refused_places().into_iter();
    let reasons = value_at(&answer.value(), "/errors/*/reason");
    let reasons = reasons.as_array().into_iter().flatten();
    let each = places.zip(reasons.filter_map(Value::as_str));
    let each = each.map(|(place, reason)| format!("{place} {reason}"));
    each.collect::<Vec<_>>().join(", ")
}

/// Who asks a step, and what.
fn asked_by(step: &str) -> (&str, &str) {
    let who = step.split_once(": ");
    // A method is in capitals: a colon after it is one of the body.
    who.filter(|(who, _)| !who.starts_with(char::is_uppercase))
        .unwrap_or((FIRST, step))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp_writes::{plain, told_by};

    const ANSWER: &str = r#"{"id":"a","n":7,"text":"7","gone":null,"of":{"x":1},"all":[{"x":1}]}"#;

    /// Holds `body` to a check, for steps that name a `{link}`.
    fn hold(body: &str, check: &str) {
        let mut steps = Steps::asked_by(&Client::new("http://localhost", "session-1"));
        steps.name_redacted("link", "link-43");
        let answer = plain("", (StatusCode::OK, body.to_owned()));
        steps.check("asked", &answer, &format!("200 | {check}"));
    }

    fn call(is_error: &Value) -> StatusCode {
        let content = json!([{"type": "text", "text": r#"{"status": 404}"#}]);
        told_by("a_tool", &json!({"isError": is_error, "content": content})).0
    }

    #[test]
    fn a_step_is_read_and_a_check_holds() {
        let read = joined("# A comment.\nGET /a\n  => 200\n\nmember: GET /b => 404");
        assert_eq!(read, ["GET /a => 200", "member: GET /b => 404"]);
        assert_eq!(call(&json!(true)), StatusCode::NOT_FOUND);
        assert_eq!(call(&json!(false)), StatusCode::OK);
        let checks = r#"/id is "a" | /gone is null | /all/*/x is [1] | /id not "b" | /of has {"x": 1}
            | has {"gone": null} | /all no {"x": 2} | /all no {"y": null} | /of lacks y | without {link} | /id without b | /n number | /n >= 7"#;
        hold(ANSWER, &checks.replace("\n           ", ""));
    }

    #[test]
    fn what_lets_one_in_is_not_shown() {
        let mut steps = Steps::asked_by(&Client::new("http://localhost", "session-1"));
        steps.name_redacted("link", "link-43");
        let body = r#"{"id":"a","feedUrl":"http://s/1","of":[{"token":"t-1"}],"by":"link-43 session-1 Pa$$word1"}"#;
        let shown = steps.shown(&plain("/x/link-43", (StatusCode::OK, body.to_owned())));
        let without = r#"{"id":"a","feedUrl":"[redacted]","of":[{"token":"[redacted]"}],"by":"[redacted] [redacted] [redacted]"}"#;
        assert_eq!(shown.path, "/x/[redacted]");
        assert_eq!(shown.text(), without);
        // Nor is it of an answer that holds it later.
        let later = steps.shown(&plain("", (StatusCode::OK, "t-1 http://s/1".to_owned())));
        assert_eq!(later.text(), "[redacted] [redacted]");
    }

    /// Tests that fail for the reason given, as they are to.
    macro_rules! fails {
        ($($name:ident $why:literal: $body:expr;)+) => {$(
            #[test]
            #[should_panic(expected = $why)]
            fn $name() {
                $body;
            }
        )+};
    }

    fails! {
        is_another "asked: /id is": hold(ANSWER, r#"/id is "b""#);
        is_null_of_nothing "asked: /nothing/id is": hold(ANSWER, "/nothing/id is null");
        not_of_a_missing_member "asked: /nothing not": hold(ANSWER, "/nothing not 1");
        has_another "asked: /of has": hold(ANSWER, r#"/of has {"x": 2}"#);
        has_null_of_a_missing_member "asked: /of has": hold(ANSWER, r#"/of has {"y": null}"#);
        has_null_of_nothing "asked: /nothing has": hold(ANSWER, r#"/nothing has {"x": null}"#);
        no_where_one_is "asked: /all no": hold(ANSWER, r#"/all no {"x": 1}"#);
        no_of_a_missing_list "asked: /nothing no": hold(ANSWER, r#"/nothing no {"x": 1}"#);
        lacks_what_is_there "asked: /of lacks": hold(ANSWER, "/of lacks x");
        lacks_of_nothing "asked: /nothing lacks": hold(ANSWER, "/nothing lacks x");
        without_of_nothing "nothing is there": hold(ANSWER, "/nothing without b");
        without_what_is_told r#"asked: without {link}: {"of":"[redacted]"}"#: hold(r#"{"of":"link-43"}"#, "without {link}");
        number_of_a_text "asked: /text number": hold(ANSWER, "/text number");
        number_of_a_missing_member "asked: /nothing number": hold(ANSWER, "/nothing number");
        least_of_a_text "asked: /text >=": hold(ANSWER, "/text >= 1");
        least_of_less "asked: /n >=": hold(ANSWER, "/n >= 8");
        no_is_error "no boolean": call(&Value::Null);
        a_text_for_is_error "no boolean": call(&json!("true"));
        an_indented_line_first "goes on with no step": joined("  GET /a => 200");
        an_indented_line_after_a_comment "goes on with no step": joined("GET /a => 200\n# No.\n  | is 1");
        an_indented_step "goes on with no step": joined("GET /a => 200 | lacks b\n  member: GET /a => 404");
        a_check_after_lacks "goes on with no step": joined("GET /a => 200 | lacks b\n  /c is 1");
        two_answers_to_a_step "one `=>`": joined("GET /a => 200\n  => 404");
        no_answer_to_a_step "one `=>`": joined("GET /a");
        names_what_was_asked "POST a_tool: a 204 has no body": plain("a_tool", (StatusCode::NO_CONTENT, "x".to_owned())).check_no_content();
    }
}
