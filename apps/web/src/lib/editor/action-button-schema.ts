/**
 * Declarative 1-click `/button` (`/버튼`) action schema stored in an
 * `actionButton` node's `actionsJson` attribute.
 *
 * Mirrors `crates/model/src/action_button.rs` 1-to-1: 1..=5 ordered steps from a
 * closed allowlist (`insert_blocks`, `create_card`, `open_target`) with zero
 * arbitrary script evaluation.
 */
import { isAllowedHref, isBlockId, isOneOf, type AttributeRule } from './schema-rules.ts';

export const ACTION_BUTTON_LABEL_MAX = 80;
export const ACTION_BUTTON_ACTIONS_JSON_MAX = 16_000;
export const ACTION_BUTTON_ACTIONS_MIN = 1;
export const ACTION_BUTTON_ACTIONS_MAX = 5;
export const ACTION_BUTTON_MARKDOWN_MAX = 4_000;
export const ACTION_BUTTON_CARD_TITLE_MAX = 200;
export const ACTION_BUTTON_PROPS_MAX = 20;
export const ACTION_BUTTON_PROP_KEY_MAX = 64;
export const ACTION_BUTTON_PROP_TEXT_MAX = 500;

export const ACTION_BUTTON_ICONS = [
  'plus',
  'play',
  'sparkles',
  'file-plus',
  'square-plus',
  'arrow-up-right',
  'check-square',
  'zap',
  'calendar',
  'bookmark',
] as const;

export type ActionButtonIcon = (typeof ACTION_BUTTON_ICONS)[number];
export type ActionButtonPlacement = 'above' | 'below';
export type ActionButtonTargetKind = 'page' | 'board' | 'url';
export type ActionButtonPropValue = boolean | number | string;

export interface InsertBlocksAction {
  type: 'insert_blocks';
  placement: ActionButtonPlacement;
  markdown: string;
}

export interface CreateCardAction {
  type: 'create_card';
  boardId: string;
  title: string;
  properties?: Record<string, ActionButtonPropValue>;
}

export interface OpenTargetAction {
  type: 'open_target';
  targetKind: ActionButtonTargetKind;
  containerId?: string;
  pageId?: string;
  href?: string;
}

export type ActionButtonAction = InsertBlocksAction | CreateCardAction | OpenTargetAction;

export const isActionButtonIcon = (value: unknown): value is ActionButtonIcon =>
  isOneOf(ACTION_BUTTON_ICONS)(value);

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function hasOnlyKeys(obj: Record<string, unknown>, allowed: readonly string[]): boolean {
  return Object.keys(obj).every((key) => allowed.includes(key));
}

function isValidPropValue(value: unknown): value is ActionButtonPropValue {
  if (typeof value === 'boolean') return true;
  if (typeof value === 'number') return Number.isFinite(value);
  return (
    typeof value === 'string' &&
    value.length <= ACTION_BUTTON_PROP_TEXT_MAX &&
    !value.includes('\u0000')
  );
}

function parseInsertBlocks(obj: Record<string, unknown>): InsertBlocksAction | undefined {
  if (!hasOnlyKeys(obj, ['type', 'placement', 'markdown'])) return undefined;
  const { placement, markdown } = obj;
  if (placement !== 'above' && placement !== 'below') return undefined;
  if (
    typeof markdown !== 'string' ||
    markdown.length === 0 ||
    markdown.length > ACTION_BUTTON_MARKDOWN_MAX ||
    markdown.includes('\u0000')
  ) {
    return undefined;
  }
  return { type: 'insert_blocks', placement, markdown };
}

function parseCreateCard(obj: Record<string, unknown>): CreateCardAction | undefined {
  if (!hasOnlyKeys(obj, ['type', 'boardId', 'title', 'properties'])) return undefined;
  const { boardId, title, properties } = obj;
  if (!isBlockId(boardId) || typeof boardId !== 'string') return undefined;
  if (
    typeof title !== 'string' ||
    title.length === 0 ||
    title.length > ACTION_BUTTON_CARD_TITLE_MAX ||
    title.includes('\u0000')
  ) {
    return undefined;
  }
  if (properties === undefined) {
    return { type: 'create_card', boardId, title };
  }
  if (!isRecord(properties)) return undefined;
  const entries = Object.entries(properties);
  if (entries.length > ACTION_BUTTON_PROPS_MAX) return undefined;
  const cleaned: Record<string, ActionButtonPropValue> = {};
  for (const [key, value] of entries) {
    if (
      key.length === 0 ||
      key.length > ACTION_BUTTON_PROP_KEY_MAX ||
      key.includes('\u0000') ||
      !isValidPropValue(value)
    ) {
      return undefined;
    }
    cleaned[key] = value;
  }
  return Object.keys(cleaned).length > 0
    ? { type: 'create_card', boardId, title, properties: cleaned }
    : { type: 'create_card', boardId, title };
}

function parseOpenTarget(obj: Record<string, unknown>): OpenTargetAction | undefined {
  if (!hasOnlyKeys(obj, ['type', 'targetKind', 'containerId', 'pageId', 'href'])) return undefined;
  const { targetKind, containerId, pageId, href } = obj;
  if (targetKind === 'board') {
    if (
      typeof containerId !== 'string' ||
      !isBlockId(containerId) ||
      pageId !== undefined ||
      href !== undefined
    ) {
      return undefined;
    }
    return { type: 'open_target', targetKind: 'board', containerId };
  }
  if (targetKind === 'page') {
    if (
      typeof containerId !== 'string' ||
      !isBlockId(containerId) ||
      typeof pageId !== 'string' ||
      !isBlockId(pageId) ||
      href !== undefined
    ) {
      return undefined;
    }
    return { type: 'open_target', targetKind: 'page', containerId, pageId };
  }
  if (targetKind === 'url') {
    if (!isAllowedHref(href) || containerId !== undefined || pageId !== undefined) {
      return undefined;
    }
    return { type: 'open_target', targetKind: 'url', href };
  }
  return undefined;
}

function parseAction(raw: unknown): ActionButtonAction | undefined {
  if (!isRecord(raw) || typeof raw.type !== 'string') return undefined;
  switch (raw.type) {
    case 'insert_blocks':
      return parseInsertBlocks(raw);
    case 'create_card':
      return parseCreateCard(raw);
    case 'open_target':
      return parseOpenTarget(raw);
    default:
      return undefined;
  }
}

/** Validates and parses the `actionsJson` attribute of an `actionButton` node. */
export function parseActionButtonActions(raw: unknown): ActionButtonAction[] | undefined {
  if (
    typeof raw !== 'string' ||
    raw.length === 0 ||
    raw.length > ACTION_BUTTON_ACTIONS_JSON_MAX ||
    raw.includes('\u0000')
  ) {
    return undefined;
  }
  let decoded: unknown;
  try {
    decoded = JSON.parse(raw);
  } catch {
    return undefined;
  }
  if (
    !Array.isArray(decoded) ||
    decoded.length < ACTION_BUTTON_ACTIONS_MIN ||
    decoded.length > ACTION_BUTTON_ACTIONS_MAX
  ) {
    return undefined;
  }
  const actions: ActionButtonAction[] = [];
  for (const item of decoded) {
    const parsed = parseAction(item);
    if (!parsed) return undefined;
    actions.push(parsed);
  }
  return actions;
}

/** AttributeRule checking an `actionButton` node's `actionsJson` string. */
export const isActionButtonActions: AttributeRule = (value) =>
  parseActionButtonActions(value) !== undefined;

/** Returns whether an `actionButton` references workspace-scoped containers or pages. */
export function actionButtonHasWorkspaceRefs(raw: unknown): boolean {
  const actions = parseActionButtonActions(raw);
  if (!actions) return true;
  return actions.some(
    (action) =>
      action.type === 'create_card' ||
      (action.type === 'open_target' &&
        (action.targetKind === 'board' || action.targetKind === 'page')),
  );
}
