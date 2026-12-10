<!--
  One editable step inside `ActionButtonConfigPopover.svelte` (`insert_blocks`,
  `create_card`, or `open_target`), with up/down reordering and deletion.
-->
<script lang="ts">
  import ArrowDownIcon from '@lucide/svelte/icons/chevron-down';
  import ArrowUpIcon from '@lucide/svelte/icons/chevron-up';
  import TrashIcon from '@lucide/svelte/icons/trash';

  import {
    ACTION_BUTTON_CARD_TITLE_MAX,
    ACTION_BUTTON_MARKDOWN_MAX,
    type ActionButtonAction,
    type ActionButtonPlacement,
    type ActionButtonTargetKind,
  } from '$lib/editor/action-button-schema.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { Container } from '$lib/logic/wire.ts';
  import type { WikiPage } from '$lib/state/wiki-types.ts';

  import type { EditableActionStep } from './action-button-config.ts';

  interface Props {
    step: EditableActionStep;
    index: number;
    total: number;
    boards: readonly Container[];
    wikis: readonly Container[];
    wikiPagesByWiki: Readonly<Record<string, readonly WikiPage[]>>;
    onUpdate: (next: EditableActionStep) => void;
    onMove: (delta: -1 | 1) => void;
    onRemove: () => void;
  }

  let { step, index, total, boards, wikis, wikiPagesByWiki, onUpdate, onMove, onRemove }: Props =
    $props();

  function patch(fields: Partial<EditableActionStep>): void {
    onUpdate({ ...step, ...fields });
  }

  function changeType(nextType: ActionButtonAction['type']): void {
    const next: EditableActionStep = { ...step, type: nextType };
    if (nextType === 'create_card' && !next.boardId && boards[0]) {
      next.boardId = boards[0].id;
    }
    if (nextType === 'open_target') {
      if (next.targetKind === 'board' && !next.containerId && boards[0]) {
        next.containerId = boards[0].id;
      } else if (next.targetKind === 'page' && !next.containerId && wikis[0]) {
        next.containerId = wikis[0].id;
      }
    }
    onUpdate(next);
  }

  function changeTargetKind(nextKind: ActionButtonTargetKind): void {
    if (nextKind === 'board') {
      patch({ targetKind: nextKind, containerId: boards[0]?.id ?? '', pageId: '' });
    } else if (nextKind === 'page') {
      const containerId = wikis[0]?.id ?? '';
      patch({
        targetKind: nextKind,
        containerId,
        pageId: wikiPagesByWiki[containerId]?.[0]?.id ?? '',
      });
    } else {
      patch({ targetKind: nextKind });
    }
  }
</script>

<div class="step-card" data-testid="action-button-step" data-step-index={index}>
  <div class="step-top">
    <select
      class="control step-type"
      aria-label={m.action_button_steps_heading()}
      data-testid="action-button-step-type"
      value={step.type}
      onchange={(event) => {
        changeType(event.currentTarget.value as ActionButtonAction['type']);
      }}
    >
      <option value="insert_blocks">{m.action_button_type_insert_blocks()}</option>
      <option value="create_card">{m.action_button_type_create_card()}</option>
      <option value="open_target">{m.action_button_type_open_target()}</option>
    </select>

    <div class="step-controls">
      <button
        type="button"
        class="icon-btn"
        disabled={index === 0}
        aria-label={m.action_button_step_up()}
        onclick={() => {
          onMove(-1);
        }}
      >
        <ArrowUpIcon class="icon-xs" aria-hidden="true" />
      </button>
      <button
        type="button"
        class="icon-btn"
        disabled={index === total - 1}
        aria-label={m.action_button_step_down()}
        onclick={() => {
          onMove(1);
        }}
      >
        <ArrowDownIcon class="icon-xs" aria-hidden="true" />
      </button>
      <button
        type="button"
        class="icon-btn"
        disabled={total <= 1}
        aria-label={m.action_button_step_remove()}
        onclick={onRemove}
      >
        <TrashIcon class="icon-xs" aria-hidden="true" />
      </button>
    </div>
  </div>

  {#if step.type === 'insert_blocks'}
    <label class="field">
      <span class="field-label">{m.action_button_placement_label()}</span>
      <select
        class="control"
        value={step.placement}
        data-testid="action-button-placement"
        onchange={(event) => {
          patch({ placement: event.currentTarget.value as ActionButtonPlacement });
        }}
      >
        <option value="below">{m.action_button_placement_below()}</option>
        <option value="above">{m.action_button_placement_above()}</option>
      </select>
    </label>
    <label class="field">
      <span class="field-label">{m.action_button_markdown_label()}</span>
      <textarea
        class="control textarea"
        rows="3"
        maxlength={ACTION_BUTTON_MARKDOWN_MAX}
        value={step.markdown}
        data-testid="action-button-markdown"
        oninput={(event) => {
          patch({ markdown: event.currentTarget.value });
        }}></textarea>
      <span class="hint">
        {m.action_button_tokens_hint({ tokens: '{{today}}, {{now}}, {{caller}}' })}
      </span>
    </label>
  {:else if step.type === 'create_card'}
    <label class="field">
      <span class="field-label">{m.action_button_board_label()}</span>
      <select
        class="control"
        value={step.boardId}
        data-testid="action-button-board"
        onchange={(event) => {
          patch({ boardId: event.currentTarget.value });
        }}
      >
        {#if boards.length === 0}
          <option value="">{m.action_button_board_empty()}</option>
        {:else}
          {#each boards as board (board.id)}
            <option value={board.id}>{board.title}</option>
          {/each}
        {/if}
      </select>
    </label>
    <label class="field">
      <span class="field-label">{m.action_button_card_title_label()}</span>
      <input
        type="text"
        class="control"
        maxlength={ACTION_BUTTON_CARD_TITLE_MAX}
        value={step.title}
        data-testid="action-button-card-title"
        oninput={(event) => {
          patch({ title: event.currentTarget.value });
        }}
      />
      <span class="hint">
        {m.action_button_tokens_hint({ tokens: '{{today}}, {{now}}, {{caller}}' })}
      </span>
    </label>
  {:else}
    <label class="field">
      <span class="field-label">{m.action_button_target_kind_label()}</span>
      <select
        class="control"
        value={step.targetKind}
        data-testid="action-button-target-kind"
        onchange={(event) => {
          changeTargetKind(event.currentTarget.value as ActionButtonTargetKind);
        }}
      >
        <option value="board">{m.action_button_target_board()}</option>
        <option value="page">{m.action_button_target_page()}</option>
        <option value="url">{m.action_button_target_url()}</option>
      </select>
    </label>

    {#if step.targetKind === 'board'}
      <label class="field">
        <span class="field-label">{m.action_button_board_label()}</span>
        <select
          class="control"
          value={step.containerId}
          onchange={(event) => {
            patch({ containerId: event.currentTarget.value });
          }}
        >
          {#each boards as board (board.id)}
            <option value={board.id}>{board.title}</option>
          {/each}
        </select>
      </label>
    {:else if step.targetKind === 'page'}
      <label class="field">
        <span class="field-label">{m.action_button_wiki_label()}</span>
        <select
          class="control"
          value={step.containerId}
          onchange={(event) => {
            const containerId = event.currentTarget.value;
            patch({ containerId, pageId: wikiPagesByWiki[containerId]?.[0]?.id ?? '' });
          }}
        >
          {#each wikis as wiki (wiki.id)}
            <option value={wiki.id}>{wiki.title}</option>
          {/each}
        </select>
      </label>
      <label class="field">
        <span class="field-label">{m.action_button_page_label()}</span>
        <select
          class="control"
          value={step.pageId}
          onchange={(event) => {
            patch({ pageId: event.currentTarget.value });
          }}
        >
          {#each wikiPagesByWiki[step.containerId] ?? [] as page (page.id)}
            <option value={page.id}>{page.title || m.editor_reference_untitled()}</option>
          {/each}
        </select>
      </label>
    {:else}
      <label class="field">
        <span class="field-label">{m.action_button_url_label()}</span>
        <!-- Text, not `url`: an address of the app (`/w/…`) is allowed (`isAllowedHref`). -->
        <input
          type="text"
          inputmode="url"
          class="control"
          value={step.href}
          placeholder="https://"
          oninput={(event) => {
            patch({ href: event.currentTarget.value });
          }}
        />
      </label>
    {/if}
  {/if}
</div>

<style>
  .step-card {
    border: 1px solid var(--border);
    border-radius: var(--radius-md);
    padding: 0.625rem;
    display: flex;
    flex-direction: column;
    gap: 0.5rem;
    background: var(--background);
  }
  .step-top {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 0.5rem;
  }
  .step-type {
    flex: 1 1 10rem;
    width: auto;
  }
  .step-controls {
    display: flex;
    align-items: center;
    gap: 0.25rem;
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
  .textarea {
    resize: vertical;
    font-family: inherit;
    line-height: 1.4;
  }
  .hint {
    font-size: 0.75rem;
    color: var(--muted-foreground);
  }
  .icon-btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    min-height: 1.875rem;
    border: 1px solid var(--border);
    border-radius: var(--radius-md);
    padding: 0 0.375rem;
    background: var(--background);
    color: var(--foreground);
    cursor: pointer;
  }
  .icon-btn:disabled {
    opacity: 0.45;
    cursor: not-allowed;
  }
  .control:focus-visible,
  .icon-btn:focus-visible {
    outline: 2px solid var(--ring);
    outline-offset: 2px;
  }
  :global(.step-card .icon-xs) {
    width: 0.8125rem;
    height: 0.8125rem;
  }
</style>
