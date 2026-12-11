//! The bounds of a call of a provider, held against a receiver on a loopback port: an
//! organization's provider is reached only at a public address its name resolves to,
//! never through a redirect; an answer is read up to its bound; the key goes in its
//! header alone; and the query lane goes on by the words when it is busy, late or
//! failing, never waiting past its second.

use std::net::IpAddr;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use fvoci_model::search::embedding::{DIMENSIONS, MAX_CHUNKS, ModelId, Provider};
use serde_json::json;

use super::batch::{Embedded, OVERRUN_CALLS, Still, embed_jobs};
use super::call::{self, Failure, Target};
use super::route::{Lexical, Route, TenantEndpoint};
use super::{Embedder, Fallback, QUERIES_AT_ONCE};
use crate::config::search::{EmbedKey, EmbedService, PlatformLane};
use crate::egress::receiver::{Answer, Receiver};
use crate::egress::{Addresses, CheckedResolver};

const KEY: &str = "sk-test-embed-4321";

/// An answer of one vector, as the OpenAI-compatible API gives it.
static ONE_VECTOR: LazyLock<Vec<u8>> = LazyLock::new(|| {
    let mut components = vec![0.0_f32; DIMENSIONS];
    components[0] = 3.0;
    components[1] = 4.0;
    serde_json::to_vec(&json!({"data": [{"index": 0, "embedding": components}]})).expect("JSON")
});

/// An answer of eight vectors, a call's most.
static EIGHT_VECTORS: LazyLock<Vec<u8>> = LazyLock::new(|| {
    let mut components = vec![0.0_f32; DIMENSIONS];
    components[0] = 1.0;
    let data: Vec<_> = (0..8)
        .map(|index| json!({"index": index, "embedding": components}))
        .collect();
    serde_json::to_vec(&json!({"data": data})).expect("JSON")
});

/// An answer longer than the bound of one vector's.
static TOO_LONG: LazyLock<Vec<u8>> = LazyLock::new(|| vec![b' '; call::answer_cap(1) + 1]);

fn answer(path: &str) -> Answer {
    match path {
        "/ok/v1/embeddings" | "/v1/embeddings" => {
            Answer::Body("application/json", ONE_VECTOR.as_slice())
        }
        "/redirect/v1/embeddings" => {
            Answer::Redirect(307, "http://169.254.169.254/latest/meta-data/")
        }
        "/late/v1/embeddings" => Answer::Late,
        "/endless/v1/embeddings" => Answer::Endless,
        "/long/v1/embeddings" => Answer::Body("application/json", TOO_LONG.as_slice()),
        "/refused/v1/embeddings" => Answer::Status(401),
        "/slow/v1/embeddings" => Answer::Slow(Duration::from_millis(80), EIGHT_VECTORS.as_slice()),
        _ => Answer::Status(404),
    }
}

fn service(port: u16, path: &str, timeout: Duration) -> EmbedService {
    let lane = PlatformLane {
        url: format!("http://127.0.0.1:{port}{path}"),
        timeout,
    };
    EmbedService {
        query: Some(lane.clone()),
        index: Some(lane),
        query_timeout: timeout,
        key: EmbedKey::new(KEY),
        model: "BAAI/bge-m3".parse().expect("a model"),
    }
}

/// An embedder whose organizations' providers resolve every name to `to`, which
/// `addresses` may allow or not.
fn embedder(service: EmbedService, to: IpAddr, addresses: Addresses) -> Embedder {
    let resolver = CheckedResolver::answering(addresses, move |_| vec![to]);
    let tenant = super::tenant_client(resolver).build().expect("a client");
    Embedder::with_tenant_client(service, tenant).expect("an embedder")
}

fn platform() -> Route {
    Route::Platform {
        model: ModelId {
            provider: Provider::Hosted,
            model: "BAAI/bge-m3".parse().expect("a model"),
        },
    }
}

fn tenant(url: &str, provider: Provider) -> Route {
    Route::Tenant {
        model: ModelId {
            provider,
            model: "m".parse().expect("a model"),
        },
        endpoint: TenantEndpoint::unchecked(url),
        key: EmbedKey::new(KEY),
    }
}

async fn index(embedder: &Embedder, route: &Route) -> Result<usize, Failure> {
    let target = Target::index(route, embedder.service(), "org").expect("a target");
    let by = Instant::now() + Duration::from_secs(5);
    embedder
        .embed_index(&target, &["hello"], by)
        .await
        .map(|vectors| vectors.len())
}

#[tokio::test]
async fn a_name_of_an_organizations_provider_that_resolves_to_an_address_not_public_is_never_reached()
 {
    let receiver = Receiver::start(answer).await;
    let url = format!(
        "http://embed.example.com:{}/ok/v1/embeddings",
        receiver.port
    );
    for to in [
        "169.254.169.254",
        "127.0.0.1",
        "::1",
        "10.0.0.8",
        "172.17.0.1",
        "192.168.1.1",
        "100.64.0.1",
        "fe80::1",
        "fd00::1",
        "::ffff:127.0.0.1",
        "::ffff:169.254.169.254",
        "0.0.0.0",
    ] {
        let to: IpAddr = to.parse().expect("an address");
        let embedder = embedder(
            service(receiver.port, "/ok", Duration::from_secs(1)),
            to,
            Addresses::PublicOnly,
        );
        assert_eq!(
            index(&embedder, &tenant(&url, Provider::Custom)).await,
            Err(Failure::RefusedAddress),
            "{to}"
        );
    }
    assert!(receiver.heard().is_empty(), "nothing was sent");
    let reached = embedder(
        service(receiver.port, "/ok", Duration::from_secs(1)),
        "127.0.0.1".parse().expect("loopback"),
        Addresses::Any,
    );
    assert_eq!(
        index(&reached, &tenant(&url, Provider::Custom)).await,
        Ok(1),
        "the same call, the guard aside, is answered"
    );
}

#[tokio::test]
async fn a_redirect_is_never_followed_neither_of_the_platform_nor_of_an_organization() {
    let receiver = Receiver::start(answer).await;
    let loopback: IpAddr = "127.0.0.1".parse().expect("loopback");
    let of_platform = embedder(
        service(receiver.port, "/redirect", Duration::from_secs(1)),
        loopback,
        Addresses::Any,
    );
    assert_eq!(
        index(&of_platform, &platform()).await,
        Err(Failure::Status(307))
    );
    let url = format!(
        "http://embed.example.com:{}/redirect/v1/embeddings",
        receiver.port
    );
    assert_eq!(
        index(&of_platform, &tenant(&url, Provider::OpenAi)).await,
        Err(Failure::Status(307))
    );
    assert_eq!(
        receiver.count("/redirect/v1/embeddings"),
        2,
        "one request each, none to where it pointed"
    );
    assert_eq!(Failure::Status(307).as_str(), "redirected");
}

#[tokio::test]
async fn an_answer_is_read_up_to_its_bound_and_by_its_time() {
    let receiver = Receiver::start(answer).await;
    let loopback: IpAddr = "127.0.0.1".parse().expect("loopback");
    for (path, failure) in [
        ("/endless", Failure::TooLarge),
        ("/long", Failure::TooLarge),
        ("/late", Failure::Timeout),
    ] {
        let embedder = embedder(
            service(receiver.port, path, Duration::from_millis(300)),
            loopback,
            Addresses::Any,
        );
        let began = Instant::now();
        assert_eq!(index(&embedder, &platform()).await, Err(failure), "{path}");
        assert!(
            began.elapsed() < Duration::from_secs(3),
            "{path} took {:?}",
            began.elapsed()
        );
    }
    let embedder = embedder(
        service(receiver.port, "/ok", Duration::from_secs(1)),
        loopback,
        Addresses::Any,
    );
    let route = platform();
    let target = Target::index(&route, embedder.service(), "org").expect("a target");
    let soon = Instant::now() + Duration::from_secs(1);
    let nine = ["a"; call::MAX_INPUTS + 1];
    assert_eq!(
        embedder
            .embed_index(&target, &nine, soon)
            .await
            .map(|v| v.len()),
        Err(Failure::TooMuchAsked)
    );
    let long = "가".repeat(call::MAX_ASKED_BYTES / 3 + 1);
    assert_eq!(
        embedder
            .embed_index(&target, &[&long], soon)
            .await
            .map(|v| v.len()),
        Err(Failure::TooMuchAsked)
    );
    assert!(
        receiver.count("/ok/v1/embeddings") == 0,
        "nothing too much was sent"
    );
}

#[tokio::test]
async fn the_key_goes_in_its_header_alone_and_never_into_a_failure() {
    let receiver = Receiver::start(answer).await;
    let loopback: IpAddr = "127.0.0.1".parse().expect("loopback");
    let embedder = embedder(
        service(receiver.port, "/refused", Duration::from_secs(1)),
        loopback,
        Addresses::Any,
    );
    let failure = index(&embedder, &platform()).await.expect_err("refused");
    assert_eq!(failure, Failure::Status(401));
    let shown = format!("{failure} {failure:?} {embedder:?}");
    assert!(!shown.contains(KEY) && !shown.contains("4321"), "{shown}");
    let gemini = format!(
        "http://embed.example.com:{}/refused/v1/embeddings",
        receiver.port
    );
    let _ = index(&embedder, &tenant(&gemini, Provider::Gemini)).await;
    let heard = receiver.heard();
    assert_eq!(
        heard[0].header("authorization"),
        Some(format!("Bearer {KEY}").as_str())
    );
    assert_eq!(heard[1].header("x-goog-api-key"), Some(KEY));
    assert!(
        heard[1].header("authorization").is_none(),
        "Gemini's key goes in its own header"
    );
}

#[tokio::test]
async fn the_query_lane_goes_on_by_the_words_when_it_is_off_busy_late_or_failing() {
    let receiver = Receiver::start(answer).await;
    let loopback: IpAddr = "127.0.0.1".parse().expect("loopback");
    let far = || Instant::now() + Duration::from_secs(5);
    let ok = embedder(
        service(receiver.port, "/ok", Duration::from_secs(1)),
        loopback,
        Addresses::Any,
    );
    let vector = ok
        .embed_query("org", &platform(), "검색", far())
        .await
        .expect("a vector");
    assert!((vector.components()[0] - 0.6).abs() < 1e-3, "normalized");
    assert_eq!(
        ok.embed_query("org", &Route::Lexical(Lexical::NotEntitled), "q", far())
            .await
            .err(),
        Some(Fallback::Off)
    );
    let held: Vec<_> = (0..QUERIES_AT_ONCE)
        .map(|_| {
            std::sync::Arc::clone(&ok.queries)
                .try_acquire_owned()
                .expect("a call")
        })
        .collect();
    assert_eq!(
        ok.embed_query("org", &platform(), "q", far()).await.err(),
        Some(Fallback::Busy),
        "no wait for a call"
    );
    drop(held);
    let late = embedder(
        service(receiver.port, "/late", Duration::from_millis(200)),
        loopback,
        Addresses::Any,
    );
    for _ in 0..super::breaker::FAILURES_TO_OPEN {
        let began = Instant::now();
        assert_eq!(
            late.embed_query("org", &platform(), "q", far()).await.err(),
            Some(Fallback::Timeout)
        );
        assert!(
            began.elapsed() < Duration::from_secs(1),
            "within the lane's time"
        );
    }
    let began = Instant::now();
    assert_eq!(
        late.embed_query("org", &platform(), "q", far()).await.err(),
        Some(Fallback::BreakerOpen)
    );
    assert!(
        began.elapsed() < Duration::from_millis(50),
        "an open breaker calls nobody"
    );
    assert_eq!(
        late.embed_query(
            "other",
            &tenant(
                &format!(
                    "http://embed.example.com:{}/ok/v1/embeddings",
                    receiver.port
                ),
                Provider::Custom
            ),
            "q",
            far()
        )
        .await
        .map(|_| ()),
        Ok(()),
        "another organization's provider is not the platform's breaker"
    );
    let by_the_search = Instant::now() + Duration::from_millis(50);
    let slow = embedder(
        service(receiver.port, "/late", Duration::from_secs(1)),
        loopback,
        Addresses::Any,
    );
    let began = Instant::now();
    assert_eq!(
        slow.embed_query("org", &platform(), "q", by_the_search)
            .await
            .err(),
        Some(Fallback::Timeout)
    );
    assert!(
        began.elapsed() < Duration::from_millis(500),
        "the search's deadline comes first"
    );
    assert_eq!(
        slow.queries.available_permits(),
        QUERIES_AT_ONCE,
        "the call was given back"
    );
}

#[test]
fn each_fallback_is_said_by_a_word_of_its_own() {
    let all = [
        Fallback::Off,
        Fallback::Busy,
        Fallback::BreakerOpen,
        Fallback::Timeout,
        Fallback::RateLimited,
        Fallback::Failed,
    ];
    let mut words: Vec<&str> = all
        .iter()
        .map(|fallback| fallback.used().as_str())
        .collect();
    words.sort_unstable();
    words.dedup();
    assert_eq!(words.len(), all.len());
    assert_eq!(Fallback::of(&Failure::Status(429)), Fallback::RateLimited);
    assert_eq!(Fallback::of(&Failure::Status(500)), Fallback::Failed);
}

#[test]
fn every_word_a_search_says_of_its_vectors_is_a_value_of_the_metrics_label() {
    use fvoci_model::search::embedding::VectorsUsed::{
        BreakerOpen, Busy, Indexing, On, ProviderFailed, RateLimited, Timeout, VectorsOff,
    };
    let all = [
        On,
        VectorsOff,
        Indexing,
        Busy,
        BreakerOpen,
        Timeout,
        RateLimited,
        ProviderFailed,
    ];
    for used in all {
        // A word added to the search's is named here before it is counted.
        match used {
            On | VectorsOff | Indexing | Busy | BreakerOpen | Timeout | RateLimited
            | ProviderFailed => {}
        }
        assert!(
            crate::metrics::VECTORS_USED.contains(&used.as_str()),
            "{used:?} is no value of the label"
        );
    }
    assert_eq!(crate::metrics::VECTORS_USED.len(), all.len());
}

/// Says yes the first `times` times it is asked, and no after.
struct Holds(std::sync::atomic::AtomicUsize);

impl Still for Holds {
    fn still(&self) -> std::pin::Pin<Box<dyn Future<Output = bool> + Send + '_>> {
        let left = self
            .0
            .try_update(
                std::sync::atomic::Ordering::SeqCst,
                std::sync::atomic::Ordering::SeqCst,
                |left| left.checked_sub(1),
            )
            .is_ok();
        Box::pin(std::future::ready(left))
    }
}

/// A taken block of `text`.
fn taken(id: &str, text: &str) -> fvoci_store::embeddings::TakenJob {
    fvoci_store::embeddings::TakenJob {
        source: fvoci_store::embeddings::EmbeddingSource::Block(id.to_owned()),
        generation: 1,
        claim_token: 1,
        attempts: 1,
        text: text.to_owned(),
    }
}

/// What became of each source, by a word.
fn became(each: &[Embedded]) -> Vec<String> {
    each.iter()
        .map(|what| match what {
            Embedded::Vectors(vectors) => format!("{} vectors", vectors.len()),
            Embedded::Failed(failure) => format!("failed {failure:?}"),
            Embedded::Left => "left".to_owned(),
        })
        .collect()
}

#[tokio::test]
async fn a_source_begun_in_the_turns_time_goes_on_past_it_to_its_end_and_no_other_is_begun() {
    let receiver = Receiver::start(answer).await;
    let embedder = embedder(
        service(receiver.port, "/slow", Duration::from_secs(5)),
        "127.0.0.1".parse().expect("loopback"),
        Addresses::Any,
    );
    let route = platform();
    let target = Target::index(&route, embedder.service(), "org").expect("a target");
    let model = route.model().expect("a model");
    // Thirty-two chunks, four calls of 80 ms each, in a turn of 100 ms.
    let long = "낱말 ".repeat(20_000);
    let jobs = [taken("long", &long), taken("next", "짧은 글")];
    let by = Instant::now() + Duration::from_millis(100);
    let holds = Holds(usize::MAX.into());
    let (each, stopped) = embed_jobs(&embedder, &target, model, &jobs, by, &holds).await;
    assert_eq!(became(&each), ["32 vectors", "left"]);
    assert_eq!(stopped, None);
    assert_eq!(receiver.count("/slow/v1/embeddings"), 4);
}

#[tokio::test]
async fn a_turn_whose_route_changed_sends_nothing_more_and_keeps_nothing_answered() {
    let receiver = Receiver::start(answer).await;
    let embedder = embedder(
        service(receiver.port, "/slow", Duration::from_secs(5)),
        "127.0.0.1".parse().expect("loopback"),
        Addresses::Any,
    );
    let route = platform();
    let target = Target::index(&route, embedder.service(), "org").expect("a target");
    let model = route.model().expect("a model");
    let long = "낱말 ".repeat(20_000);
    let jobs = [taken("long", &long)];
    let by = Instant::now() + Duration::from_secs(5);
    // The route holds for the first call alone.
    let holds = Holds(1.into());
    let (each, stopped) = embed_jobs(&embedder, &target, model, &jobs, by, &holds).await;
    assert_eq!(became(&each), ["left"]);
    assert_eq!(stopped, None, "no failure of the provider: no pause");
    assert_eq!(receiver.count("/slow/v1/embeddings"), 1);
}

#[tokio::test]
async fn a_tenant_query_times_out_within_the_query_lane_budget() {
    let receiver = Receiver::start(answer).await;
    let loopback: IpAddr = "127.0.0.1".parse().expect("loopback");
    let embedder = embedder(
        service(receiver.port, "/ok", Duration::from_millis(200)),
        loopback,
        Addresses::Any,
    );
    let url = format!(
        "http://embed.example.com:{}/late/v1/embeddings",
        receiver.port
    );
    let began = Instant::now();
    let res = embedder
        .embed_query(
            "org",
            &tenant(&url, Provider::Custom),
            "query",
            Instant::now() + Duration::from_secs(3),
        )
        .await;
    assert_eq!(res.err(), Some(Fallback::Timeout));
    assert!(
        began.elapsed() < Duration::from_secs(1),
        "tenant query must use query-lane timeout, took {:?}",
        began.elapsed()
    );
}

#[tokio::test]
async fn a_single_batch_turn_whose_route_changed_in_flight_keeps_nothing_answered() {
    let receiver = Receiver::start(answer).await;
    let embedder = embedder(
        service(receiver.port, "/ok", Duration::from_secs(5)),
        "127.0.0.1".parse().expect("loopback"),
        Addresses::Any,
    );
    let route = platform();
    let target = Target::index(&route, embedder.service(), "org").expect("a target");
    let model = route.model().expect("a model");
    let jobs = [taken("one", "짧은 글")];
    let by = Instant::now() + Duration::from_secs(5);
    // Holds before the single call, revoked before settling its answer.
    let holds = Holds(1.into());
    let (each, stopped) = embed_jobs(&embedder, &target, model, &jobs, by, &holds).await;
    assert_eq!(became(&each), ["left"]);
    assert_eq!(stopped, None);
    assert_eq!(receiver.count("/ok/v1/embeddings"), 1);
}

/// How a call of [`Upstream`] is answered: after how long, and with a vector for each
/// input or with this status.
struct Reply {
    after: Duration,
    refused: Option<u16>,
}

/// A provider on a loopback port that answers each call as its table says for the
/// inputs sent, and keeps the inputs of each call. Written by hand, so that the logic
/// layer names no HTTP framework (`cargo xtask check`, layers).
struct Upstream {
    port: u16,
    asked: Arc<Mutex<Vec<Vec<String>>>>,
    serving: tokio::task::JoinHandle<()>,
}

impl Upstream {
    async fn start(reply: fn(&[String]) -> Reply) -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("a port");
        let port = listener.local_addr().expect("an address").port();
        let asked: Arc<Mutex<Vec<Vec<String>>>> = Arc::default();
        let keeping = Arc::clone(&asked);
        let serving = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let keeping = Arc::clone(&keeping);
                tokio::spawn(async move { answer_call(stream, reply, &keeping).await });
            }
        });
        Self {
            port,
            asked,
            serving,
        }
    }

    /// The inputs of each call it was sent, in order.
    fn calls(&self) -> Vec<Vec<String>> {
        self.asked.lock().expect("the upstream").clone()
    }
}

impl Drop for Upstream {
    fn drop(&mut self) {
        self.serving.abort();
    }
}

/// Reads one call from `stream`, keeps its inputs, and answers it as `reply` says.
async fn answer_call(
    mut stream: tokio::net::TcpStream,
    reply: fn(&[String]) -> Reply,
    asked: &Mutex<Vec<Vec<String>>>,
) {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    #[derive(serde::Deserialize)]
    struct Asked {
        input: Vec<String>,
    }

    let mut read = Vec::new();
    let mut buffer = [0_u8; 4096];
    let (ends, length) = loop {
        if let Some(at) = read.windows(4).position(|four| four == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&read[..at]).to_ascii_lowercase();
            let length = head
                .lines()
                .find_map(|line| line.strip_prefix("content-length:"))
                .and_then(|value| value.trim().parse::<usize>().ok())
                .expect("a call says its length");
            break (at + 4, length);
        }
        match stream.read(&mut buffer).await {
            Ok(0) | Err(_) => return,
            Ok(count) => read.extend_from_slice(&buffer[..count]),
        }
    };
    while read.len() < ends + length {
        match stream.read(&mut buffer).await {
            Ok(0) | Err(_) => return,
            Ok(count) => read.extend_from_slice(&buffer[..count]),
        }
    }
    let inputs = serde_json::from_slice::<Asked>(&read[ends..ends + length])
        .expect("the inputs of a call")
        .input;
    let Reply { after, refused } = reply(&inputs);
    let (status, body) = refused.map_or_else(
        || {
            let mut components = vec![0.0_f32; DIMENSIONS];
            components[0] = 1.0;
            let data: Vec<_> = (0..inputs.len())
                .map(|index| json!({"index": index, "embedding": components}))
                .collect();
            let body = serde_json::to_vec(&json!({"data": data})).expect("JSON");
            (200, body)
        },
        |status| (status, Vec::new()),
    );
    asked.lock().expect("the upstream").push(inputs);
    tokio::time::sleep(after).await;
    let mut answer = format!(
        "HTTP/1.1 {status} -\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
        body.len()
    )
    .into_bytes();
    answer.extend_from_slice(&body);
    // A call the turn gave up reads nothing more: what the turn did then is the test's.
    if let Err(error) = stream.write_all(&answer).await {
        tracing::debug!(%error, "an answer of a call given up");
    }
}

/// A source of one chunk of `word`: 508 characters, all a chunk holds of `bge-m3`'s.
fn one_chunk(word: &str) -> String {
    let mut chunk = word.to_owned();
    while chunk.chars().count() < 508 {
        chunk.push('a');
    }
    chunk
}

#[tokio::test]
async fn a_long_source_begun_in_a_mixed_batch_finishes_within_overrun() {
    // Each call takes 150 ms of a call's 170: the long source's four calls after its
    // first, begun at the turn's time, take longer than four calls of their own time.
    let upstream = Upstream::start(|_| Reply {
        after: Duration::from_millis(150),
        refused: None,
    })
    .await;
    let embedder = embedder(
        service(upstream.port, "", Duration::from_millis(170)),
        "127.0.0.1".parse().expect("loopback"),
        Addresses::Any,
    );
    let route = platform();
    let target = Target::index(&route, embedder.service(), "org").expect("a target");
    let model = route.model().expect("a model");
    let six = "가 ".repeat(1_500);
    assert_eq!(
        fvoci_model::search::embedding::chunks(&six, model.token_unit()).len(),
        6
    );
    let thirty_two = "낱말 ".repeat(10_000);
    let jobs = [taken("six", &six), taken("thirty_two", &thirty_two)];
    // The turn's time is up while its first call, of both sources, is answered.
    let by = Instant::now() + Duration::from_millis(100);
    let holds = Holds(usize::MAX.into());
    let (each, stopped) = embed_jobs(&embedder, &target, model, &jobs, by, &holds).await;
    assert_eq!(stopped, None, "must not time out on remaining calls");
    assert_eq!(
        became(&each),
        ["6 vectors", "32 vectors"],
        "both sources begun before `by` must finish within overrun"
    );
}

/// The turn's time is up while its first call, of seven short sources and the first
/// chunk of a long one, is answered: the call is refused for one short source's text,
/// and each source is asked alone; then the long source's last call is refused for its
/// text. That call, of the long source alone, is not made again: the turn makes no more
/// calls than its overrun counts, and the long source fails for its text rather than
/// being cut off by the turn's end and begun again from its first chunk next turn.
#[tokio::test]
async fn a_call_of_one_source_alone_is_not_made_again_and_the_overrun_holds_its_calls() {
    // The first call, of several sources, is answered after the turn's time.
    let upstream = Upstream::start(|inputs| Reply {
        after: if inputs.len() > 1 && inputs.iter().any(|input| input.starts_with("short")) {
            Duration::from_millis(200)
        } else {
            Duration::ZERO
        },
        refused: inputs
            .iter()
            .any(|input| input.starts_with("refused"))
            .then_some(400),
    })
    .await;
    let embedder = embedder(
        service(upstream.port, "", Duration::from_secs(5)),
        "127.0.0.1".parse().expect("loopback"),
        Addresses::Any,
    );
    let route = platform();
    let target = Target::index(&route, embedder.service(), "org").expect("a target");
    let model = route.model().expect("a model");
    let mut jobs: Vec<_> = (0..6)
        .map(|index| taken(&format!("short {index}"), &one_chunk("short")))
        .collect();
    jobs.push(taken("refused", &one_chunk("refused")));
    let long: Vec<String> = (0..MAX_CHUNKS - 1)
        .map(|_| one_chunk("long"))
        .chain([one_chunk("refused")])
        .collect();
    jobs.push(taken("long", &long.join(" ")));
    let by = Instant::now() + Duration::from_millis(100);
    let holds = Holds(usize::MAX.into());
    let (each, stopped) = embed_jobs(&embedder, &target, model, &jobs, by, &holds).await;

    let calls = upstream.calls();
    let sizes: Vec<usize> = calls.iter().map(Vec::len).collect();
    assert!(
        calls.len() <= OVERRUN_CALLS,
        "{} calls past the turn's time, {OVERRUN_CALLS} counted: {sizes:?}",
        calls.len()
    );
    assert_eq!(sizes, [8, 1, 1, 1, 1, 1, 1, 1, 1, 8, 8, 8, 7]);
    let mut want = vec!["1 vectors".to_owned(); 6];
    want.extend([
        "failed Status(400)".to_owned(),
        "failed Status(400)".to_owned(),
    ]);
    assert_eq!(became(&each), want);
    assert_eq!(stopped, None);
}
