<!--
  One day of a routine of the reader's, today or one of the 13 before it:
  done or not (a habit) or its value (a number), and a note of the day. Saved
  at once on the screen (`RoutinesStore.setDay`); "Clear" takes the day away.
-->
<script lang="ts">
  import { untrack } from 'svelte';

  import { ROUTINES } from '$lib/api/contract-bounds.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { RoutineView } from '$lib/state/routine-types.ts';
  import { Button } from '$lib/ui/button/index.js';

  import RoutineSurface from './RoutineSurface.svelte';
  import { dateText } from './routine-text.ts';
  import { cleanNote } from './routine-view.ts';
  import type { RoutinesStore } from './routines.svelte.ts';

  interface Props {
    open: boolean;
    store: RoutinesStore;
    routine: RoutineView | undefined;
    date: string;
    locale: string;
    returnFocus?: () => HTMLElement | SVGElement | null | undefined;
  }

  let { open = $bindable(), store, routine, date, locale, returnFocus }: Props = $props();

  let done = $state(false);
  let value = $state(0);
  let note = $state('');
  let initializedFor: string | undefined;

  const kept = $derived(routine?.logs.find((log) => log.date === date));
  const bounded = $derived(
    Math.min(ROUTINES.valueMax, Math.max(ROUTINES.valueMin, Number.isFinite(value) ? value : 0)),
  );
  const amount = $derived(routine?.kind === 'check' ? (done ? 1 : 0) : bounded);
  const noteDisabled = $derived(amount <= 0);

  $effect(() => {
    if (!open) {
      initializedFor = undefined;
      return;
    }
    const targetKey = routine ? `${routine.id} ${date}` : undefined;
    if (!targetKey || initializedFor === targetKey) return;
    initializedFor = targetKey;
    untrack(() => {
      const log = routine?.logs.find((one) => one.date === date);
      done = (log?.value ?? 0) > 0;
      value = log?.value ?? 0;
      note = log?.note ?? '';
    });
  });

  function save(event: SubmitEvent): void {
    event.preventDefault();
    if (!routine) return;
    void store.setDay(routine.id, date, amount, amount > 0 ? cleanNote(note) : undefined);
    open = false;
  }
</script>

<RoutineSurface
  bind:open
  title={routine?.title ?? ''}
  subtitle={dateText(date, locale)}
  hue={routine?.color}
  testId="routine-day-editor"
  {returnFocus}
>
  {#if routine}
    <form class="form" onsubmit={save}>
      {#if routine.kind === 'check'}
        <label class="toggle">
          <input type="checkbox" bind:checked={done} data-testid="routine-day-done" />
          <span>{m.routine_day_done_label()}</span>
        </label>
      {:else}
        <label class="field">
          <span>{m.routine_field_value()}{routine.unit ? ` (${routine.unit})` : ''}</span>
          <input
            type="number"
            bind:value
            min={ROUTINES.valueMin}
            max={ROUTINES.valueMax}
            step="any"
            inputmode="decimal"
            data-testid="routine-day-value"
          />
        </label>
      {/if}
      <label class="field" class:muted={noteDisabled}>
        <span>{m.routine_field_note()}</span>
        <textarea
          bind:value={note}
          disabled={noteDisabled}
          maxlength={ROUTINES.noteMaxChars}
          rows="3"
          placeholder={m.routine_field_note_placeholder()}
          data-testid="routine-day-note"></textarea>
      </label>
      <div class="actions">
        {#if kept}
          <Button
            type="button"
            variant="ghost"
            size="sm"
            class="roomy:min-h-touch"
            data-testid="routine-day-clear"
            onclick={() => {
              void store.setDay(routine.id, date, 0);
              open = false;
            }}
          >
            {m.routine_day_clear()}
          </Button>
        {/if}
        <Button
          type="button"
          variant="ghost"
          size="sm"
          class="roomy:min-h-touch"
          onclick={() => {
            open = false;
          }}
        >
          {m.routine_cancel()}
        </Button>
        <Button type="submit" size="sm" class="roomy:min-h-touch" data-testid="routine-day-save">
          {m.routine_save()}
        </Button>
      </div>
    </form>
  {/if}
</RoutineSurface>

<style>
  .form {
    display: grid;
    gap: 1rem;
  }

  .field {
    display: grid;
    gap: 0.375rem;
    font-size: 0.875rem;
  }

  .field.muted {
    opacity: 0.55;
  }

  .field > span {
    color: var(--muted-foreground);
    font-size: 0.8125rem;
    font-weight: 500;
  }

  input[type='number'],
  textarea {
    min-height: var(--spacing-touch);
    padding: 0.5rem 0.75rem;
    border: 1px solid var(--input);
    border-radius: 0.5rem;
    background: transparent;
    font-size: var(--text-base);
    resize: vertical;
  }

  @media (pointer: fine) and (min-width: 48rem) {
    input[type='number'],
    textarea {
      font-size: 0.875rem;
    }
  }

  input:focus-visible,
  textarea:focus-visible {
    outline: 2px solid var(--ring);
    outline-offset: 1px;
  }

  .toggle {
    display: flex;
    min-height: var(--spacing-touch);
    align-items: center;
    gap: 0.75rem;
    font-weight: 500;
  }

  .toggle input {
    width: 1.375rem;
    height: 1.375rem;
    accent-color: var(--hue);
  }

  .actions {
    display: flex;
    flex-wrap: wrap;
    justify-content: flex-end;
    gap: 0.5rem;
  }
</style>
