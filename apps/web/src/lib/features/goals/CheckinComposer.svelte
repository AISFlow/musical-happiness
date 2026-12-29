<!--
  The weekly check-in of a goal: its light, then three lines (what moved this
  week, what is in the way, what next week is about). The progress it keeps is
  the goal's as the server reads it for the poster from its key results; a goal
  without them takes the progress set here. The fields empty once it is posted.
  Over them stands what the last check-in said this week would be about, to be
  answered: one press puts it into the progress. On a compact page it sits in a
  bottom sheet (`GoalsWorkspace`).
-->
<script lang="ts">
  import { tick } from 'svelte';
  import CornerDownLeftIcon from '@lucide/svelte/icons/corner-down-left';

  import { GOALS } from '$lib/api/contract-bounds.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { getLocale } from '$lib/i18n/paraglide/runtime.js';
  import { CHECKIN_STATUSES, toneOf } from '$lib/logic/goal-view.ts';
  import type {
    CheckinStatus,
    CreateGoalCheckinRequest,
    GoalCheckin,
  } from '$lib/state/goal-types.ts';
  import { Button } from '$lib/ui/button/index.js';

  import { statusLabel } from './goal-labels.ts';

  interface Props {
    /** The light the goal has now, which the composer starts from. */
    current: CheckinStatus;
    /**
     * The progress of a goal without key results, which the check-in sets;
     * absent where key results make it.
     */
    manualPercent: number | undefined;
    /** The check-in before this one, whose focus for the week is looked back on. */
    previous?: GoalCheckin | null | undefined;
    saving: boolean;
    /** What is written of the progress, for a draft to be put in it. */
    progressNote?: string;
    /** Posts the check-in; whether it was posted. */
    onPost: (request: CreateGoalCheckinRequest) => Promise<boolean>;
  }

  let {
    current,
    manualPercent,
    previous,
    saving,
    progressNote = $bindable(''),
    onPost,
  }: Props = $props();

  const uid = $props.id();
  let status = $derived<CheckinStatus>(current);
  let percent = $derived(manualPercent ?? 0);
  let blockersNote = $state('');
  let nextFocusNote = $state('');
  let failed = $state(false);
  let progressField = $state<HTMLTextAreaElement>();

  const lastFocus = $derived(previous?.nextFocusNote.trim() ?? '');
  const lastDay = $derived(
    previous &&
      new Intl.DateTimeFormat(getLocale(), { dateStyle: 'medium' }).format(previous.createdAt),
  );
  const pulled = $derived(lastFocus !== '' && progressNote.includes(lastFocus));
  /** The progress with the last focus after what is written of it. */
  const joined = $derived.by(() => {
    const written = progressNote.trimEnd();
    return written ? `${written}\n${lastFocus}` : lastFocus;
  });
  /** How many characters `joined` is over what the server takes, which counts whole characters. */
  const over = $derived(
    pulled ? 0 : Math.max(0, Array.from(joined).length - GOALS.checkinNoteMaxChars),
  );

  /** Brings the reader to the end of the progress, to go on writing from there. */
  export async function writeOn(): Promise<void> {
    await tick();
    progressField?.focus();
    progressField?.setSelectionRange(progressNote.length, progressNote.length);
  }

  /** Takes the last focus into the progress, whole or not at all. */
  async function pullLastFocus(): Promise<void> {
    if (pulled || over > 0) return;
    progressNote = joined;
    await writeOn();
  }

  async function submit(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    failed = false;
    const posted = await onPost({
      status,
      progressNote,
      blockersNote,
      nextFocusNote,
      ...(manualPercent === undefined ? {} : { progressPercent: percent }),
    });
    if (posted) {
      progressNote = '';
      blockersNote = '';
      nextFocusNote = '';
    } else {
      failed = true;
    }
  }
</script>

<form class="composer" data-testid="checkin-composer" onsubmit={submit}>
  {#if lastFocus}
    <div class="last" data-testid="checkin-last-focus">
      <p class="last-day">{m.goals_checkin_last_focus({ date: lastDay ?? '' })}</p>
      <p class="last-note">{lastFocus}</p>
      <Button
        variant="outline"
        size="sm"
        class="roomy:min-h-touch"
        disabled={pulled || over > 0}
        aria-describedby={over > 0 ? `${uid}-over` : undefined}
        data-testid="checkin-pull-focus"
        onclick={() => void pullLastFocus()}
      >
        <CornerDownLeftIcon aria-hidden="true" />
        {m.goals_checkin_pull_focus()}
      </Button>
      {#if over > 0}
        <p id="{uid}-over" data-testid="checkin-focus-over">
          {m.goals_checkin_focus_over({ count: over })}
        </p>
      {/if}
    </div>
  {/if}
  <fieldset>
    <legend>{m.goals_checkin_light()}</legend>
    <div class="lights">
      {#each CHECKIN_STATUSES as light (light)}
        <label class="light" data-tone={toneOf(light)}>
          <input type="radio" name="{uid}-status" value={light} bind:group={status} />
          <span class="dot" aria-hidden="true"></span>
          {statusLabel(light)}
        </label>
      {/each}
    </div>
  </fieldset>
  {#if manualPercent !== undefined}
    <div class="line">
      <span class="percent-label">
        <span id="{uid}-percent">{m.goals_progress_heading()}</span>
        <output for="{uid}-percent-input">{m.goals_progress({ percent })}</output>
      </span>
      <input
        id="{uid}-percent-input"
        type="range"
        min="0"
        max="100"
        step="1"
        bind:value={percent}
        aria-labelledby="{uid}-percent"
        aria-valuetext={m.goals_progress({ percent })}
        data-testid="checkin-percent"
      />
    </div>
  {/if}
  <label class="line">
    <span>{m.goals_checkin_progress()}</span>
    <textarea
      rows="2"
      maxlength={GOALS.checkinNoteMaxChars}
      bind:value={progressNote}
      bind:this={progressField}
      data-testid="checkin-progress"></textarea>
  </label>
  <label class="line">
    <span>{m.goals_checkin_blockers()}</span>
    <textarea
      rows="2"
      maxlength={GOALS.checkinNoteMaxChars}
      bind:value={blockersNote}
      data-testid="checkin-blockers"></textarea>
  </label>
  <label class="line">
    <span>{m.goals_checkin_next()}</span>
    <textarea
      rows="2"
      maxlength={GOALS.checkinNoteMaxChars}
      bind:value={nextFocusNote}
      data-testid="checkin-next"></textarea>
  </label>
  {#if failed}
    <p class="failed" role="alert">{m.goals_error_save()}</p>
  {/if}
  <Button type="submit" class="roomy:min-h-touch" disabled={saving} data-testid="checkin-submit">
    {m.goals_checkin_submit()}
  </Button>
</form>

<style>
  .composer {
    display: grid;
    gap: 0.75rem;
  }
  .last {
    display: grid;
    justify-items: start;
    gap: 0.375rem;
    padding: 0.625rem 0.75rem;
    border: 1px solid var(--border);
    border-inline-start: 3px solid var(--primary);
    border-radius: var(--radius);
    font-size: 0.875rem;
  }
  .last p {
    margin: 0;
  }
  .last-day {
    color: var(--muted-foreground);
    font-size: 0.75rem;
  }
  .last-note {
    max-width: 100%;
    max-height: 7.5rem;
    overflow-y: auto;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }
  fieldset {
    margin: 0;
    padding: 0;
    border: 0;
    min-width: 0;
  }
  legend,
  .line > span {
    margin-bottom: 0.375rem;
    font-size: 0.875rem;
    font-weight: 500;
  }
  .lights {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 0.375rem;
  }
  @media (min-width: 64rem) and (max-width: 89.99rem) {
    .lights {
      grid-template-columns: repeat(4, minmax(0, 1fr));
    }
  }
  .light {
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 0.375rem;
    min-height: 2.75rem;
    padding: 0 0.5rem;
    border: 1px solid var(--border);
    border-radius: var(--radius);
    font-size: 0.875rem;
    cursor: pointer;
  }
  .light:has(input:checked) {
    border-color: var(--primary);
    background: var(--accent);
    font-weight: 600;
  }
  .light:has(input:focus-visible) {
    outline: 2px solid var(--ring);
    outline-offset: 2px;
  }
  .light input {
    position: absolute;
    opacity: 0;
    width: 1px;
    height: 1px;
  }
  .dot {
    flex: 0 0 auto;
    width: 0.625rem;
    height: 0.625rem;
    border-radius: 999px;
  }
  [data-tone='green'] .dot {
    background: var(--option-green);
  }
  [data-tone='yellow'] .dot {
    background: var(--option-yellow);
  }
  [data-tone='red'] .dot {
    background: var(--option-red);
  }
  [data-tone='blue'] .dot {
    background: var(--option-blue);
  }
  .line {
    display: grid;
  }
  .percent-label {
    display: flex;
    justify-content: space-between;
    gap: 0.5rem;
  }
  .percent-label output {
    font-weight: 400;
    font-variant-numeric: tabular-nums;
    color: var(--muted-foreground);
  }
  input[type='range'] {
    width: 100%;
    min-height: 2.75rem;
    accent-color: var(--primary);
  }
  textarea {
    width: 100%;
    /* Two lines, and as many as are written up to a point: a draft is there to be read over. */
    field-sizing: content;
    min-height: 4rem;
    max-height: 20rem;
    padding: 0.5rem;
    border: 1px solid var(--input-border);
    border-radius: var(--radius);
    background: var(--background);
    font-size: var(--text-base);
    resize: vertical;
  }
  @media (pointer: fine) and (min-width: 48rem) {
    textarea {
      font-size: var(--text-sm);
    }
  }
  .failed {
    margin: 0;
    font-size: 0.875rem;
    color: var(--destructive);
  }
</style>
