<!--
  A new key result of the goal on the page: kept by hand from a start to a
  target, or read live from a board the reader reads (its cards done, or the
  share of them done) or from the goal owner's time entries.
-->
<script lang="ts">
  import { untrack } from 'svelte';

  import { GOALS } from '$lib/api/contract-bounds.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { closeOnBack } from '$lib/layout/back.svelte.ts';
  import type { CreateKeyResultRequest, KeyResultSource } from '$lib/state/goal-types.ts';
  import { Button } from '$lib/ui/button/index.js';
  import * as Dialog from '$lib/ui/dialog/index.js';

  import { sourceLabel } from './goal-labels.ts';

  interface Props {
    open: boolean;
    /** The boards of the workspace the reader reads, by identifier and title. */
    boards: readonly { id: string; title: string }[];
    saving: boolean;
    /** Adds the key result; whether it was added. */
    onSave: (request: CreateKeyResultRequest) => Promise<boolean>;
  }

  let { open = $bindable(), boards, saving, onSave }: Props = $props();

  const SOURCES: readonly KeyResultSource[] = [
    'manual',
    'board_cards_done',
    'board_cards_percent',
    'time_hours',
  ];

  let title = $state('');
  let unit = $state('');
  let startValue = $state(0);
  let targetValue = $state(100);
  let weight = $state(1);
  let sourceKind = $state<KeyResultSource>('manual');
  let boardId = $state('');
  let failed = $state(false);
  let wasOpen = false;

  $effect(() => {
    if (open && !wasOpen) {
      untrack(() => {
        title = '';
        unit = '';
        startValue = 0;
        targetValue = 100;
        weight = 1;
        sourceKind = 'manual';
        boardId = '';
        failed = false;
      });
    }
    wasOpen = open;
  });

  closeOnBack(
    () => open,
    () => {
      open = false;
    },
  );

  const onBoard = $derived(
    sourceKind === 'board_cards_done' || sourceKind === 'board_cards_percent',
  );
  const validNumbers = $derived(
    Number.isFinite(startValue) &&
      startValue >= GOALS.keyResultValueMin &&
      startValue <= GOALS.keyResultValueMax &&
      Number.isFinite(targetValue) &&
      targetValue >= GOALS.keyResultValueMin &&
      targetValue <= GOALS.keyResultValueMax &&
      startValue !== targetValue &&
      Number.isFinite(weight) &&
      weight > GOALS.keyResultWeightExclusiveMin &&
      weight <= GOALS.keyResultWeightMax,
  );
  const ready = $derived(title.trim() !== '' && validNumbers && (!onBoard || boardId !== ''));

  async function submit(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    if (!ready) return;
    failed = false;
    const saved = await onSave({
      title: title.trim(),
      unit: sourceKind === 'board_cards_percent' ? '%' : unit.trim(),
      startValue,
      targetValue,
      weight,
      sourceKind,
      sourceContainerId: onBoard ? boardId : null,
    });
    if (saved) open = false;
    else failed = true;
  }
</script>

<Dialog.Root bind:open>
  <Dialog.Content
    class="max-h-[calc(100dvh-2rem-var(--safe-top)-var(--safe-bottom)-var(--keyboard))] max-w-xl overflow-y-auto"
    data-testid="key-result-form"
  >
    <Dialog.Header>
      <Dialog.Title>{m.goals_kr_add()}</Dialog.Title>
    </Dialog.Header>
    <form class="form" onsubmit={submit}>
      <label>
        <span>{m.goals_kr_field_title()}</span>
        <input
          required
          maxlength={GOALS.titleMaxChars}
          bind:value={title}
          data-testid="key-result-form-title"
        />
      </label>
      <label>
        <span>{m.goals_kr_field_source()}</span>
        <select bind:value={sourceKind} data-testid="key-result-form-source">
          {#each SOURCES as source (source)}
            <option value={source}>{sourceLabel(source)}</option>
          {/each}
        </select>
      </label>
      {#if onBoard}
        <label>
          <span>{m.goals_kr_field_board()}</span>
          <select required bind:value={boardId} data-testid="key-result-form-board">
            <option value="" disabled>{m.goals_kr_board_none()}</option>
            {#each boards as board (board.id)}
              <option value={board.id}>{board.title}</option>
            {/each}
          </select>
        </label>
      {/if}
      <div class="pair">
        <label>
          <span>{m.goals_kr_field_start()}</span>
          <input
            type="number"
            min={GOALS.keyResultValueMin}
            max={GOALS.keyResultValueMax}
            step="any"
            bind:value={startValue}
            data-testid="key-result-form-start"
          />
        </label>
        <label>
          <span>{m.goals_kr_field_target()}</span>
          <input
            type="number"
            min={GOALS.keyResultValueMin}
            max={GOALS.keyResultValueMax}
            step="any"
            bind:value={targetValue}
            data-testid="key-result-form-target"
          />
        </label>
        {#if sourceKind !== 'board_cards_percent'}
          <label>
            <span>{m.goals_kr_field_unit()}</span>
            <input maxlength={GOALS.keyResultUnitMaxChars} bind:value={unit} />
          </label>
        {/if}
        <label>
          <span>{m.goals_kr_field_weight()}</span>
          <input
            type="number"
            min="0.01"
            max={GOALS.keyResultWeightMax}
            step="any"
            bind:value={weight}
          />
        </label>
      </div>
      {#if failed}
        <p class="failed" role="alert">{m.goals_error_save()}</p>
      {/if}
      <div class="actions">
        <Button
          type="button"
          variant="outline"
          class="roomy:min-h-touch"
          onclick={() => {
            open = false;
          }}
        >
          {m.goals_cancel()}
        </Button>
        <Button
          type="submit"
          class="roomy:min-h-touch"
          disabled={saving || !ready}
          data-testid="key-result-form-save"
        >
          {m.goals_save()}
        </Button>
      </div>
    </form>
  </Dialog.Content>
</Dialog.Root>

<style>
  .form {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 0.875rem;
  }
  label {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 0.375rem;
    font-size: 0.875rem;
    font-weight: 500;
  }
  input,
  select {
    width: 100%;
    min-width: 0;
    min-height: 2.75rem;
    padding: 0 0.625rem;
    border: 1px solid var(--input-border);
    border-radius: var(--radius);
    background: var(--background);
    font-size: var(--text-base);
    font-weight: 400;
  }
  @media (pointer: fine) and (min-width: 48rem) {
    input,
    select {
      font-size: var(--text-sm);
    }
  }
  .pair {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(min(8rem, 100%), 1fr));
    gap: 0.875rem;
  }
  .failed {
    margin: 0;
    font-size: 0.875rem;
    color: var(--destructive);
  }
  .actions {
    display: flex;
    justify-content: flex-end;
    gap: 0.5rem;
  }
</style>
