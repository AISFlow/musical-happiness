/**
 * Deterministic in-memory stubs for board automations, board intake forms,
 * office-hours booking pages, and workspace starter templates used by
 * `Screens/05 Dialogs & Panels` (and reused by `Screens/06` public forms/bookings).
 */
import { createBoard, type Container } from '$lib/logic/wire.ts';
import type {
  Automation,
  AutomationPatch,
  AutomationRun,
  AutomationSettings,
  BoardAutomations,
  DryRunRule,
} from '$lib/state/board-automation-types.ts';
import type {
  BoardForm,
  BoardFormPatch,
  BoardForms,
  BoardFormSettings,
} from '$lib/state/board-form-types.ts';
import type {
  BookedSlot,
  BookingPage,
  BookingPageSettings,
  Bookings,
} from '$lib/state/booking-types.ts';
import { memberOf } from '$lib/state/memory/backend.ts';
import type { World } from '$lib/state/memory/world.ts';

import { STORY_NOW } from '../fixtures.ts';
import {
  bi,
  STORY_BOARD_ID,
  STORY_CARD_IDS,
  STORY_MEMBER_MINJUN_ID,
  STORY_READER_ID,
  STORY_TEAM_WS_ID,
  type StoryLocaleCode,
} from './ids.ts';

const HOUR = 3_600_000;
const DAY = 86_400_000;

export function seedStoryAutomations(locale: StoryLocaleCode): Automation[] {
  return [
    {
      id: 'auto-rule-p0-escalate',
      boardId: STORY_BOARD_ID,
      name: bi(
        locale,
        'Move P0 cards to In progress and notify owner',
        'P0 카드를 진행 중으로 옮기고 담당자에게 알리기',
      ),
      enabled: true,
      ownerId: STORY_READER_ID,
      createdBy: STORY_READER_ID,
      createdAt: STORY_NOW - 10 * DAY,
      updatedAt: STORY_NOW - 2 * DAY,
      timeZone: 'Asia/Seoul',
      trigger: { type: 'propertyChanged', propertyId: 'priority', to: 'p0' },
      conditions: [{ type: 'isTopLevel' }],
      actions: [
        { type: 'moveToColumn', propertyId: 'status', optionId: 'progress' },
        { type: 'notifyUsers', assignees: true },
      ],
    },
    {
      id: 'auto-rule-form-triage',
      boardId: STORY_BOARD_ID,
      name: bi(
        locale,
        'Comment triage checklist on intake submissions',
        '신청 폼 접수 카드에 검토 체크리스트 남기기',
      ),
      enabled: true,
      ownerId: STORY_READER_ID,
      createdBy: STORY_MEMBER_MINJUN_ID,
      createdAt: STORY_NOW - 7 * DAY,
      updatedAt: STORY_NOW - DAY,
      timeZone: 'Asia/Seoul',
      trigger: { type: 'cardCreated', from: 'form' },
      conditions: [{ type: 'propertyEmpty', propertyId: 'owner' }],
      actions: [
        { type: 'addAssignee', propertyId: 'owner', userId: STORY_READER_ID },
        {
          type: 'addComment',
          text: bi(
            locale,
            'Triaged automatically from the FVOCI intake form.',
            'FVOCI 신청 폼에서 접수되어 자동으로 분류되었습니다.',
          ),
        },
      ],
    },
    {
      id: 'auto-rule-due-reminder',
      boardId: STORY_BOARD_ID,
      name: bi(locale, 'Notify owner when due date arrives', '마감일 도달 시 담당자에게 알림'),
      enabled: false,
      ownerId: STORY_READER_ID,
      createdBy: STORY_READER_ID,
      createdAt: STORY_NOW - 5 * DAY,
      updatedAt: STORY_NOW - 3 * DAY,
      timeZone: 'Asia/Seoul',
      trigger: { type: 'dueReached' },
      conditions: [{ type: 'propertyNotEmpty', propertyId: 'due' }],
      actions: [{ type: 'notifyUsers', userIds: [STORY_READER_ID] }],
    },
    {
      // Of the same change as the first rule, and with another column: the list says they overlap.
      id: 'auto-rule-p0-review',
      boardId: STORY_BOARD_ID,
      name: bi(locale, 'Have P0 cards reviewed first', 'P0 카드는 먼저 검토받기'),
      enabled: true,
      ownerId: STORY_READER_ID,
      createdBy: STORY_MEMBER_MINJUN_ID,
      createdAt: STORY_NOW - 2 * DAY,
      updatedAt: STORY_NOW - DAY,
      timeZone: 'Asia/Seoul',
      trigger: { type: 'propertyChanged', propertyId: 'priority', to: 'p0' },
      conditions: [],
      actions: [
        { type: 'moveToColumn', propertyId: 'status', optionId: 'review' },
        { type: 'addComment', text: reviewComment(locale) },
      ],
    },
  ];
}

const reviewComment = (locale: StoryLocaleCode): string =>
  bi(locale, 'Please review this one first.', '이 카드를 먼저 검토해 주세요.');

/**
 * What the rules would do to a card in the column `status`, were what each waits for to happen to
 * it: the two of an urgent card run one after the other, the second on what the first left.
 */
function tried(
  rules: readonly Automation[],
  status: string,
  locale: StoryLocaleCode,
): DryRunRule[] {
  const fires: Readonly<Record<string, DryRunRule['effects']>> = {
    'auto-rule-p0-escalate': [
      { type: 'set', propertyId: 'status', before: status, after: 'progress' },
      { type: 'notified', userIds: [STORY_MEMBER_MINJUN_ID] },
    ],
    'auto-rule-p0-review': [
      { type: 'set', propertyId: 'status', before: 'progress', after: 'review' },
      { type: 'commented', text: reviewComment(locale) },
    ],
  };
  return rules.map(({ id, name, enabled }) => {
    const effects = enabled ? fires[id] : undefined;
    const verdict = effects ? 'fires' : enabled ? 'conditionsUnmet' : 'disabled';
    return { automationId: id, name, verdict, effects: effects ?? [] };
  });
}

export function createStoryBoardAutomations(locale: StoryLocaleCode): BoardAutomations {
  let rules = seedStoryAutomations(locale);
  const sampleRun: AutomationRun = {
    id: 'auto-run-1',
    automationId: 'auto-rule-p0-escalate',
    cardId: STORY_CARD_IDS.releaseChecklist,
    outcome: 'applied',
    effects: [
      { type: 'set', propertyId: 'status', before: 'backlog', after: 'progress' },
      { type: 'notified', userIds: [STORY_READER_ID] },
    ],
    createdAt: STORY_NOW - 4 * HOUR,
  };

  return {
    list: (_ws, boardId) => Promise.resolve(rules.filter((rule) => rule.boardId === boardId)),
    create: (_ws, boardId, settings: AutomationSettings) => {
      const created: Automation = {
        ...settings,
        id: `auto-rule-${rules.length + 1}`,
        boardId,
        ownerId: STORY_READER_ID,
        createdBy: STORY_READER_ID,
        createdAt: STORY_NOW,
        updatedAt: STORY_NOW,
      };
      rules = [...rules, created];
      return Promise.resolve(created);
    },
    update: (_ws, _boardId, automationId, patch: AutomationPatch) => {
      rules = rules.map((rule) =>
        rule.id === automationId ? { ...rule, ...patch, updatedAt: STORY_NOW } : rule,
      );
      const updated = rules.find((rule) => rule.id === automationId);
      return updated ? Promise.resolve(updated) : Promise.reject(new Error('not found'));
    },
    setEnabled: (_ws, _boardId, automationId, enabled) => {
      rules = rules.map((rule) =>
        rule.id === automationId ? { ...rule, enabled, updatedAt: STORY_NOW } : rule,
      );
      const updated = rules.find((rule) => rule.id === automationId);
      return updated ? Promise.resolve(updated) : Promise.reject(new Error('not found'));
    },
    remove: (_ws, _boardId, automationId) => {
      rules = rules.filter((rule) => rule.id !== automationId);
      return Promise.resolve();
    },
    runs: (_ws, _boardId, automationId) =>
      Promise.resolve(automationId === sampleRun.automationId ? [sampleRun] : []),
    // Of a card still in the backlog, as the story tries them on one.
    dryRun: () => Promise.resolve(tried(rules, 'backlog', locale)),
  };
}

export function createStoryBoardForms(locale: StoryLocaleCode): BoardForms {
  let forms: BoardForm[] = [
    {
      id: 'form-roadmap-intake',
      boardId: STORY_BOARD_ID,
      token: 'story-intake-token',
      title: bi(locale, 'FVOCI Feature Request Form', 'FVOCI 기능 제안 신청 폼'),
      description: bi(
        locale,
        'Submit customer feedback or responsive UI bug reports directly to the roadmap board.',
        '고객 피드백이나 반응형 UI 개선 요청을 로드맵 보드로 바로 접수합니다.',
      ),
      enabled: true,
      submitLabel: bi(locale, 'Submit request', '요청 보내기'),
      thankYouMessage: bi(
        locale,
        'Thanks! Your request has been added to the FVOCI backlog.',
        '감사합니다. 요청이 FVOCI 대기열에 등록되었습니다.',
      ),
      titleFieldLabel: bi(locale, 'Request summary', '요청 제목'),
      fields: [
        {
          propertyId: 'priority',
          label: bi(locale, 'Urgency', '긴급도'),
          helpText: bi(locale, 'Select expected impact level.', '예상 영향도를 선택해 주세요.'),
          required: true,
        },
        {
          propertyId: 'tags',
          label: bi(locale, 'Area', '관련 영역'),
          helpText: '',
          required: false,
        },
      ],
      defaultProperties: { status: 'backlog' },
      consentRequired: true,
      consentText: bi(
        locale,
        'I consent to storing this synthetic submission for product triage.',
        '제품 분류를 위해 입력 내용을 저장하는 데 동의합니다.',
      ),
      assignmentCounts: {},
      submissionCount: 14,
      createdBy: STORY_READER_ID,
      createdAt: STORY_NOW - 12 * DAY,
      updatedAt: STORY_NOW - 2 * DAY,
    },
  ];

  return {
    list: (_ws, boardId) => Promise.resolve(forms.filter((form) => form.boardId === boardId)),
    create: (_ws, boardId, settings: BoardFormSettings) => {
      const created: BoardForm = {
        ...settings,
        id: `form-${forms.length + 1}`,
        boardId,
        token: `story-intake-token-${forms.length + 1}`,
        assignmentCounts: {},
        submissionCount: 0,
        createdBy: STORY_READER_ID,
        createdAt: STORY_NOW,
        updatedAt: STORY_NOW,
      };
      forms = [...forms, created];
      return Promise.resolve(created);
    },
    update: (_ws, _boardId, formId, patch: BoardFormPatch) => {
      forms = forms.map((form) =>
        form.id === formId
          ? {
              ...form,
              ...patch,
              randomAssignment:
                patch.randomAssignment === null
                  ? undefined
                  : (patch.randomAssignment ?? form.randomAssignment),
              updatedAt: STORY_NOW,
            }
          : form,
      );
      const updated = forms.find((form) => form.id === formId);
      return updated ? Promise.resolve(updated) : Promise.reject(new Error('not found'));
    },
    rotate: (_ws, _boardId, formId) => {
      forms = forms.map((form) =>
        form.id === formId ? { ...form, token: `${form.token}-next`, updatedAt: STORY_NOW } : form,
      );
      const updated = forms.find((form) => form.id === formId);
      return updated ? Promise.resolve(updated) : Promise.reject(new Error('not found'));
    },
    remove: (_ws, _boardId, formId) => {
      forms = forms.filter((form) => form.id !== formId);
      return Promise.resolve();
    },
  };
}

export function createStoryBookings(locale: StoryLocaleCode): Bookings {
  let pages: BookingPage[] = [
    {
      id: 'booking-office-hours',
      boardId: STORY_BOARD_ID,
      hostId: STORY_READER_ID,
      token: 'story-booking-token',
      title: bi(locale, 'FVOCI Design Office Hours', 'FVOCI 디자인 오피스 아워'),
      description: bi(
        locale,
        '30-minute architecture and responsive layout review slots with Hana Kim.',
        '김하나와 함께하는 30분 아키텍처·반응형 레이아웃 리뷰 예약.',
      ),
      timeZone: 'Asia/Seoul',
      windows: [
        { weekday: 1, start: '10:00', end: '12:00' },
        { weekday: 3, start: '14:00', end: '16:30' },
        { weekday: 5, start: '10:00', end: '12:00' },
      ],
      slotMinutes: 30,
      daysAhead: 14,
      enabled: true,
      createdAt: STORY_NOW - 10 * DAY,
      updatedAt: STORY_NOW - DAY,
    },
  ];

  let slots: BookedSlot[] = [
    {
      id: 'slot-booked-1',
      pageId: 'booking-office-hours',
      slotStart: STORY_NOW + DAY + 2 * HOUR,
      slotEnd: STORY_NOW + DAY + 2.5 * HOUR,
      guestName: bi(locale, 'Jisu Han', '한지수'),
      guestEmail: 'jisu@example.test',
      note: bi(locale, 'Reviewing mobile table density.', '모바일 표 밀도 검토 요청'),
      cardId: STORY_CARD_IDS.releaseChecklist,
      status: 'booked',
      createdAt: STORY_NOW - 5 * HOUR,
    },
  ];

  return {
    list: () => Promise.resolve(pages),
    create: (_ws, boardId, settings: BookingPageSettings) => {
      const created: BookingPage = {
        ...settings,
        id: `booking-${pages.length + 1}`,
        boardId,
        hostId: STORY_READER_ID,
        token: `story-booking-token-${pages.length + 1}`,
        createdAt: STORY_NOW,
        updatedAt: STORY_NOW,
      };
      pages = [...pages, created];
      return Promise.resolve(created);
    },
    update: (_ws, pageId, patch) => {
      pages = pages.map((page) =>
        page.id === pageId ? { ...page, ...patch, updatedAt: STORY_NOW } : page,
      );
      const updated = pages.find((page) => page.id === pageId);
      return updated ? Promise.resolve(updated) : Promise.reject(new Error('not found'));
    },
    remove: (_ws, pageId) => {
      pages = pages.filter((page) => page.id !== pageId);
      return Promise.resolve();
    },
    rotate: (_ws, pageId) => {
      pages = pages.map((page) =>
        page.id === pageId ? { ...page, token: `${page.token}-next`, updatedAt: STORY_NOW } : page,
      );
      const updated = pages.find((page) => page.id === pageId);
      return updated ? Promise.resolve(updated) : Promise.reject(new Error('not found'));
    },
    slots: (_ws, pageId) => Promise.resolve(slots.filter((slot) => slot.pageId === pageId)),
    cancel: (_ws, _pageId, slotId) => {
      slots = slots.map((slot) => (slot.id === slotId ? { ...slot, status: 'cancelled' } : slot));
      const updated = slots.find((slot) => slot.id === slotId);
      return updated ? Promise.resolve(updated) : Promise.reject(new Error('not found'));
    },
  };
}

export function seedWorkspaceTemplates(world: World, locale: StoryLocaleCode): void {
  const specs: {
    id: string;
    kind: 'board' | 'wiki' | 'course';
    icon: string;
    title: string;
    description: string;
  }[] = [
    {
      id: 'tpl-board-sprint',
      kind: 'board',
      icon: '🚀',
      title: bi(locale, 'Sprint Delivery Board', '스프린트 실행 보드'),
      description: bi(
        locale,
        'Pre-configured status, priority, and release checklist columns.',
        '상태, 우선순위, 출시 체크리스트 열이 미리 구성된 보드.',
      ),
    },
    {
      id: 'tpl-wiki-rfc',
      kind: 'wiki',
      icon: '📘',
      title: bi(locale, 'Engineering RFC Wiki', '엔지니어링 RFC 위키'),
      description: bi(
        locale,
        'Decision log structure with architecture review sections.',
        '아키텍처 리뷰 섹션이 포함된 의사결정 문서 템플릿.',
      ),
    },
    {
      id: 'tpl-course-study',
      kind: 'course',
      icon: '🎯',
      title: bi(locale, 'Team Study Syllabus', '팀 스터디 커리큘럼'),
      description: bi(
        locale,
        'Weekly chapters, reading units, and FSRS review prompts.',
        '주차별 챕터, 학습 단위, FSRS 복습 카드 구성 템플릿.',
      ),
    },
  ];
  for (const spec of specs) {
    const tpl: Container = {
      ...createBoard(),
      id: spec.id,
      workspaceId: STORY_TEAM_WS_ID,
      kind: spec.kind,
      isTemplate: true,
      visibility: 'open',
      minimumRole: 'editor',
      createdBy: STORY_READER_ID,
      modifiedBy: STORY_READER_ID,
      title: spec.title,
      description: spec.description,
      icon: spec.icon,
      createdAt: STORY_NOW - 20 * DAY,
      updatedAt: STORY_NOW - 3 * DAY,
    };
    world.containers.set(tpl.id, tpl);
    world.members.set(tpl.id, [memberOf(tpl.id, STORY_READER_ID, 'admin')]);
  }
}
