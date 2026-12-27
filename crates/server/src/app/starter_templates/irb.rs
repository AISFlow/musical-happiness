//! IRB Participant Recruitment & Immutable Consent Form starter template.

use std::collections::BTreeMap;

use fvoci_model::{
    Block, BoardForm, BoardFormSettings, CardPropertyDefinition, Container, ContainerKind,
    ContainersAndBlocks, DoneWhen, FormField, JsonMap, PropertyColor, PropertyType, new_id,
    order_between,
};
use serde_json::Value;

use crate::app::language::Language;
use crate::auth::secret::new_secret;

use super::{
    KitContext, StarterKitSpec, board_view, make_card, make_page, pick, prose, select_prop,
    table_view,
};

struct IrbProps {
    status: CardPropertyDefinition,
    slot: CardPropertyDefinition,
    adult: CardPropertyDefinition,
    notes: CardPropertyDefinition,
}

pub(super) fn build_irb_recruitment(ctx: KitContext<'_>) -> StarterKitSpec {
    let props = build_irb_props(ctx.language);
    let (board, mut blocks) = build_irb_board(ctx, &props);
    let form = build_irb_form(ctx, &board.id, &props);
    let (wiki, wiki_pages) = build_irb_wiki(ctx);
    blocks.extend(wiki_pages);
    StarterKitSpec {
        kit: ContainersAndBlocks {
            containers: vec![board, wiki],
            blocks,
        },
        form: Some(form),
    }
}

fn build_irb_props(ko: Language) -> IrbProps {
    IrbProps {
        status: select_prop(
            pick(ko, "스크리닝 상태", "Screening Status"),
            &[
                (
                    pick(ko, "신규 신청", "New Application"),
                    PropertyColor::Blue,
                ),
                (
                    pick(ko, "적합성 검토", "Eligibility Review"),
                    PropertyColor::Yellow,
                ),
                (pick(ko, "일정 확정", "Scheduled"), PropertyColor::Purple),
                (pick(ko, "참여 완료", "Completed"), PropertyColor::Green),
                (pick(ko, "제외", "Excluded"), PropertyColor::Gray),
            ],
        ),
        slot: select_prop(
            pick(ko, "희망 참여 시간대", "Preferred Session"),
            &[
                (
                    pick(ko, "평일 오전", "Weekday Morning"),
                    PropertyColor::Blue,
                ),
                (
                    pick(ko, "평일 오후", "Weekday Afternoon"),
                    PropertyColor::Orange,
                ),
                (pick(ko, "주말", "Weekend"), PropertyColor::Green),
            ],
        ),
        adult: CardPropertyDefinition::new(
            new_id(),
            pick(ko, "만 18세 이상 확인", "Age 18+ Confirmed"),
            PropertyType::Checkbox,
        ),
        notes: CardPropertyDefinition::new(
            new_id(),
            pick(ko, "스크리닝 응답 (비식별)", "Non-PII Screening Notes"),
            PropertyType::Text,
        ),
    }
}

fn build_irb_board(ctx: KitContext<'_>, p: &IrbProps) -> (Container, Vec<Block>) {
    let ko = ctx.language;
    let status_ids: Vec<String> = p.status.options.iter().map(|o| o.id.clone()).collect();
    let shown = vec![p.slot.id.clone(), p.adult.id.clone(), p.notes.id.clone()];
    let board_id = new_id();
    let board = Container {
        id: board_id.clone(),
        workspace_id: ctx.workspace_id.to_owned(),
        visibility: ctx.visibility,
        kind: ContainerKind::Board,
        title: pick(ko, "IRB 연구 참여자 스크리닝", "IRB Participant Screening").to_owned(),
        description: pick(
            ko,
            "불필요한 개인정보(실명·주민번호·연락처)를 수집하지 않고 익명 코드와 불변 동의서 스냅샷으로 참여자를 스크리닝합니다.",
            "Screen university IRB study participants without unnecessary PII, backed by immutable consent snapshots.",
        )
        .to_owned(),
        card_properties: vec![
            p.status.clone(),
            p.slot.clone(),
            p.adult.clone(),
            p.notes.clone(),
        ],
        done_when: Some(DoneWhen {
            property_id: p.status.id.clone(),
            option_ids: status_ids.get(3).cloned().into_iter().collect(),
        }),
        created_by: ctx.user_id.to_owned(),
        modified_by: ctx.user_id.to_owned(),
        updated_at: ctx.now,
        ..Container::default()
    };

    let mut sample_props = JsonMap::new();
    if let Some(first_status) = status_ids.first() {
        sample_props.insert(p.status.id.clone(), Value::String(first_status.clone()));
    }
    if let Some(first_slot) = p.slot.options.first() {
        sample_props.insert(p.slot.id.clone(), Value::String(first_slot.id.clone()));
    }
    sample_props.insert(p.adult.id.clone(), Value::String("true".to_owned()));
    let blocks = vec![
        board_view(
            &board_id,
            pick(ko, "보드", "Board"),
            &p.status.id,
            &status_ids,
            &shown,
        ),
        table_view(&board_id, pick(ko, "표", "Table"), &shown),
        make_card(
            &board_id,
            pick(
                ko,
                "예시 참여자 코드 (P-001)",
                "Sample Participant Code (P-001)",
            ),
            "V".to_owned(),
            sample_props,
            prose(
                pick(ko, "익명 스크리닝 안내", "Anonymized Screening Note"),
                &[pick(
                    ko,
                    "연결된 IRB 모집 폼 제출 시 동의서 원문과 SHA-256 해시가 board_form_consents에 불변 저장됩니다.",
                    "Submissions from the linked IRB intake form snapshot the exact consent text and SHA-256 digest immutably.",
                )],
            ),
            ctx,
        ),
    ];
    (board, blocks)
}

fn build_irb_form(ctx: KitContext<'_>, board_id: &str, p: &IrbProps) -> BoardForm {
    let ko = ctx.language;
    let mut defaults = JsonMap::new();
    if let Some(first_status) = p.status.options.first() {
        defaults.insert(p.status.id.clone(), Value::String(first_status.id.clone()));
    }
    let consent_text = pick(
        ko,
        "[IRB 연구 참여 동의서]\n1. 본 연구 참여는 전적으로 자발적이며, 참여자는 언제든지 불이익 없이 동의를 철회할 수 있습니다.\n2. 개인정보 최소화 원칙에 따라 본 스크리닝 양식은 실명, 주민등록번호, 상세 주소 등 불필요한 개인식별정보를 수집하지 않습니다.\n3. 제출 시점의 본 동의서 원문과 해시는 감사 추적을 위해 변경 불가 기록으로 보존됩니다.",
        "[IRB Informed Consent for Research Screening]\n1. Participation in this study is completely voluntary and you may withdraw at any time without penalty.\n2. Following PII minimization principles, do not enter your legal name, government ID, or unnecessary personal contact details on this screening form.\n3. The exact consent wording shown here and its SHA-256 digest are recorded immutably upon submission for IRB audit compliance.",
    )
    .to_owned();
    BoardForm {
        id: new_id(),
        board_id: board_id.to_owned(),
        token: new_secret(),
        settings: BoardFormSettings {
            title: pick(ko, "IRB 연구 참여자 모집 및 동의서", "IRB Recruitment & Informed Consent")
                .to_owned(),
            description: pick(
                ko,
                "연구 참여 적합성 확인을 위한 비식별 스크리닝 양식입니다. 실명을 입력하지 마세요.",
                "PII-minimized screening form for IRB study recruitment. Do not enter your legal name.",
            )
            .to_owned(),
            // Takes no submission until the researcher has made the boilerplate consent
            // the wording the IRB approved, and turns it on.
            enabled: false,
            submit_label: pick(ko, "동의 및 신청 제출", "Consent & Submit").to_owned(),
            thank_you_message: pick(
                ko,
                "연구 참여 신청과 동의 기록이 안전하게 접수되었습니다.",
                "Your screening response and immutable consent record have been received.",
            )
            .to_owned(),
            title_field_label: pick(
                ko,
                "익명 참여자 별칭/코드 (실명 금지)",
                "Anonymized Participant Alias / Code (no real name)",
            )
            .to_owned(),
            fields: vec![
                FormField {
                    property_id: p.slot.id.clone(),
                    label: p.slot.name.clone(),
                    help_text: String::new(),
                    required: true,
                    ..FormField::default()
                },
                FormField {
                    property_id: p.adult.id.clone(),
                    label: p.adult.name.clone(),
                    help_text: pick(
                        ko,
                        "만 18세 이상인 경우 체크해 주세요.",
                        "Check to confirm you are 18 years or older.",
                    )
                    .to_owned(),
                    required: true,
                    ..FormField::default()
                },
                FormField {
                    property_id: p.notes.id.clone(),
                    label: p.notes.name.clone(),
                    help_text: pick(
                        ko,
                        "참여 가능 조건 관련 참고사항만 입력하고 개인식별정보는 제외해 주세요.",
                        "Share eligibility notes only; exclude any personally identifiable information.",
                    )
                    .to_owned(),
                    required: false,
                    ..FormField::default()
                },
            ],
            default_properties: defaults,
            consent_required: true,
            consent_text,
            random_assignment: None,
        },
        assignment_counts: BTreeMap::new(),
        submission_count: 0,
        created_by: ctx.user_id.to_owned(),
        created_at: ctx.now,
        updated_at: ctx.now,
    }
}

fn build_irb_wiki(ctx: KitContext<'_>) -> (Container, Vec<Block>) {
    let ko = ctx.language;
    let wiki_id = new_id();
    let wiki = Container {
        id: wiki_id.clone(),
        workspace_id: ctx.workspace_id.to_owned(),
        visibility: ctx.visibility,
        kind: ContainerKind::Wiki,
        title: pick(
            ko,
            "IRB 프로토콜 및 동의서 가이드",
            "IRB Protocol & Consent Guide",
        )
        .to_owned(),
        description: pick(
            ko,
            "IRB 승인 프로토콜 요약, 개인정보 최소화 체크리스트, 동의서 개정 절차를 기록합니다.",
            "IRB study protocol summary, PII minimization checklist, and consent revision policy.",
        )
        .to_owned(),
        created_by: ctx.user_id.to_owned(),
        modified_by: ctx.user_id.to_owned(),
        updated_at: ctx.now,
        ..Container::default()
    };
    let o1 = order_between(None, None).unwrap_or_else(|_| "V".to_owned());
    let o2 = order_between(Some(&o1), None).unwrap_or_else(|_| "n".to_owned());
    let protocol_page = make_page(
        &wiki_id,
        "",
        pick(ko, "IRB 연구 프로토콜 요약", "IRB Protocol Summary"),
        &o1,
        prose(
            pick(
                ko,
                "승인 번호 및 참여 기준",
                "Approval Reference & Eligibility",
            ),
            &[pick(
                ko,
                "연구 승인 번호, 목표 참여자 수, 포함/제외 기준을 이 페이지에 기록하고 시점 봉인하세요.",
                "Document IRB approval number, target enrollment, and inclusion/exclusion criteria here.",
            )],
        ),
        ctx,
    );
    let pii_page = make_page(
        &wiki_id,
        &protocol_page.id,
        pick(
            ko,
            "개인정보 최소화 체크리스트",
            "PII Minimization Checklist",
        ),
        &o1,
        prose(
            pick(ko, "비식별 수집 원칙", "De-Identification Rules"),
            &[pick(
                ko,
                "동의서 문구를 변경하면 기존 열린 폼은 409 consent_changed로 보호되어 새 문구 재동의를 요구합니다.",
                "Editing consent wording triggers 409 consent_changed protection so stale forms cannot submit under outdated wording.",
            )],
        ),
        ctx,
    );
    let audit_page = make_page(
        &wiki_id,
        "",
        pick(
            ko,
            "동의서 보관 및 파기 절차",
            "Consent Retention & Erasure Policy",
        ),
        &o2,
        prose(
            pick(ko, "감사 추적 및 법정 파기", "Audit Trail & Retention"),
            &[pick(
                ko,
                "각 카드의 동의 스냅샷을 검토하고 연구 종료 후 IRB 규정에 따라 보관·파기합니다.",
                "Review per-card immutable consent snapshots and follow IRB retention/destruction schedules.",
            )],
        ),
        ctx,
    );
    (wiki, vec![protocol_page, pii_page, audit_page])
}
