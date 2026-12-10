<!--
  Configuration panel for a declarative `/button` (`/버튼`) action block
  (`ActionButtonBlock.svelte`).

  Edits the button's label, allowlisted icon, and 1..=5 ordered steps
  (`insert_blocks`, `create_card`, `open_target`). All validation runs through
  `actionButtonConfigOf` before persisting back into the host document node.
-->
<script lang="ts">
  import PlusIcon from '@lucide/svelte/icons/plus';
  import XIcon from '@lucide/svelte/icons/x';
  import { untrack } from 'svelte';
  import { on } from 'svelte/events';

  import { actionButtonConfigOf, type ActionButtonConfig } from '$lib/editor/action-button-read.ts';
  import {
    ACTION_BUTTON_ACTIONS_MAX,
    ACTION_BUTTON_ICONS,
    ACTION_BUTTON_LABEL_MAX,
    type ActionButtonIcon,
  } from '$lib/editor/action-button-schema.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { WikiPage } from '$lib/state/wiki-types.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';

  import {
    serializeActionStep,
    toEditableActionStep,
    type EditableActionStep,
  } from './action-button-config.ts';
  import ActionButtonStepCard from './ActionButtonStepCard.svelte';

  interface Props {
    workspace: Workspace;
    config: ActionButtonConfig;
    onSave: (next: {
      label: string;
      icon?: ActionButtonIcon | undefined;
      actionsJson: string;
    }) => void;
    onDelete?: (() => void) | undefined;
    onClose: () => void;
  }

  let { workspace, config, onSave, onDelete, onClose }: Props = $props();

  const boards = $derived(
    workspace.containers.filter((container) => container.kind === 'board' && !container.isTemplate),
  );
  const wikis = $derived(
    workspace.containers.filter((container) => container.kind === 'wiki' && !container.isTemplate),
  );

  let nextKey = 0;

  function stepDefaults(): { firstBoard: string; firstWiki: string } {
    return { firstBoard: boards[0]?.id ?? '', firstWiki: wikis[0]?.id ?? '' };
  }

  let label = $state(untrack(() => config.label));
  let icon = $state<ActionButtonIcon>(untrack(() => config.icon ?? 'plus'));
  let steps = $state<EditableActionStep[]>(
    untrack(() =>
      config.actions.map((action) => toEditableActionStep(action, ++nextKey, stepDefaults())),
    ),
  );
  let validationError = $state('');
  let wikiPagesByWiki = $state<Record<string, readonly WikiPage[]>>({});
  // The wikis whose pages were asked for: typing in a step while they load asks again
  // for none.
  // eslint-disable-next-line svelte/prefer-svelte-reactivity -- requests made, never rendered
  const requestedWikis = new Set<string>();

  // Load pages on demand for any wiki selected by an `open_target` page step.
  $effect(() => {
    const needed: string[] = [];
    for (const step of steps) {
      if (
        step.type === 'open_target' &&
        step.targetKind === 'page' &&
        step.containerId &&
        !needed.includes(step.containerId)
      ) {
        needed.push(step.containerId);
      }
    }
    for (const wikiId of needed) {
      if (wikiPagesByWiki[wikiId] !== undefined || requestedWikis.has(wikiId)) continue;
      requestedWikis.add(wikiId);
      const wikiBackend = workspace.backend.wiki;
      if (!wikiBackend) {
        wikiPagesByWiki = { ...wikiPagesByWiki, [wikiId]: [] };
        continue;
      }
      void wikiBackend
        .pages(wikiId)
        .then((pages) => {
          wikiPagesByWiki = { ...wikiPagesByWiki, [wikiId]: pages };
          for (const step of steps) {
            if (
              step.type === 'open_target' &&
              step.targetKind === 'page' &&
              step.containerId === wikiId &&
              step.pageId === '' &&
              pages[0]
            ) {
              step.pageId = pages[0].id;
            }
          }
        })
        .catch((error: unknown) => {
          wikiPagesByWiki = { ...wikiPagesByWiki, [wikiId]: [] };
          workspace.report('load', error);
        });
    }
  });

  /** The word for `icon` in the picker. */
  function iconName(icon: ActionButtonIcon): string {
    switch (icon) {
      case 'plus':
        return m.action_button_icon_plus();
      case 'play':
        return m.action_button_icon_play();
      case 'sparkles':
        return m.action_button_icon_sparkles();
      case 'file-plus':
        return m.action_button_icon_file_plus();
      case 'square-plus':
        return m.action_button_icon_square_plus();
      case 'arrow-up-right':
        return m.action_button_icon_arrow_up_right();
      case 'check-square':
        return m.action_button_icon_check_square();
      case 'zap':
        return m.action_button_icon_zap();
      case 'calendar':
        return m.action_button_icon_calendar();
      case 'bookmark':
        return m.action_button_icon_bookmark();
    }
  }

  /** Escape closes the panel where it is pressed, and nothing around it (a dialog). */
  function closeOnEscape(form: HTMLFormElement): () => void {
    return on(form, 'keydown', (event) => {
      if (event.key === 'Escape') {
        event.stopPropagation();
        onClose();
      }
    });
  }

  function addStep(): void {
    if (steps.length >= ACTION_BUTTON_ACTIONS_MAX) return;
    steps = [
      ...steps,
      toEditableActionStep(
        { type: 'insert_blocks', placement: 'below', markdown: '## {{today}}\n\n- [ ] ' },
        ++nextKey,
        stepDefaults(),
      ),
    ];
  }

  function removeStep(index: number): void {
    if (steps.length <= 1) return;
    steps = steps.filter((_, idx) => idx !== index);
  }

  function moveStep(index: number, delta: -1 | 1): void {
    const target = index + delta;
    if (target < 0 || target >= steps.length) return;
    const next = [...steps];
    const current = next[index];
    const other = next[target];
    if (!current || !other) return;
    next[index] = other;
    next[target] = current;
    steps = next;
  }

  function submit(event: SubmitEvent): void {
    event.preventDefault();
    const trimmedLabel = label.trim();
    const actionsJson = JSON.stringify(steps.map(serializeActionStep));
    if (!actionButtonConfigOf(trimmedLabel, icon, actionsJson)) {
      validationError = m.action_button_invalid();
      return;
    }
    validationError = '';
    onSave({ label: trimmedLabel, icon, actionsJson });
  }
</script>

<form
  class="config-panel"
  aria-label={m.action_button_configure()}
  data-testid="action-button-config"
  onsubmit={submit}
  {@attach closeOnEscape}
>
  <header class="panel-head">
    <h3 class="panel-title">{m.action_button_configure()}</h3>
    <button type="button" class="icon-btn" aria-label={m.ui_close()} onclick={onClose}>
      <XIcon class="icon-sm" aria-hidden="true" />
    </button>
  </header>

  <div class="field-grid">
    <label class="field">
      <span class="field-label">{m.action_button_label_field()}</span>
      <input
        type="text"
        class="control"
        maxlength={ACTION_BUTTON_LABEL_MAX}
        bind:value={label}
        data-testid="action-button-label-input"
        {@attach (input: HTMLInputElement) => {
          input.focus();
        }}
      />
    </label>

    <label class="field">
      <span class="field-label">{m.action_button_icon_field()}</span>
      <select class="control" bind:value={icon} data-testid="action-button-icon-select">
        {#each ACTION_BUTTON_ICONS as item (item)}
          <option value={item}>{iconName(item)}</option>
        {/each}
      </select>
    </label>
  </div>

  <div class="steps-head">
    <span class="field-label">{m.action_button_steps_heading()}</span>
    {#if steps.length < ACTION_BUTTON_ACTIONS_MAX}
      <button type="button" class="mini-btn" data-testid="action-button-add-step" onclick={addStep}>
        <PlusIcon class="icon-xs" aria-hidden="true" />
        {m.action_button_step_add()}
      </button>
    {/if}
  </div>

  <div class="steps-list">
    {#each steps as step, index (step.key)}
      <ActionButtonStepCard
        {step}
        {index}
        total={steps.length}
        {boards}
        {wikis}
        {wikiPagesByWiki}
        onUpdate={(next: EditableActionStep) => {
          steps = steps.map((item, idx) => (idx === index ? next : item));
        }}
        onMove={(delta: -1 | 1) => {
          moveStep(index, delta);
        }}
        onRemove={() => {
          removeStep(index);
        }}
      />
    {/each}
  </div>

  {#if validationError}
    <p class="error-text" role="alert" data-testid="action-button-config-error">
      {validationError}
    </p>
  {/if}

  <footer class="panel-foot">
    {#if onDelete}
      <button
        type="button"
        class="danger-btn"
        data-testid="action-button-delete"
        onclick={onDelete}
      >
        {m.action_button_delete()}
      </button>
    {/if}
    <div class="foot-right">
      <button type="button" class="mini-btn" onclick={onClose}>{m.action_button_cancel()}</button>
      <button type="submit" class="primary-btn" data-testid="action-button-save">
        {m.action_button_save()}
      </button>
    </div>
  </footer>
</form>

<style>
  .config-panel {
    margin-block-start: 0.5rem;
    width: min(28rem, 100%);
    max-width: 100%;
    border: 1px solid var(--border);
    border-radius: var(--radius-lg);
    background: var(--popover);
    color: var(--popover-foreground);
    padding: 0.875rem;
    display: flex;
    flex-direction: column;
    gap: 0.75rem;
    word-break: keep-all;
  }
  .panel-head,
  .steps-head,
  .panel-foot {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 0.5rem;
  }
  .panel-title {
    margin: 0;
    font-size: 0.875rem;
    font-weight: 600;
  }
  .field-grid {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 8.5rem;
    gap: 0.5rem;
  }
  @media (max-width: 28rem) {
    .field-grid {
      grid-template-columns: minmax(0, 1fr);
    }
  }
  .field {
    display: flex;
    flex-direction: column;
    gap: 0.25rem;
    min-width: 0;
  }
  .field-label {
    font-size: 0.75rem;
    font-weight: 500;
    color: var(--muted-foreground);
  }
  .control {
    width: 100%;
    min-width: 0;
    min-height: 2rem;
    border: 1px solid var(--border);
    border-radius: var(--radius-md);
    background: var(--background);
    color: var(--foreground);
    padding: 0.25rem 0.5rem;
    font-size: 0.8125rem;
  }
  .steps-list {
    display: flex;
    flex-direction: column;
    gap: 0.5rem;
  }
  .foot-right {
    display: flex;
    align-items: center;
    gap: 0.25rem;
  }
  .icon-btn,
  .mini-btn,
  .primary-btn,
  .danger-btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 0.25rem;
    min-height: 1.875rem;
    border: 1px solid var(--border);
    border-radius: var(--radius-md);
    padding: 0 0.5rem;
    font-size: 0.8125rem;
    font-weight: 500;
    background: var(--background);
    color: var(--foreground);
    cursor: pointer;
  }
  .icon-btn {
    padding: 0 0.375rem;
  }
  .primary-btn {
    border-color: var(--primary);
    background: var(--primary);
    color: var(--primary-foreground);
    padding: 0 0.75rem;
  }
  .danger-btn {
    border-color: var(--destructive);
    color: var(--destructive);
  }
  .control:focus-visible,
  .icon-btn:focus-visible,
  .mini-btn:focus-visible,
  .primary-btn:focus-visible,
  .danger-btn:focus-visible {
    outline: 2px solid var(--ring);
    outline-offset: 2px;
  }
  .error-text {
    margin: 0;
    font-size: 0.8125rem;
    color: var(--destructive);
  }
  :global(.config-panel .icon-sm) {
    width: 0.9375rem;
    height: 0.9375rem;
  }
  :global(.config-panel .icon-xs) {
    width: 0.8125rem;
    height: 0.8125rem;
  }
</style>
