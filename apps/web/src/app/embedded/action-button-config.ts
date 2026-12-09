/**
 * Editable draft state and serialization helpers for `ActionButtonConfigPopover.svelte`
 * and `ActionButtonStepCard.svelte`.
 */
import type {
  ActionButtonAction,
  ActionButtonPlacement,
  ActionButtonPropValue,
  ActionButtonTargetKind,
} from '$lib/editor/action-button-schema.ts';

export interface EditableActionStep {
  readonly key: number;
  type: ActionButtonAction['type'];
  placement: ActionButtonPlacement;
  markdown: string;
  boardId: string;
  title: string;
  targetKind: ActionButtonTargetKind;
  containerId: string;
  pageId: string;
  href: string;
  /**
   * The property values a `create_card` step gives its card. The form has no
   * field for them: they go back as they came.
   */
  properties?: Readonly<Record<string, ActionButtonPropValue>> | undefined;
}

const DEFAULT_MARKDOWN = '## {{today}}\n\n- [ ] ';

/** Converts a persisted `ActionButtonAction` into an editable form draft. */
export function toEditableActionStep(
  action: ActionButtonAction,
  key: number,
  defaults: { firstBoard: string; firstWiki: string },
): EditableActionStep {
  if (action.type === 'insert_blocks') {
    return {
      key,
      type: 'insert_blocks',
      placement: action.placement,
      markdown: action.markdown,
      boardId: defaults.firstBoard,
      title: '',
      targetKind: 'board',
      containerId: defaults.firstBoard,
      pageId: '',
      href: 'https://',
    };
  }
  if (action.type === 'create_card') {
    return {
      key,
      type: 'create_card',
      placement: 'below',
      markdown: DEFAULT_MARKDOWN,
      boardId: action.boardId,
      title: action.title,
      targetKind: 'board',
      containerId: defaults.firstBoard,
      pageId: '',
      href: 'https://',
      properties: action.properties,
    };
  }
  return {
    key,
    type: 'open_target',
    placement: 'below',
    markdown: DEFAULT_MARKDOWN,
    boardId: defaults.firstBoard,
    title: '',
    targetKind: action.targetKind,
    containerId:
      action.containerId ??
      (action.targetKind === 'page' ? defaults.firstWiki : defaults.firstBoard),
    pageId: action.pageId ?? '',
    href: action.href ?? 'https://',
  };
}

/** Serializes an editable draft step back into a canonical `ActionButtonAction`. */
export function serializeActionStep(step: EditableActionStep): ActionButtonAction {
  if (step.type === 'insert_blocks') {
    return {
      type: 'insert_blocks',
      placement: step.placement,
      markdown: step.markdown,
    };
  }
  if (step.type === 'create_card') {
    return {
      type: 'create_card',
      boardId: step.boardId,
      title: step.title.trim(),
      ...(step.properties ? { properties: { ...step.properties } } : {}),
    };
  }
  if (step.targetKind === 'board') {
    return { type: 'open_target', targetKind: 'board', containerId: step.containerId };
  }
  if (step.targetKind === 'page') {
    return {
      type: 'open_target',
      targetKind: 'page',
      containerId: step.containerId,
      pageId: step.pageId,
    };
  }
  return { type: 'open_target', targetKind: 'url', href: step.href.trim() };
}
