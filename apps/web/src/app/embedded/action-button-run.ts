/**
 * Sequential executor for declarative `/button` (`/버튼`) action steps
 * (`action-button-schema.ts`).
 *
 * Runs strictly from the closed allowlist (`insert_blocks`, `create_card`,
 * `open_target`) using the caller's own session & permissions and deterministic
 * template token substitution (`{{today}}`, `{{now}}`, `{{caller}}`) with zero
 * arbitrary code evaluation.
 */
import type {
  ActionButtonConfig,
  ActionButtonNodeContext,
} from '$lib/editor/action-button-read.ts';
import type {
  ActionButtonAction,
  CreateCardAction,
  InsertBlocksAction,
  OpenTargetAction,
} from '$lib/editor/action-button-schema.ts';
import {
  renderActionTemplate,
  type ActionTemplateContext,
} from '$lib/editor/action-button-template.ts';
import { isAllowedHref, validateDoc } from '$lib/editor/schema.ts';
import { m } from '$lib/i18n/paraglide/messages.js';
import type { PropertyValue } from '$lib/logic/wire.ts';
import { isBackendError } from '$lib/state/backend.ts';
import { problemLine } from '$lib/state/problem-line.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

import type { Router } from '../router.svelte.ts';

export type ActionRunOutcome =
  { readonly ok: true } | { readonly ok: false; readonly message: string };

function callerName(workspace: Workspace): string {
  const me = workspace.me;
  if (!me) return '';
  return me.displayName || me.username || '';
}

/**
 * What a failed run says: the server's refusal in the reader's words (`problem-line.ts`),
 * or the reason a step of the button gave in them (`m.action_button_readonly_insert`).
 */
function errorMessageOf(error: unknown): string {
  if (isBackendError(error)) return problemLine(error, m.action_button_failed);
  if (error instanceof Error && error.message.trim().length > 0) {
    return error.message.trim();
  }
  return m.action_button_failed();
}

async function runInsertBlocks(
  action: InsertBlocksAction,
  templateCtx: ActionTemplateContext,
  nodeContext: ActionButtonNodeContext,
): Promise<void> {
  if (!nodeContext.editable || !nodeContext.insertBlocks) {
    throw new Error(m.action_button_readonly_insert());
  }
  const [{ markdownToBlocks }, { escaped }] = await Promise.all([
    import('$lib/editor/markdown.ts'),
    import('$lib/editor/markdown-source.ts'),
  ]);
  // The clicker's name is words, not Markdown: `Kim_Lee` or `# Ops` stays as written.
  const rendered = renderActionTemplate(action.markdown, {
    ...templateCtx,
    caller: escaped(templateCtx.caller),
  });
  const { content } = markdownToBlocks(rendered);
  const validNodes = content.filter(
    (node) => validateDoc({ type: 'doc', content: [node] }).length === 0,
  );
  if (validNodes.length === 0) {
    throw new Error(m.action_button_failed());
  }
  const inserted = nodeContext.insertBlocks(action.placement, validNodes);
  if (!inserted) {
    throw new Error(m.action_button_readonly_insert());
  }
}

async function runCreateCard(
  action: CreateCardAction,
  templateCtx: ActionTemplateContext,
  workspace: Workspace,
): Promise<void> {
  const title = renderActionTemplate(action.title, templateCtx).trim();
  const properties: Record<string, PropertyValue> | undefined = action.properties
    ? Object.fromEntries(
        Object.entries(action.properties).map(([key, value]): [string, PropertyValue] => [
          key,
          typeof value === 'string'
            ? renderActionTemplate(value, templateCtx)
            : typeof value === 'boolean'
              ? value
                ? 'true'
                : ''
              : String(value),
        ]),
      )
    : undefined;
  await workspace.backend.createCard(action.boardId, {
    title: title || action.title,
    ...(properties ? { properties } : {}),
  });
}

/**
 * A tab for the address of a `url` step, opened while the click still counts: one
 * opened after the steps before it (a card made over the network) is blocked, by
 * Safari first. Nothing it opens may reach back to this page.
 */
function openTabNow(config: ActionButtonConfig): OpenedTab {
  const hasUrl = config.actions.some(
    (action) => action.type === 'open_target' && action.targetKind === 'url',
  );
  if (!hasUrl) return { window: null };
  const opened = window.open('', '_blank');
  if (opened) opened.opener = null;
  return { window: opened };
}

/** The tab `openTabNow` opened, until the first `url` step takes it. */
interface OpenedTab {
  window: Window | null;
}

function runOpenTarget(
  action: OpenTargetAction,
  workspace: Workspace,
  router: Router,
  tab: OpenedTab,
): void {
  const workspaceId = workspace.info?.id;
  if (action.targetKind === 'board' && action.containerId && workspaceId) {
    router.go({ workspaceId, boardId: action.containerId });
    return;
  }
  if (action.targetKind === 'page' && action.containerId && action.pageId && workspaceId) {
    router.go({ workspaceId, wikiId: action.containerId, pageId: action.pageId });
    return;
  }
  if (action.targetKind === 'url' && action.href && isAllowedHref(action.href)) {
    const opened = tab.window;
    tab.window = null;
    if (opened && !opened.closed) opened.location.replace(action.href);
    else window.open(action.href, '_blank', 'noopener,noreferrer');
  }
}

async function runStep(
  action: ActionButtonAction,
  templateCtx: ActionTemplateContext,
  workspace: Workspace,
  router: Router,
  nodeContext: ActionButtonNodeContext,
  tab: OpenedTab,
): Promise<void> {
  switch (action.type) {
    case 'insert_blocks':
      await runInsertBlocks(action, templateCtx, nodeContext);
      return;
    case 'create_card':
      await runCreateCard(action, templateCtx, workspace);
      return;
    case 'open_target':
      runOpenTarget(action, workspace, router, tab);
      return;
  }
}

/** The host an address of another site opens; none for a path of the app. */
function placeOf(href: string): string | undefined {
  let target: URL;
  try {
    target = new URL(href, window.location.origin);
  } catch {
    // What a browser does not read as an address is said as it is written.
    return href;
  }
  if (target.origin === window.location.origin) return undefined;
  return target.host || href;
}

/**
 * Where the steps of `config` act, in words, as the clicker reads the workspace
 * (`containers`, theirs): a board a card is made in, a board or a wiki a page of
 * which is opened, the host of an address. A place the clicker cannot open is
 * said to be so, never named: who made the button may have named any.
 */
export function actionDestinations(
  config: ActionButtonConfig,
  containers: readonly { readonly id: string; readonly title: string }[],
): string[] {
  const named = (id: string): string => {
    const container = containers.find((one) => one.id === id);
    if (!container) return m.action_button_unseen_target();
    return container.title || m.editor_reference_untitled();
  };
  const said: string[] = [];
  for (const action of config.actions) {
    if (action.type === 'create_card') {
      said.push(m.action_button_makes_card_in({ board: named(action.boardId) }));
    } else if (action.type === 'open_target' && action.containerId) {
      said.push(m.action_button_opens({ target: named(action.containerId) }));
    } else if (action.type === 'open_target' && action.href && isAllowedHref(action.href)) {
      const place = placeOf(action.href);
      if (place) said.push(m.action_button_opens({ target: place }));
    }
  }
  return said;
}

/** Runs all ordered steps of `config`, returning a localized status or error message. */
export async function executeActionButton(
  config: ActionButtonConfig,
  workspace: Workspace,
  router: Router,
  nodeContext: ActionButtonNodeContext,
): Promise<ActionRunOutcome> {
  const templateCtx: ActionTemplateContext = {
    now: new Date(),
    timeZone: workspace.regional.timeZone,
    caller: callerName(workspace),
  };
  const tab = openTabNow(config);
  // Whether a step before the one that failed made something: pressed again, the button
  // makes it again, so the reader is asked to look first.
  let made = false;
  try {
    for (const step of config.actions) {
      await runStep(step, templateCtx, workspace, router, nodeContext, tab);
      if (step.type !== 'open_target') made = true;
    }
    return { ok: true };
  } catch (error) {
    // The address it was opened for is not reached.
    tab.window?.close();
    return { ok: false, message: made ? m.action_button_partly_done() : errorMessageOf(error) };
  }
}
