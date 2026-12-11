//! Scenario 2: Cross-thread allocation/free over Tokio `mpsc` with `lindera`
//! page analysis and WebDAV `PROPFIND Depth: 1` XML encoding.

use std::hint::black_box;
use std::sync::Arc;
use std::time::Instant;

use anyhow::{Context as _, Result};
use bytes::Bytes;
use fvoci_analyzer::Analysis;
use fvoci_webdav::{
    EntityTag, Href, HttpTime, LiveName, LiveProperty, MULTISTATUS_CLOSE, MULTISTATUS_OPEN, Prop,
    PropResult, Property, Propfind, ResourceKind, Status, encode_properties_response,
};
use serde::Serialize;

/// Number of collection children encoded per `PROPFIND Depth: 1` response.
const PROPFIND_CHILDREN: usize = 64;
/// Bounded Tokio channel capacity matching `PROPFIND_STREAM_BUFFER`.
const CHANNEL_CAP: usize = 32;

/// Metrics for a single thread-count point in Scenario 2.
#[derive(Debug, Serialize)]
pub struct CrossThreadPoint {
    pub threads: usize,
    pub total_items: usize,
    pub wall_ms: f64,
    pub cpu_user_ms: f64,
    pub cpu_sys_ms: f64,
    pub cpu_total_ms: f64,
    pub items_per_sec: f64,
    pub scaling_vs_1t: f64,
}

/// Combined scaling report for Scenario 2.
#[derive(Debug, Serialize)]
pub struct CrossThreadResult {
    pub points: Vec<CrossThreadPoint>,
    pub vm_hwm_kib: u64,
}

struct Payload {
    analysis: Analysis,
    xml_chunks: Vec<Bytes>,
}

/// Runs Scenario 2 across thread counts in `thread_counts` (e.g. `[1, 2, 4, 8]`).
pub fn run(thread_counts: &[usize], items_per_thread: usize) -> Result<CrossThreadResult> {
    // Load the compiled-in Korean dictionary once outside the timed window.
    fvoci_analyzer::load();

    let pages = Arc::new(build_sample_pages());
    let propfind_body = Arc::new(build_propfind_request());
    let nodes = Arc::new(build_dav_fixtures()?);

    let mut points = Vec::with_capacity(thread_counts.len());
    let mut base_ips = 0.0_f64;

    for &threads in thread_counts {
        let mut pt = run_once(threads, items_per_thread, &pages, &propfind_body, &nodes)?;
        if points.is_empty() {
            base_ips = pt.items_per_sec;
            pt.scaling_vs_1t = 1.0;
        } else if base_ips > 0.0 {
            pt.scaling_vs_1t = pt.items_per_sec / base_ips;
        }
        points.push(pt);
    }

    let mem = crate::proc_mem::read_mem()?;
    Ok(CrossThreadResult {
        points,
        vm_hwm_kib: mem.vm_hwm_kib,
    })
}

fn run_once(
    threads: usize,
    items_per_thread: usize,
    pages: &Arc<Vec<String>>,
    propfind_body: &Arc<Vec<u8>>,
    nodes: &Arc<Vec<DavFixture>>,
) -> Result<CrossThreadPoint> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(threads)
        .enable_all()
        .build()
        .context("building Tokio runtime")?;

    let total_items = threads * items_per_thread;
    let cpu_before = crate::proc_mem::CpuUsage::now()?;
    let wall_start = Instant::now();

    runtime.block_on(async {
        let mut consumers = Vec::with_capacity(threads);
        let mut producers = Vec::with_capacity(threads);

        for worker_id in 0..threads {
            let (tx, mut rx) = tokio::sync::mpsc::channel::<Payload>(CHANNEL_CAP);
            let pages = Arc::clone(pages);
            let propfind_body = Arc::clone(propfind_body);
            let nodes = Arc::clone(nodes);

            // Dedicated OS producer thread guarantees cross-thread free on Tokio worker threads.
            producers.push(std::thread::spawn(move || -> Result<()> {
                for step in 0..items_per_thread {
                    let page = &pages[(worker_id + step) % pages.len()];
                    let analysis = fvoci_analyzer::analyze(page);
                    let xml_chunks = encode_propfind_depth1(&propfind_body, &nodes)?;
                    let payload = Payload {
                        analysis,
                        xml_chunks,
                    };
                    if tx.blocking_send(payload).is_err() {
                        break;
                    }
                }
                Ok(())
            }));

            consumers.push(tokio::spawn(async move {
                let mut checksum = 0_usize;
                while let Some(payload) = rx.recv().await {
                    checksum = checksum.wrapping_add(payload.analysis.best.as_str().len());
                    checksum = checksum.wrapping_add(payload.analysis.added.as_str().len());
                    for chunk in &payload.xml_chunks {
                        checksum = checksum.wrapping_add(chunk.len());
                    }
                    drop(payload);
                }
                black_box(checksum)
            }));
        }

        for p in producers {
            p.join()
                .map_err(|_| anyhow::anyhow!("cross-thread producer panicked"))??;
        }
        for c in consumers {
            black_box(c.await?);
        }
        Ok::<(), anyhow::Error>(())
    })?;

    let wall_ms = wall_start.elapsed().as_secs_f64() * 1_000.0;
    let cpu_after = crate::proc_mem::CpuUsage::now()?;
    let (cpu_user_ms, cpu_sys_ms, cpu_total_ms) = cpu_after.delta_ms(cpu_before);
    let items_per_sec = total_items as f64 / (wall_ms / 1_000.0);

    Ok(CrossThreadPoint {
        threads,
        total_items,
        wall_ms,
        cpu_user_ms,
        cpu_sys_ms,
        cpu_total_ms,
        items_per_sec,
        scaling_vs_1t: 1.0,
    })
}

struct DavFixture {
    href: Href,
    display: String,
    etag: EntityTag,
    size: u64,
    content_type: String,
    created: HttpTime,
    modified: HttpTime,
    dead_props: Vec<String>,
}

fn build_propfind_request() -> Vec<u8> {
    br#"<?xml version="1.0" encoding="utf-8"?>
<D:propfind xmlns:D="DAV:"><D:allprop/></D:propfind>"#
        .to_vec()
}

fn build_dav_fixtures() -> Result<Vec<DavFixture>> {
    let ts = jiff::Timestamp::from_second(1_770_000_000)?;
    let created = HttpTime::try_from(ts)?;
    let modified = HttpTime::try_from(jiff::Timestamp::from_second(1_770_086_400)?)?;
    let mut out = Vec::with_capacity(PROPFIND_CHILDREN);
    for i in 0..PROPFIND_CHILDREN {
        let name = format!("연구-보고서-{i:03}.pdf");
        let href = Href::resource(["dav", "w", "0195a000-0000-7000-8000-000000000001", &name])?;
        let etag = EntityTag::strong(&format!("sha256-deadbeef{i:08x}"))?;
        out.push(DavFixture {
            href,
            display: name,
            etag,
            size: 65_536 + u64::try_from(i).expect("64 children fit in u64") * 4_096,
            content_type: "application/pdf".to_owned(),
            created,
            modified,
            dead_props: vec![
                format!("<Z:citekey xmlns:Z=\"urn:fvoci:zotero\">kim2026paper{i:03}</Z:citekey>"),
                "<Z:status xmlns:Z=\"urn:fvoci:zotero\">indexed</Z:status>".to_owned(),
            ],
        });
    }
    Ok(out)
}

fn encode_propfind_depth1(request_body: &[u8], nodes: &[DavFixture]) -> Result<Vec<Bytes>> {
    let asked = Propfind::parse(request_body)?;
    let mut chunks = Vec::with_capacity(nodes.len() + 2);
    chunks.push(Bytes::from_static(MULTISTATUS_OPEN));

    for node in nodes {
        let parsed_dead = node
            .dead_props
            .iter()
            .map(|xml| Property::from_xml(xml))
            .collect::<Result<Vec<Property>, _>>()?;
        let mut results = Vec::with_capacity(12);
        if matches!(asked, Propfind::AllProp { .. }) {
            for live_name in LiveName::ALL.into_iter().filter(|n| n.is_in_allprop()) {
                let prop = match live_name {
                    LiveName::CreationDate => Some(LiveProperty::CreationDate(node.created)),
                    LiveName::DisplayName => Some(LiveProperty::DisplayName(&node.display)),
                    LiveName::GetContentLength => Some(LiveProperty::GetContentLength(node.size)),
                    LiveName::GetContentType => {
                        Some(LiveProperty::GetContentType(&node.content_type))
                    }
                    LiveName::GetEtag => Some(LiveProperty::GetEtag(&node.etag)),
                    LiveName::GetLastModified => Some(LiveProperty::GetLastModified(node.modified)),
                    LiveName::LockDiscovery => Some(LiveProperty::LockDiscovery(&[])),
                    LiveName::ResourceType => {
                        Some(LiveProperty::ResourceType(ResourceKind::Resource))
                    }
                    LiveName::SupportedLock => Some(LiveProperty::SupportedLock),
                    LiveName::QuotaUsedBytes | LiveName::QuotaAvailableBytes => None,
                };
                if let Some(val) = prop {
                    results.push(PropResult {
                        prop: Prop::Live(val),
                        status: Status::Ok,
                        error: None,
                    });
                }
            }
            for dead in &parsed_dead {
                results.push(PropResult {
                    prop: Prop::Dead(dead),
                    status: Status::Ok,
                    error: None,
                });
            }
        }
        let encoded = encode_properties_response(&node.href, &results)?;
        chunks.push(Bytes::from(encoded));
    }

    chunks.push(Bytes::from_static(MULTISTATUS_CLOSE));
    Ok(chunks)
}

fn build_sample_pages() -> Vec<String> {
    let base = "분산 협업 보드 서버는 한국어 형태소 분석기와 전문 검색 색인을 사용하여 \
        문서와 카드의 본문을 빠르게 찾아냅니다. PostgreSQL tsvector와 WebDAV PROPFIND \
        응답 스트리밍을 동시에 처리하면서 메모리 파편화를 최소화해야 합니다. \
        Architecture review for fvoci-server v0.1.0: getBoardSnapshot, encode_properties_response, \
        and analyze_query handle concurrent UTF-8 normalization (NFC) and compound noun decomposition \
        such as 보고서작성, 협력사관리, 메모리할당기벤치마크 across multiple Tokio worker threads. ";
    (0..8)
        .map(|i| {
            let mut page = String::with_capacity(2_400);
            for j in 0..5 {
                page.push_str(base);
                page.push_str(&format!("Section {i}.{j}: 작업카드-{i}{j} 검토 완료.\n"));
            }
            page
        })
        .collect()
}
