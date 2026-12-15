<!--
  Makes a routine, or changes one: its name, icon and hue, what it counts
  (only while making it: a habit to check off or a number), the unit and the
  day's target of a number, and on how many days of a week it is to be done.
  A routine changed may be archived, or taken away after a second press.
-->
<script lang="ts">
  import { untrack } from 'svelte';

  import { ROUTINES } from '$lib/api/contract-bounds.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import {
    ROUTINE_COLORS,
    type RoutineColor,
    type RoutineKind,
    type RoutineView,
  } from '$lib/state/routine-types.ts';
  import { Button } from '$lib/ui/button/index.js';

  import RoutineSurface from './RoutineSurface.svelte';
  import type { RoutinesStore } from './routines.svelte.ts';
  import { daysAWeekText } from './routine-text.ts';
  import { COLOR_NAMES } from './routine-words.ts';

  interface Props {
    open: boolean;
    store: RoutinesStore;
    /** The routine changed; none, one is made. */
    routine?: RoutineView | undefined;
    returnFocus?: () => HTMLElement | null | undefined;
  }

  let { open = $bindable(), store, routine, returnFocus }: Props = $props();

  const uid = $props.id();
  let title = $state('');
  let icon = $state('');
  let color = $state<RoutineColor>('green');
  let kind = $state<RoutineKind>('check');
  let unit = $state('');
  let target = $state(1);
  let days = $state(5);
  let saving = $state(false);
  let failed = $state(false);
  let confirmingDelete = $state(false);

  $effect(() => {
    if (!open) return;
    const shown = routine;
    untrack(() => {
      title = shown?.title ?? '';
      icon = shown?.icon ?? '';
      color = shown?.color ?? 'green';
      kind = shown?.kind ?? 'check';
      unit = shown?.unit ?? '';
      target = shown?.targetValue ?? 1;
      days = shown?.targetDaysPerWeek ?? 5;
      saving = false;
      failed = false;
      confirmingDelete = false;
    });
  });

  async function act(run: () => Promise<unknown>): Promise<void> {
    saving = true;
    failed = false;
    try {
      await run();
      open = false;
    } catch {
      failed = true;
    } finally {
      saving = false;
    }
  }

  function submit(event: SubmitEvent): void {
    event.preventDefault();
    const metric = kind === 'metric';
    const fields = {
      title: title.trim(),
      icon: icon.trim(),
      color,
      unit: metric ? unit.trim() : '',
      targetValue: metric ? target : 1,
      targetDaysPerWeek: days,
    };
    const shown = routine;
    void act(() => (shown ? store.patch(shown.id, fields) : store.create({ ...fields, kind })));
  }
</script>

<RoutineSurface
  bind:open
  title={routine ? m.routine_editor_edit() : m.routine_editor_new()}
  hue={color}
  testId="routine-editor"
  {returnFocus}
>
  <form class="form" onsubmit={submit}>
    <div class="row">
      <label class="field grow">
        <span>{m.routine_field_title()}</span>
        <input
          bind:value={title}
          required
          maxlength={ROUTINES.titleMaxChars}
          placeholder={m.routine_field_title_placeholder()}
          data-testid="routine-title-input"
        />
      </label>
      <label class="field icon">
        <span>{m.routine_field_icon()}</span>
        <input
          bind:value={icon}
          maxlength={ROUTINES.iconMaxChars}
          placeholder="🏃"
          data-testid="routine-icon-input"
        />
      </label>
    </div>

    <fieldset class="field">
      <legend>{m.routine_field_color()}</legend>
      <div class="swatches">
        {#each ROUTINE_COLORS as hue (hue)}
          <label class="swatch" data-hue={hue} title={COLOR_NAMES[hue]()}>
            <input type="radio" name="{uid}-color" value={hue} bind:group={color} />
            <span class="sr-only">{COLOR_NAMES[hue]()}</span>
          </label>
        {/each}
      </div>
    </fieldset>

    {#if !routine}
      <fieldset class="field">
        <legend>{m.routine_field_kind()}</legend>
        <div class="choices">
          {#each ['check', 'metric'] as const as one (one)}
            <label class="choice">
              <input
                type="radio"
                name="{uid}-kind"
                value={one}
                bind:group={kind}
                data-testid="routine-kind-{one}"
              />
              <span>{one === 'check' ? m.routine_kind_check() : m.routine_kind_metric()}</span>
            </label>
          {/each}
        </div>
      </fieldset>
    {/if}

    {#if kind === 'metric'}
      <div class="row">
        <label class="field grow">
          <span>{m.routine_field_target()}</span>
          <input
            type="number"
            bind:value={target}
            min="0.01"
            max={ROUTINES.valueMax}
            step="any"
            required
            inputmode="decimal"
            data-testid="routine-target-input"
          />
        </label>
        <label class="field grow">
          <span>{m.routine_field_unit()}</span>
          <input
            bind:value={unit}
            maxlength={ROUTINES.unitMaxChars}
            placeholder={m.routine_field_unit_placeholder()}
            data-testid="routine-unit-input"
          />
        </label>
      </div>
    {/if}

    <fieldset class="field">
      <legend>{m.routine_field_days()}</legend>
      <div class="days">
        {#each [1, 2, 3, 4, 5, 6, 7] as count (count)}
          <label class="choice day" title={daysAWeekText(count)}>
            <input type="radio" name="{uid}-days" value={count} bind:group={days} />
            <span aria-hidden="true">{count}</span>
            <span class="sr-only">{daysAWeekText(count)}</span>
          </label>
        {/each}
      </div>
    </fieldset>

    {#if failed}
      <p class="failed" role="alert">{m.routine_save_failed()}</p>
    {/if}

    <div class="actions">
      {#if routine}
        <div class="lifecycle">
          <Button
            type="button"
            variant="ghost"
            size="sm"
            class="roomy:min-h-touch"
            disabled={saving}
            data-testid="routine-archive"
            onclick={() => {
              const shown = routine;
              void act(() => store.patch(shown.id, { archived: true }));
            }}
          >
            {m.routine_archive()}
          </Button>
          <Button
            type="button"
            variant={confirmingDelete ? 'destructive' : 'ghost'}
            size="sm"
            class="roomy:min-h-touch"
            disabled={saving}
            data-testid="routine-delete"
            onclick={() => {
              const shown = routine;
              if (!confirmingDelete) confirmingDelete = true;
              else void act(() => store.remove(shown.id));
            }}
          >
            {confirmingDelete ? m.routine_delete_confirm() : m.routine_delete()}
          </Button>
        </div>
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
      <Button
        type="submit"
        size="sm"
        class="roomy:min-h-touch"
        disabled={saving || !title.trim()}
        data-testid="routine-save"
      >
        {routine ? m.routine_save() : m.routine_create()}
      </Button>
    </div>
    {#if confirmingDelete}
      <p class="warning" role="status">{m.routine_delete_body()}</p>
    {/if}
  </form>
</RoutineSurface>

<style>
  .form {
    display: grid;
    gap: 1rem;
  }

  .row {
    display: flex;
    flex-wrap: wrap;
    gap: 0.75rem;
  }

  .field {
    display: grid;
    min-width: 0;
    gap: 0.375rem;
    font-size: 0.875rem;
  }

  .field > span,
  legend {
    margin-bottom: 0.375rem;
    color: var(--muted-foreground);
    font-size: 0.8125rem;
    font-weight: 500;
  }

  .grow {
    flex: 1 1 10rem;
  }

  .icon {
    flex: 0 0 5rem;
  }

  input:not([type='radio']) {
    min-height: var(--spacing-touch);
    padding-inline: 0.75rem;
    border: 1px solid var(--input);
    border-radius: 0.5rem;
    background: transparent;
    font-size: var(--text-base);
  }

  @media (pointer: fine) and (min-width: 48rem) {
    input:not([type='radio']) {
      font-size: 0.875rem;
    }
  }

  input:focus-visible {
    outline: 2px solid var(--ring);
    outline-offset: 1px;
  }

  .swatches,
  .choices,
  .days {
    display: flex;
    flex-wrap: wrap;
    gap: 0.5rem;
  }

  .swatch {
    position: relative;
    width: var(--spacing-touch);
    height: var(--spacing-touch);
    border: 2px solid transparent;
    border-radius: 50%;
    background: var(--hue);
    background-clip: content-box;
    padding: 4px;
    cursor: pointer;
  }

  .swatch:has(input:checked) {
    border-color: var(--foreground);
  }

  .swatch:has(input:focus-visible),
  .choice:has(input:focus-visible) {
    outline: 2px solid var(--ring);
    outline-offset: 2px;
  }

  .swatch input,
  .choice input {
    position: absolute;
    opacity: 0;
    pointer-events: none;
  }

  .choice {
    position: relative;
    display: inline-flex;
    min-height: var(--spacing-touch);
    align-items: center;
    justify-content: center;
    padding-inline: 0.875rem;
    border: 1px solid var(--border);
    border-radius: 0.5rem;
    cursor: pointer;
  }

  .choice:has(input:checked) {
    border-color: var(--hue);
    background: var(--hue-soft);
    font-weight: 600;
  }

  .choice.day {
    width: var(--spacing-touch);
    padding: 0;
    font-variant-numeric: tabular-nums;
  }

  .actions {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: flex-end;
    gap: 0.5rem;
  }

  .lifecycle {
    display: flex;
    gap: 0.25rem;
    margin-inline-end: auto;
  }

  .failed {
    color: var(--destructive);
    font-size: 0.875rem;
  }

  .warning {
    color: var(--muted-foreground);
    font-size: 0.8125rem;
  }
</style>
