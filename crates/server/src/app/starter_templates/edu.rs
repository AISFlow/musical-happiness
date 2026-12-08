//! EDU Lab Seminar starter template (seminar schedule board + lab wiki & reading group).

use fvoci_model::{
    Block, CardPropertyDefinition, Container, ContainerKind, ContainersAndBlocks, DoneWhen,
    JsonMap, PropertyColor, PropertyType, new_id, order_between, spread_view_orders,
};
use serde_json::Value;

use super::{
    KitContext, StarterKitSpec, board_view, make_card, make_page, multi_prop, pick, prose,
    select_prop, table_view,
};

pub(super) fn build_edu_lab_seminar(ctx: KitContext<'_>) -> StarterKitSpec {
    let (board, mut blocks) = build_seminar_board(ctx);
    let (wiki, wiki_pages) = build_lab_wiki(ctx);
    blocks.extend(wiki_pages);
    StarterKitSpec {
        kit: ContainersAndBlocks {
            containers: vec![board, wiki],
            blocks,
        },
        form: None,
    }
}

fn build_seminar_board(ctx: KitContext<'_>) -> (Container, Vec<Block>) {
    let ko = ctx.language;
    let stage = select_prop(
        pick(ko, "진행 상태", "Stage"),
        &[
            (pick(ko, "예정", "Upcoming"), PropertyColor::Blue),
            (pick(ko, "발표 준비", "Preparing"), PropertyColor::Yellow),
            (pick(ko, "완료", "Completed"), PropertyColor::Green),
        ],
    );
    let date_prop = CardPropertyDefinition::new(
        new_id(),
        pick(ko, "발표일", "Seminar Date"),
        PropertyType::Date,
    );
    let track = multi_prop(
        pick(ko, "주제 분류", "Track"),
        &[
            (
                pick(ko, "논문 리뷰", "Paper Reading"),
                PropertyColor::Purple,
            ),
            (pick(ko, "실험 공유", "Lab Update"), PropertyColor::Orange),
            (pick(ko, "방법론", "Methods"), PropertyColor::Pink),
        ],
    );
    let paper_url = CardPropertyDefinition::new(
        new_id(),
        pick(ko, "논문 링크", "Paper URL"),
        PropertyType::Url,
    );
    let stage_ids: Vec<String> = stage.options.iter().map(|o| o.id.clone()).collect();
    let shown = vec![date_prop.id.clone(), track.id.clone(), paper_url.id.clone()];
    let board_id = new_id();
    let board = Container {
        id: board_id.clone(),
        workspace_id: ctx.workspace_id.to_owned(),
        visibility: ctx.visibility,
        kind: ContainerKind::Board,
        title: pick(ko, "연구실 세미나 일정", "EDU Lab Seminar Schedule").to_owned(),
        description: pick(
            ko,
            "주차별 연구실 세미나 발표 일정과 논문 리딩그룹을 관리합니다.",
            "Track weekly lab seminars, paper reading groups, and methodology talks.",
        )
        .to_owned(),
        card_properties: vec![stage.clone(), date_prop.clone(), track.clone(), paper_url],
        due_date_property_id: Some(date_prop.id),
        done_when: Some(DoneWhen {
            property_id: stage.id.clone(),
            option_ids: stage_ids.get(2).cloned().into_iter().collect(),
        }),
        created_by: ctx.user_id.to_owned(),
        modified_by: ctx.user_id.to_owned(),
        updated_at: ctx.now,
        ..Container::default()
    };

    let mut blocks = vec![
        board_view(
            &board_id,
            pick(ko, "보드", "Board"),
            &stage.id,
            &stage_ids,
            &shown,
        ),
        table_view(&board_id, pick(ko, "표", "Table"), &shown),
    ];
    blocks.extend(build_seminar_cards(
        ctx, &board_id, &stage.id, &stage_ids, &track,
    ));
    (board, blocks)
}

fn build_seminar_cards(
    ctx: KitContext<'_>,
    board_id: &str,
    stage_id: &str,
    stage_ids: &[String],
    track: &CardPropertyDefinition,
) -> Vec<Block> {
    let ko = ctx.language;
    let cards = [
        (
            pick(
                ko,
                "1주차: 학기 킥오프 및 논문 선정",
                "Week 1: Semester Kickoff & Paper Selection",
            ),
            stage_ids.get(2),
            track.options.first().map(|o| &o.id),
            pick(
                ko,
                "학기 연구 목표와 발표 순서를 확정하고 리딩 리스트를 정리합니다.",
                "Align semester research goals, presenter rotation, and reading list.",
            ),
        ),
        (
            pick(
                ko,
                "2주차: 핵심 논문 리딩 세미나",
                "Week 2: Core Paper Reading Seminar",
            ),
            stage_ids.get(1),
            track.options.first().map(|o| &o.id),
            pick(
                ko,
                "배경·실험 설계·한계점을 중심으로 발표 자료와 토론 질문을 준비합니다.",
                "Prepare slides and discussion prompts covering motivation, design, and limitations.",
            ),
        ),
        (
            pick(
                ko,
                "3주차: 중간 실험 결과 공유",
                "Week 3: Experimental Progress Review",
            ),
            stage_ids.first(),
            track.options.get(1).map(|o| &o.id),
            pick(
                ko,
                "데이터 파이프라인 검증 결과와 재현성 체크리스트를 공유합니다.",
                "Share preliminary data validation and reproducibility notes.",
            ),
        ),
    ];
    cards
        .into_iter()
        .zip(spread_view_orders(3))
        .map(|((title, st, tr, summary), order)| {
            let mut props = JsonMap::new();
            if let Some(st) = st {
                props.insert(stage_id.to_owned(), Value::String(st.clone()));
            }
            if let Some(tr) = tr {
                props.insert(
                    track.id.clone(),
                    Value::Array(vec![Value::String(tr.clone())]),
                );
            }
            make_card(board_id, title, order, props, prose(title, &[summary]), ctx)
        })
        .collect()
}

fn build_lab_wiki(ctx: KitContext<'_>) -> (Container, Vec<Block>) {
    let ko = ctx.language;
    let wiki_id = new_id();
    let wiki = Container {
        id: wiki_id.clone(),
        workspace_id: ctx.workspace_id.to_owned(),
        visibility: ctx.visibility,
        kind: ContainerKind::Wiki,
        title: pick(ko, "연구실 위키 · 리딩그룹", "EDU Lab Wiki & Reading Group").to_owned(),
        description: pick(
            ko,
            "연구실 온보딩, 연구노트 작성 규칙, 리딩그룹 아카이브를 보관합니다.",
            "Lab onboarding handbook, ELN guidelines, and reading-group notes.",
        )
        .to_owned(),
        created_by: ctx.user_id.to_owned(),
        modified_by: ctx.user_id.to_owned(),
        updated_at: ctx.now,
        ..Container::default()
    };
    let o1 = order_between(None, None).unwrap_or_else(|_| "V".to_owned());
    let o2 = order_between(Some(&o1), None).unwrap_or_else(|_| "n".to_owned());
    let handbook = make_page(
        &wiki_id,
        "",
        pick(ko, "연구실 핸드북 및 온보딩", "Lab Handbook & Onboarding"),
        &o1,
        prose(
            pick(ko, "연구실 운영 원칙", "Lab Operations"),
            &[pick(
                ko,
                "세미나 발표 48시간 전까지 논문 링크와 요약 노트를 공유합니다.",
                "Share paper links and reading notes 48 hours before each seminar.",
            )],
        ),
        ctx,
    );
    let eln_guide = make_page(
        &wiki_id,
        &handbook.id,
        pick(
            ko,
            "연구노트(ELN) 시점 봉인 가이드",
            "ELN Revision Sealing Guide",
        ),
        &o1,
        prose(
            pick(
                ko,
                "연구노트 기록 및 점검자 확인",
                "Research Notebook & PI Sign-Off",
            ),
            &[pick(
                ko,
                "중요 실험 프로토콜과 분석 리비전은 SHA-256 시점 봉인 후 PI 점검자 확인을 기록합니다.",
                "Seal key experimental protocols with SHA-256 timestamps and request PI counter-sign.",
            )],
        ),
        ctx,
    );
    let reading = make_page(
        &wiki_id,
        "",
        pick(ko, "리딩그룹 논문 아카이브", "Reading Group Archive"),
        &o2,
        prose(
            pick(ko, "논문 리뷰 템플릿", "Paper Review Template"),
            &[pick(
                ko,
                "연구 질문, 핵심 방법론, 주요 실험 결과, 우리 연구실 적용점을 항목별로 정리합니다.",
                "Capture research question, methodology, key results, and takeaways for the lab.",
            )],
        ),
        ctx,
    );
    (wiki, vec![handbook, eln_guide, reading])
}
