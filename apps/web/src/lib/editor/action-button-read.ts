/**
 * The place of a declarative `/button` (`/버튼`) action block where a body is
 * only read (`render.ts`, `BodyView.svelte`), and the host interface the app
 * passes in to render and run interactive buttons. Imports nothing of TipTap
 * or Svelte so the read-only body view stays light.
 */
import { m } from '$lib/i18n/paraglide/messages.js';

import {
  ACTION_BUTTON_LABEL_MAX,
  isActionButtonIcon,
  parseActionButtonActions,
  type ActionButtonAction,
  type ActionButtonIcon,
  type ActionButtonPlacement,
} from './action-button-schema.ts';
import type { DocNode } from './schema-rules.ts';

export const ACTION_BUTTON_ATTRIBUTE = 'data-action-button';
export const ACTION_BUTTON_LABEL_ATTRIBUTE = 'data-button-label';
export const ACTION_BUTTON_ICON_ATTRIBUTE = 'data-button-icon';
export const ACTION_BUTTON_ACTIONS_ATTRIBUTE = 'data-button-actions';

/** Validated attributes of an `actionButton` node. */
export interface ActionButtonConfig {
  readonly label: string;
  readonly icon?: ActionButtonIcon | undefined;
  readonly actions: readonly ActionButtonAction[];
}

/** Callbacks supplied by the editor when mounting an interactive action button. */
export interface ActionButtonNodeContext {
  readonly editable: boolean;
  /** Inserts parsed document blocks immediately above or below this button node. */
  insertBlocks?: (placement: ActionButtonPlacement, nodes: readonly DocNode[]) => boolean;
  /** Updates this button node's persisted attributes in the document. */
  updateConfig?: (next: {
    label: string;
    icon?: ActionButtonIcon | undefined;
    actionsJson: string;
  }) => void;
  /** Removes this button node from the document. */
  removeNode?: () => void;
}

/** Mounts an interactive action button into `place`, returning a cleanup callback. */
export type MountActionButton = (
  place: HTMLElement,
  config: ActionButtonConfig | undefined,
  context: ActionButtonNodeContext,
) => () => void;

/** What the app provides to a body that may display or configure action buttons. */
export interface ActionButtonHost {
  mount: MountActionButton;
}

/** Parses and validates the attributes of an `actionButton` node. */
export function actionButtonConfigOf(
  label: unknown,
  icon: unknown,
  actionsJson: unknown,
): ActionButtonConfig | undefined {
  if (typeof label !== 'string' || label.length === 0 || label.length > ACTION_BUTTON_LABEL_MAX) {
    return undefined;
  }
  const actions = parseActionButtonActions(actionsJson);
  if (!actions) return undefined;
  const resolvedIcon = isActionButtonIcon(icon) ? icon : undefined;
  return resolvedIcon ? { label, icon: resolvedIcon, actions } : { label, actions };
}

/** Renders a static fallback button when no interactive host is mounted (or public link). */
function drawStaticButton(
  place: HTMLElement,
  label: string | undefined,
  hasActions: boolean,
): () => void {
  const button = place.ownerDocument.createElement('button');
  button.type = 'button';
  button.disabled = true;
  button.className =
    'inline-flex items-center gap-1.5 rounded-md border border-border bg-muted/50 px-3 py-1.5 text-sm font-medium text-muted-foreground';
  button.setAttribute('data-action-button-state', hasActions ? 'readonly' : 'unseen');
  button.textContent = label && label.length > 0 ? label : m.editor_action_button_unseen();
  place.replaceChildren(button);
  return () => {
    button.remove();
  };
}

/** Mounts an interactive action button into `place`, or draws a disabled fallback. */
export function drawActionButton(
  place: HTMLElement,
  rawLabel: unknown,
  rawIcon: unknown,
  rawActionsJson: unknown,
  mount: MountActionButton | undefined,
  context: ActionButtonNodeContext = { editable: false },
): () => void {
  const config = actionButtonConfigOf(rawLabel, rawIcon, rawActionsJson);
  if (mount && config) {
    return mount(place, config, context);
  }
  const label = typeof rawLabel === 'string' ? rawLabel : undefined;
  return drawStaticButton(place, label, config !== undefined);
}

/**
 * Mounts every action button placeholder inside a rendered read-only body
 * (`BodyView.svelte`). `_placed` are what was placed in `root`, so that an
 * attachment draws again when they change.
 */
export function mountActionButtons(
  root: HTMLElement,
  mount: MountActionButton | undefined,
  ..._placed: unknown[]
): () => void {
  const stops = [...root.querySelectorAll<HTMLElement>(`div[${ACTION_BUTTON_ATTRIBUTE}]`)]
    .filter((place) => {
      const outer = place.parentElement?.closest(`[${ACTION_BUTTON_ATTRIBUTE}]`);
      return !outer || !root.contains(outer);
    })
    .map((place) =>
      drawActionButton(
        place,
        place.getAttribute(ACTION_BUTTON_LABEL_ATTRIBUTE),
        place.getAttribute(ACTION_BUTTON_ICON_ATTRIBUTE),
        place.getAttribute(ACTION_BUTTON_ACTIONS_ATTRIBUTE),
        mount,
      ),
    );
  return () => {
    for (const stop of stops) stop();
  };
}

/** Builds the DOM frame of an action button for read-only rendering (`render.ts`). */
export function drawActionButtonPlace(
  page: Document,
  attrs: Record<string, unknown> | undefined,
): HTMLElement {
  const place = page.createElement('div');
  place.className = 'doc-action-button';
  place.setAttribute(ACTION_BUTTON_ATTRIBUTE, '');
  place.setAttribute(
    ACTION_BUTTON_LABEL_ATTRIBUTE,
    typeof attrs?.label === 'string' ? attrs.label : '',
  );
  if (typeof attrs?.icon === 'string' && attrs.icon !== '') {
    place.setAttribute(ACTION_BUTTON_ICON_ATTRIBUTE, attrs.icon);
  }
  place.setAttribute(
    ACTION_BUTTON_ACTIONS_ATTRIBUTE,
    typeof attrs?.actionsJson === 'string' ? attrs.actionsJson : '',
  );
  return place;
}
