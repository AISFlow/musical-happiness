//! TEAM Project starter template (sprint/kanban board + ADR decisions & runbook wiki).

use fvoci_model::{
    Block, CardPropertyDefinition, Container, ContainerKind, ContainersAndBlocks, DoneWhen,
    JsonMap, PropertyColor, PropertyType, new_id, order_between, spread_view_orders,
};
use serde_json::Value;

use super::{
    KitContext, StarterKitSpec, board_view, make_card, make_page, multi_prop, pick, prose,
    select_prop, table_view,
};

pub(super) fn build_team_project(ctx: KitContext<'_>) -> StarterKitSpec {
    let (board, mut blocks) = build_sprint_board(ctx);
    let (wiki, wiki_pages) = build_team_wiki(ctx);
    blocks.extend(wiki_pages);
    StarterKitSpec {
        kit: ContainersAndBlocks {
            containers: vec![board, wiki],
            blocks,
        },
        form: None,
    }
}

fn build_sprint_board(ctx: KitContext<'_>) -> (Container, Vec<Block>) {
    let ko = ctx.language;
    let status = select_prop(
        pick(ko, "상태", "Status"),
        &[
            (pick(ko, "백로그", "Backlog"), PropertyColor::Gray),
            (pick(ko, "진행 중", "In Progress"), PropertyColor::Blue),
            (pick(ko, "리뷰", "Review"), PropertyColor::Yellow),
            (pick(ko, "완료", "Done"), PropertyColor::Green),
        ],
    );
    let priority = select_prop(
        pick(ko, "우선순위", "Priority"),
        &[
            (pick(ko, "높음", "High"), PropertyColor::Red),
            (pick(ko, "보통", "Medium"), PropertyColor::Orange),
            (pick(ko, "낮음", "Low"), PropertyColor::Blue),
        ],
    );
    let due = CardPropertyDefinition::new(
        new_id(),
        pick(ko, "목표일", "Target Date"),
        PropertyType::Date,
    );
    let area = multi_prop(
        pick(ko, "영역", "Area"),
        &[
            (pick(ko, "백엔드", "Backend"), PropertyColor::Purple),
            (pick(ko, "프론트엔드", "Frontend"), PropertyColor::Blue),
            (pick(ko, "운영", "Ops"), PropertyColor::Green),
        ],
    );
    let status_ids: Vec<String> = status.options.iter().map(|o| o.id.clone()).collect();
    let shown = vec![priority.id.clone(), due.id.clone(), area.id.clone()];
    let board_id = new_id();
    let board = Container {
        id: board_id.clone(),
        workspace_id: ctx.workspace_id.to_owned(),
        visibility: ctx.visibility,
        kind: ContainerKind::Board,
        title: pick(ko, "팀 프로젝트 스프린트 보드", "TEAM Project Sprint Board").to_owned(),
        description: pick(
            ko,
            "스프린트 작업, 우선순위, 마일스톤을 칸반과 표 보기로 추적합니다.",
            "Track sprint tasks, priorities, and release milestones across Kanban and Table views.",
        )
        .to_owned(),
        card_properties: vec![status.clone(), priority.clone(), due.clone(), area.clone()],
        due_date_property_id: Some(due.id),
        done_when: Some(DoneWhen {
            property_id: status.id.clone(),
            option_ids: status_ids.get(3).cloned().into_iter().collect(),
        }),
        created_by: ctx.user_id.to_owned(),
        modified_by: ctx.user_id.to_owned(),
        updated_at: ctx.now,
        ..Container::default()
    };

    let mut blocks = vec![
        board_view(
            &board_id,
            pick(ko, "스프린트 보드", "Sprint Board"),
            &status.id,
            &status_ids,
            &shown,
        ),
        table_view(&board_id, pick(ko, "작업 목록", "Task Table"), &shown),
    ];
    blocks.extend(build_sprint_cards(
        ctx,
        &board_id,
        &status.id,
        &status_ids,
        &priority,
        &area,
    ));
    (board, blocks)
}

fn build_sprint_cards(
    ctx: KitContext<'_>,
    board_id: &str,
    status_id: &str,
    status_ids: &[String],
    priority: &CardPropertyDefinition,
    area: &CardPropertyDefinition,
) -> Vec<Block> {
    let ko = ctx.language;
    let cards = [
        (
            pick(
                ko,
                "초기 아키텍처 ADR 작성",
                "Author Initial Architecture ADR",
            ),
            status_ids.get(3),
            priority.options.first().map(|o| &o.id),
            area.options.first().map(|o| &o.id),
        ),
        (
            pick(
                ko,
                "핵심 워크플로 구현 및 테스트",
                "Implement Core Workflow & Tests",
            ),
            status_ids.get(1),
            priority.options.first().map(|o| &o.id),
            area.options.get(1).map(|o| &o.id),
        ),
        (
            pick(
                ko,
                "배포 점검 및 장애 대응 런북 검증",
                "Verify Release Checklist & Runbook",
            ),
            status_ids.first(),
            priority.options.get(1).map(|o| &o.id),
            area.options.get(2).map(|o| &o.id),
        ),
    ];
    let note = pick(
        ko,
        "인수 기준과 관련 ADR 위키 페이지를 연결하세요.",
        "Link acceptance criteria and relevant ADR pages here.",
    );
    cards
        .into_iter()
        .zip(spread_view_orders(3))
        .map(|((title, st, pr, ar), order)| {
            let mut props = JsonMap::new();
            if let Some(st) = st {
                props.insert(status_id.to_owned(), Value::String(st.clone()));
            }
            if let Some(pr) = pr {
                props.insert(priority.id.clone(), Value::String(pr.clone()));
            }
            if let Some(ar) = ar {
                props.insert(
                    area.id.clone(),
                    Value::Array(vec![Value::String(ar.clone())]),
                );
            }
            make_card(board_id, title, order, props, prose(title, &[note]), ctx)
        })
        .collect()
}

fn build_team_wiki(ctx: KitContext<'_>) -> (Container, Vec<Block>) {
    let ko = ctx.language;
    let wiki_id = new_id();
    let wiki = Container {
        id: wiki_id.clone(),
        workspace_id: ctx.workspace_id.to_owned(),
        visibility: ctx.visibility,
        kind: ContainerKind::Wiki,
        title: pick(
            ko,
            "의사결정(ADR) · 런북 위키",
            "TEAM Decisions & Runbook Wiki",
        )
        .to_owned(),
        description: pick(
            ko,
            "프로젝트 의사결정 기록(ADR)과 운영·장애 대응 런북을 관리합니다.",
            "Centralize Architecture Decision Records (ADRs) and operations/incident runbooks.",
        )
        .to_owned(),
        created_by: ctx.user_id.to_owned(),
        modified_by: ctx.user_id.to_owned(),
        updated_at: ctx.now,
        ..Container::default()
    };
    let o1 = order_between(None, None).unwrap_or_else(|_| "V".to_owned());
    let o2 = order_between(Some(&o1), None).unwrap_or_else(|_| "n".to_owned());
    let adr_root = make_page(
        &wiki_id,
        "",
        pick(
            ko,
            "아키텍처 의사결정 기록 (ADR)",
            "Architecture Decision Records (ADR)",
        ),
        &o1,
        prose(
            pick(ko, "의사결정 기록 원칙", "ADR Process"),
            &[pick(
                ko,
                "배경, 검토 대안, 결정 사항, 결과와 트레이드오프를 기록합니다.",
                "Record context, alternatives considered, final decision, and consequences.",
            )],
        ),
        ctx,
    );
    let adr_001 = make_page(
        &wiki_id,
        &adr_root.id,
        pick(
            ko,
            "ADR-001: 초기 시스템 설계",
            "ADR-001: Initial System Design",
        ),
        &o1,
        prose(
            pick(ko, "결정 요약", "Decision Summary"),
            &[pick(
                ko,
                "핵심 모듈 경계와 배포 검증 기준을 합의했습니다.",
                "Agreed on module boundaries, data ownership, and verification gates.",
            )],
        ),
        ctx,
    );
    let runbook = make_page(
        &wiki_id,
        "",
        pick(
            ko,
            "운영 및 장애 대응 런북",
            "Operations & Incident Runbook",
        ),
        &o2,
        prose(
            pick(ko, "장애 대응 절차", "Incident Response"),
            &[pick(
                ko,
                "탐지 -> 영향 범위 확인 -> 완화 조치 -> 사후 회고 순으로 대응합니다.",
                "Follow Detect -> Triage -> Mitigate -> Postmortem with clear incident owners.",
            )],
        ),
        ctx,
    );
    (wiki, vec![adr_root, adr_001, runbook])
}
