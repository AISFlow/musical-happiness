/**
 * The rules of the roadmap board, kept in memory, and what trying them on one of its cards
 * answers: read from the card and the rules as they are, as the server does.
 */
import { isEmptyValue } from '$lib/features/automations/rule-draft.ts';
import { cardProperties, type Card } from '$lib/logic/wire.ts';
import type {
  Automation,
  AutomationAction,
  AutomationCondition,
  AutomationEffect,
  AutomationPatch,
  AutomationRun,
  AutomationSettings,
  BoardAutomations,
  DryRunRule,
  DryRunVerdict,
} from '$lib/state/board-automation-types.ts';
import { blockInBoard } from '$lib/state/memory/block-ops.ts';
import type { StoredCard, World } from '$lib/state/memory/world.ts';

import { STORY_NOW } from '../fixtures.ts';
import {
  bi,
  STORY_BOARD_ID,
  STORY_CARD_IDS,
  STORY_MEMBER_MINJUN_ID,
  STORY_READER_ID,
  type StoryLocaleCode,
} from './ids.ts';

const HOUR = 3_600_000;
const DAY = 86_400_000;

function seedStoryAutomations(locale: StoryLocaleCode): Automation[] {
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
        {
          type: 'addComment',
          text: bi(locale, 'Please review this one first.', '이 카드를 먼저 검토해 주세요.'),
        },
      ],
    },
  ];
}

type Values = Readonly<Record<string, unknown>>;

/** Whether `card` is what a rule asks for, of the conditions the board's rules have. */
function holds(condition: AutomationCondition, card: Card): boolean {
  if (condition.type === 'isTopLevel') return card.parentId === '';
  if (condition.type !== 'propertyEmpty' && condition.type !== 'propertyNotEmpty') return false;
  const isEmpty = isEmptyValue(cardProperties(card)[condition.propertyId]);
  return isEmpty === (condition.type === 'propertyEmpty');
}

/** What an action does to a card with `values`, of the actions the board's rules have. */
function effectOf(action: AutomationAction, values: Values): AutomationEffect | undefined {
  const set = (propertyId: string, after: string): AutomationEffect | undefined => {
    const before = values[propertyId] ?? null;
    return before === after ? undefined : { type: 'set', propertyId, before, after };
  };
  switch (action.type) {
    case 'moveToColumn':
      return set(action.propertyId, action.optionId);
    case 'addAssignee':
      return set(action.propertyId, action.userId);
    case 'addComment':
      return { type: 'commented', text: action.text };
    case 'notifyUsers': {
      const owner = action.assignees ? values.owner : undefined;
      const userIds = [...(action.userIds ?? []), ...(typeof owner === 'string' ? [owner] : [])];
      return userIds.length > 0 ? { type: 'notified', userIds } : undefined;
    }
    default:
      return undefined;
  }
}

/**
 * What each rule would do to `card`, were what it waits for to happen. The rules that wait for
 * the same run one after the other, each on what those before it that ran have left.
 */
function tried(rules: readonly Automation[], card: Card): DryRunRule[] {
  const left = new Map<string, Values>();
  return rules.map(({ id, name, enabled, trigger, conditions, actions }) => {
    const says = (verdict: DryRunVerdict, effects: AutomationEffect[] = []): DryRunRule => ({
      automationId: id,
      name,
      verdict,
      effects,
    });
    if (!enabled) return says('disabled');
    if (!conditions.every((condition) => holds(condition, card))) return says('conditionsUnmet');
    const event = JSON.stringify(trigger);
    let values: Values = left.get(event) ?? cardProperties(card);
    const effects: AutomationEffect[] = [];
    for (const action of actions) {
      const effect = effectOf(action, values);
      if (!effect) continue;
      effects.push(effect);
      if (effect.type === 'set') values = { ...values, [effect.propertyId]: effect.after };
    }
    left.set(event, values);
    return says('fires', effects);
  });
}

export function createStoryBoardAutomations(
  world: World,
  locale: StoryLocaleCode,
): BoardAutomations {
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
    dryRun: (_ws, boardId, cardId) => {
      const card = blockInBoard(world, boardId, cardId, 'card') as StoredCard;
      return Promise.resolve(tried(rules, card));
    },
  };
}
