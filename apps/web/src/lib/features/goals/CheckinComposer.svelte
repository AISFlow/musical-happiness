<!--
  The weekly check-in of a goal: its light, then three lines (what moved this
  week, what is in the way, what next week is about). The progress it keeps is
  the goal's as the server reads it for the poster; the fields empty once it is
  posted. On a compact page it sits in a bottom sheet (`GoalDetailPane`).
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { CHECKIN_STATUSES, toneOf } from '$lib/logic/goal-view.ts';
  import type { CheckinStatus, CreateGoalCheckinRequest } from '$lib/state/goal-types.ts';
  import { Button } from '$lib/ui/button/index.js';

  import { statusLabel } from './goal-labels.ts';

  interface Props {
    /** The light the goal has now, which the composer starts from. */
    current: CheckinStatus;
    saving: boolean;
    /** Posts the check-in; whether it was posted. */
    onPost: (request: CreateGoalCheckinRequest) => Promise<boolean>;
  }

  let { current, saving, onPost }: Props = $props();

  const uid = $props.id();
  let status = $derived<CheckinStatus>(current);
  let progressNote = $state('');
  let blockersNote = $state('');
  let nextFocusNote = $state('');
  let failed = $state(false);

  async function submit(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    failed = false;
    const posted = await onPost({ status, progressNote, blockersNote, nextFocusNote });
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
  <label class="line">
    <span>{m.goals_checkin_progress()}</span>
    <textarea rows="2" maxlength="2000" bind:value={progressNote} data-testid="checkin-progress"
    ></textarea>
  </label>
  <label class="line">
    <span>{m.goals_checkin_blockers()}</span>
    <textarea rows="2" maxlength="2000" bind:value={blockersNote} data-testid="checkin-blockers"
    ></textarea>
  </label>
  <label class="line">
    <span>{m.goals_checkin_next()}</span>
    <textarea rows="2" maxlength="2000" bind:value={nextFocusNote} data-testid="checkin-next"
    ></textarea>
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
  textarea {
    width: 100%;
    min-height: 2.75rem;
    padding: 0.5rem;
    border: 1px solid var(--input-border);
    border-radius: var(--radius);
    background: var(--background);
    resize: vertical;
  }
  .failed {
    margin: 0;
    font-size: 0.875rem;
    color: var(--destructive);
  }
</style>
