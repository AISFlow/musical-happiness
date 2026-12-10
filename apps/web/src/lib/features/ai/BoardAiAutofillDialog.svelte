<!--
  Strictly lazy Board DB AI Property Autofill dialog.
  Allows an editor to fill one writable `text` or `multiSelect` property across
  1..=20 cards using presets (`요약`, `핵심 키워드`, `액션 아이템`, or custom
  instruction with progressive disclosure), displays progress and per-card outcomes,
  and syncs atomically committed values into `BoardStore`.
-->
<script lang="ts">
  import SparklesIcon from '@lucide/svelte/icons/sparkles';
  import SquareIcon from '@lucide/svelte/icons/square';
  import XIcon from '@lucide/svelte/icons/x';
  import { onDestroy } from 'svelte';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { closeOnBack } from '$lib/layout/back.svelte.ts';
  import { page } from '$lib/layout/room.svelte.ts';
  import {
    AI_AUTOFILL_CUSTOM_INSTRUCTION_MAX_CHARS,
    AI_AUTOFILL_MAX_CARDS,
    AI_AUTOFILL_OFFERED_OPTIONS_MAX,
    type BoardAiAutofillItem,
    type BoardAiAutofillPreset,
    type BoardAiAutofillResult,
  } from '$lib/state/assistant.ts';
  import type { BoardStore } from '$lib/state/board.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';
  import * as Dialog from '$lib/ui/dialog/index.js';
  import { Textarea } from '$lib/ui/textarea/index.js';

  import {
    applyAutofillResult,
    autofillableProperties,
    autofillValuesOf,
    autofillWrittenSince,
  } from '$lib/state/board-autofill.svelte.ts';
  import { assistProblem } from './ai-problem.ts';

  interface Props {
    open: boolean;
    board: BoardStore;
    cardIds: readonly string[];
    initialPropertyId?: string | undefined;
    onApplied?: ((result: BoardAiAutofillResult) => void) | undefined;
  }

  let { open = $bindable(), board, cardIds, initialPropertyId, onApplied }: Props = $props();

  const compact = $derived(page.stage === 'compact');
  const properties = $derived(autofillableProperties(board.board?.cardProperties ?? []));
  const effectiveCardIds = $derived(cardIds.slice(0, AI_AUTOFILL_MAX_CARDS));
  const overLimit = $derived(cardIds.length > AI_AUTOFILL_MAX_CARDS);

  const PRESETS: readonly { value: BoardAiAutofillPreset; label: () => string }[] = [
    { value: 'summary', label: m.ai_autofill_preset_summary },
    { value: 'keywords', label: m.ai_autofill_preset_keywords },
    { value: 'action_items', label: m.ai_autofill_preset_action_items },
    { value: 'custom', label: m.ai_autofill_preset_custom },
  ];

  let pickedPropertyId = $state<string | undefined>(undefined);
  let preset = $state<BoardAiAutofillPreset>('summary');
  let customInstruction = $state('');
  /** What a run asked: its cards, its property, and what they held when it began. */
  interface Asked {
    cardIds: readonly string[];
    propertyId: string;
    before: Readonly<Record<string, string>>;
  }

  let running = $state.raw<AbortController>();
  let result = $state.raw<BoardAiAutofillResult>();
  /** The run stopped by the user: the server gives up its cards with the request. */
  let stopped = $state.raw<Asked>();
  let problem = $state('');
  let disposed = false;
  let runSeq = 0;
  let asked: Asked | undefined;

  const propertyId = $derived.by(() => {
    if (pickedPropertyId && properties.some((prop) => prop.id === pickedPropertyId)) {
      return pickedPropertyId;
    }
    if (initialPropertyId && properties.some((prop) => prop.id === initialPropertyId)) {
      return initialPropertyId;
    }
    return properties[0]?.id ?? '';
  });

  /** How many options the chosen choice has: past what is offered, the reader is told. */
  const optionCount = $derived(
    properties.find((prop) => prop.id === propertyId)?.options.length ?? 0,
  );

  function stop(): void {
    running?.abort();
    running = undefined;
  }

  /**
   * Stops the run and says what became of each card: none is written unless its commit
   * had begun, and what it wrote then arrives as the board's change events.
   */
  function stopRun(): void {
    if (running === undefined) return;
    stopped = asked;
    stop();
  }

  closeOnBack(
    () => open,
    () => {
      stop();
      open = false;
    },
  );

  onDestroy(() => {
    disposed = true;
    stop();
  });

  const canRun = $derived(
    running === undefined &&
      effectiveCardIds.length > 0 &&
      !overLimit &&
      propertyId !== '' &&
      (preset !== 'custom' || customInstruction.trim().length > 0),
  );

  async function runAutofill(): Promise<void> {
    const workspaceId = board.workspace.info?.id;
    const assistant = board.workspace.backend.assistant;
    if (!canRun || !workspaceId || !assistant?.autofillBoard) return;

    stop();
    const seq = ++runSeq;
    const control = new AbortController();
    running = control;
    problem = '';
    result = undefined;
    stopped = undefined;
    const before = autofillValuesOf(board, effectiveCardIds, propertyId);
    asked = { cardIds: effectiveCardIds, propertyId, before };
    try {
      const answered = await assistant.autofillBoard(
        workspaceId,
        board.boardId,
        {
          cardIds: effectiveCardIds,
          propertyId,
          preset,
          ...(preset === 'custom' ? { customInstruction: customInstruction.trim() } : {}),
          language: board.workspace.locale,
        },
        control.signal,
      );
      if (disposed || seq !== runSeq || running !== control) return;
      applyAutofillResult(board, answered, before);
      result = answered;
      onApplied?.(answered);
    } catch (error) {
      if (control.signal.aborted || disposed || seq !== runSeq) return;
      problem = assistProblem(error);
    } finally {
      if (running === control) running = undefined;
    }
  }

  function cardTitle(cardId: string): string {
    return board.cardsById.get(cardId)?.title.trim() || cardId.slice(0, 8);
  }

  function reasonLabel(item: BoardAiAutofillItem): string {
    switch (item.reason) {
      case 'empty_card':
        return m.ai_autofill_reason_empty_card();
      case 'no_matching_options':
        return m.ai_autofill_reason_no_matching_options();
      case 'empty_result':
        return m.ai_autofill_reason_empty_result();
      case 'too_long':
        return m.ai_autofill_reason_too_long();
      case 'changed':
        return m.ai_autofill_reason_changed();
      case 'card_deleted':
        return m.ai_autofill_reason_card_deleted();
      case 'timed_out':
        return m.ai_autofill_reason_timed_out();
      case 'invalid_value':
        return m.ai_autofill_reason_invalid_value();
      case 'ai_rate_limited':
        return m.ai_refused_rate_limited();
      case 'ai_refused':
        return m.ai_refused_refused();
      case 'ai_unavailable':
        return m.ai_refused_unavailable();
      case 'ai_not_configured':
        return m.ai_refused_not_configured();
      case 'ai_key_unreadable':
        return m.ai_refused_key_unreadable();
      case 'ai_disabled':
        return m.ai_refused_disabled();
      case undefined:
        return '';
      default:
        return m.ai_autofill_reason_failed();
    }
  }

  function summaryText(answered: BoardAiAutofillResult): string {
    let updated = 0;
    let skipped = 0;
    let failed = 0;
    for (const item of answered.items) {
      if (item.status === 'updated') updated += 1;
      else if (item.status === 'skipped') skipped += 1;
      else failed += 1;
    }
    if (skipped === 0 && failed === 0) return m.ai_autofill_done({ updated });
    return m.ai_autofill_done_partial({ updated, skipped, failed });
  }

  function statusText(item: BoardAiAutofillItem): string {
    const reason = item.reason ? ` · ${reasonLabel(item)}` : '';
    if (item.status === 'updated') return m.ai_autofill_status_updated();
    if (item.status === 'skipped') return `${m.ai_autofill_status_skipped()}${reason}`;
    return `${m.ai_autofill_status_failed()}${reason}`;
  }

  interface Report {
    testId: string;
    summary: string;
    rows: { cardId: string; status: string; text: string }[];
  }

  /** What the last run did: its answer, or, once stopped, what the board shows it wrote. */
  const report = $derived.by((): Report | undefined => {
    if (result) {
      const rows = result.items.map((item) => ({
        cardId: item.cardId,
        status: item.status,
        text: statusText(item),
      }));
      return { testId: 'ai-autofill-result', summary: summaryText(result), rows };
    }
    if (!stopped) return undefined;
    const { cardIds: ids, propertyId: id, before } = stopped;
    const cards = autofillWrittenSince(board, ids, id, before);
    const written = cards.filter((card) => card.written).length;
    const unwritten = cards.length - written;
    const rows = cards.map((card) => ({
      cardId: card.cardId,
      status: card.written ? 'updated' : 'not_written',
      text: card.written ? m.ai_autofill_status_updated() : m.ai_autofill_status_not_written(),
    }));
    const summary =
      written === 0
        ? m.ai_autofill_stopped_none()
        : m.ai_autofill_stopped_partial({ written, unwritten });
    return { testId: 'ai-autofill-stopped', summary, rows };
  });
</script>

<Dialog.Root
  bind:open={
    () => open,
    (next: boolean) => {
      if (!next) stop();
      else {
        pickedPropertyId = undefined;
        result = undefined;
        stopped = undefined;
        problem = '';
      }
      open = next;
    }
  }
>
  <Dialog.Content
    data-testid="board-ai-autofill-dialog"
    data-compact={compact}
    showCloseButton={false}
    class={[
      'flex flex-col gap-3 p-4',
      compact
        ? 'inset-0 h-[calc(100dvh-var(--keyboard))] max-w-none translate-x-0 translate-y-0 rounded-none pt-[calc(var(--safe-top)+0.75rem)] pr-[calc(var(--safe-right)+0.75rem)] pb-(--safe-bottom) pl-[calc(var(--safe-left)+0.75rem)] ring-0 sm:max-w-none'
        : 'sm:max-w-lg',
    ]}
  >
    <div class="flex items-start justify-between gap-2">
      <div class="min-w-0">
        <Dialog.Title class="flex items-center gap-1.5 text-base font-semibold">
          <SparklesIcon class="size-4 shrink-0 text-primary" aria-hidden="true" />
          <span>{m.ai_autofill_title()}</span>
        </Dialog.Title>
        <Dialog.Description class="mt-0.5 text-xs text-muted-foreground">
          {m.ai_autofill_description()}
        </Dialog.Description>
      </div>
      <Dialog.Close>
        {#snippet child({ props })}
          <Button variant="ghost" size="icon" class="shrink-0 roomy:size-touch" {...props}>
            <XIcon aria-hidden="true" />
            <span class="sr-only">{m.ui_close()}</span>
          </Button>
        {/snippet}
      </Dialog.Close>
    </div>

    {#if properties.length === 0}
      <p class="rounded-lg border bg-muted/40 p-3 text-sm text-muted-foreground">
        {m.ai_autofill_no_properties()}
      </p>
    {:else}
      <div class="flex items-center justify-between text-xs text-muted-foreground">
        <span>{m.ai_autofill_cards_count({ count: cardIds.length })}</span>
        {#if overLimit}
          <span class="text-destructive">
            {m.ai_autofill_limit_note({ max: AI_AUTOFILL_MAX_CARDS })}
          </span>
        {/if}
      </div>

      <div class="flex flex-col gap-1.5">
        <span class="block text-xs font-medium text-muted-foreground">
          {m.ai_autofill_property()}
        </span>
        <div
          class="flex flex-wrap gap-1.5"
          role="radiogroup"
          aria-label={m.ai_autofill_property()}
          data-testid="ai-autofill-properties"
        >
          {#each properties as prop (prop.id)}
            {@const chosen = propertyId === prop.id}
            <button
              type="button"
              role="radio"
              aria-checked={chosen}
              data-property-id={prop.id}
              disabled={running !== undefined}
              class={[
                'rounded-full border px-3 py-1 text-xs transition-colors roomy:min-h-touch',
                chosen
                  ? 'border-primary bg-primary text-primary-foreground'
                  : 'border-border text-foreground hover:bg-muted',
              ]}
              onclick={() => {
                pickedPropertyId = prop.id;
              }}
            >
              {prop.name}
            </button>
          {/each}
        </div>
        {#if optionCount > AI_AUTOFILL_OFFERED_OPTIONS_MAX}
          <p class="text-xs text-muted-foreground" data-testid="ai-autofill-options-note">
            {m.ai_autofill_options_note({
              count: optionCount,
              max: AI_AUTOFILL_OFFERED_OPTIONS_MAX,
            })}
          </p>
        {/if}
      </div>

      <div class="flex flex-col gap-1.5">
        <span class="block text-xs font-medium text-muted-foreground">
          {m.ai_autofill_preset()}
        </span>
        <div
          class="flex flex-wrap gap-1.5"
          role="radiogroup"
          aria-label={m.ai_autofill_preset()}
          data-testid="ai-autofill-presets"
        >
          {#each PRESETS as item (item.value)}
            {@const chosen = preset === item.value}
            <button
              type="button"
              role="radio"
              aria-checked={chosen}
              data-preset={item.value}
              disabled={running !== undefined}
              class={[
                'rounded-full border px-3 py-1 text-xs transition-colors roomy:min-h-touch',
                chosen
                  ? 'border-primary bg-primary text-primary-foreground'
                  : 'border-border text-foreground hover:bg-muted',
              ]}
              onclick={() => {
                preset = item.value;
              }}
            >
              {item.label()}
            </button>
          {/each}
        </div>
      </div>

      {#if preset === 'custom'}
        <label class="grid gap-1 text-xs font-medium text-muted-foreground">
          {m.ai_autofill_custom_label()}
          <Textarea
            bind:value={customInstruction}
            rows={2}
            maxlength={AI_AUTOFILL_CUSTOM_INSTRUCTION_MAX_CHARS}
            disabled={running !== undefined}
            placeholder={m.ai_autofill_custom_placeholder()}
            class="min-h-14 text-sm font-normal text-foreground"
            data-testid="ai-autofill-custom-input"
          />
        </label>
      {/if}

      {#if running}
        <p
          class="rounded-lg border bg-muted/40 px-3 py-2 text-sm text-muted-foreground"
          role="status"
          aria-busy="true"
          data-testid="ai-autofill-running"
        >
          {m.ai_autofill_running()}
        </p>
      {/if}

      {#if problem}
        <p
          class="rounded-lg border border-destructive/30 bg-destructive/5 px-3 py-2 text-sm text-destructive"
          role="alert"
          data-testid="ai-autofill-problem"
        >
          {problem}
        </p>
      {/if}

      {#if report}
        <div
          class="flex flex-col gap-2 rounded-lg border bg-muted/30 p-3"
          data-testid={report.testId}
        >
          <p class="text-sm font-medium" role="status">{report.summary}</p>
          <ul class="flex max-h-40 flex-col gap-1 overflow-y-auto text-xs">
            {#each report.rows as row (row.cardId)}
              <li
                class="flex items-center justify-between gap-2 rounded px-1.5 py-1"
                data-autofill-card={row.cardId}
                data-autofill-status={row.status}
              >
                <span class="min-w-0 truncate">{cardTitle(row.cardId)}</span>
                <span class="shrink-0 text-muted-foreground">{row.text}</span>
              </li>
            {/each}
          </ul>
        </div>
      {/if}

      <div class="flex items-center justify-end gap-2 pt-1">
        {#if running}
          <Button
            type="button"
            variant="outline"
            size="sm"
            class="roomy:min-h-touch"
            data-testid="ai-autofill-stop"
            onclick={stopRun}
          >
            <SquareIcon class="size-3 fill-current" aria-hidden="true" />
            {m.ai_assist_stop()}
          </Button>
        {:else}
          <Dialog.Close>
            {#snippet child({ props })}
              <Button variant="ghost" size="sm" class="roomy:min-h-touch" {...props}>
                {m.ui_close()}
              </Button>
            {/snippet}
          </Dialog.Close>
          <Button
            type="button"
            size="sm"
            class="roomy:min-h-touch"
            disabled={!canRun}
            data-testid="ai-autofill-submit"
            onclick={() => void runAutofill()}
          >
            <SparklesIcon class="size-3.5" aria-hidden="true" />
            {m.ai_autofill_run()}
          </Button>
        {/if}
      </div>
    {/if}
  </Dialog.Content>
</Dialog.Root>
