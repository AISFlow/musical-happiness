<!--
  What trying the rules on a few cards came to: a table of a line for each rule
  and a column for each card, which are numbered as in the list under it, with
  how many of the cards that answered for it the rule would run on; then, rule by
  rule, what it would change on each. Where it would not run, a letter stands for
  why, which the lines under the table say to who has no pointer to rest on it; a
  screen reader is told in the cell. The table scrolls sideways on its own where
  it is wider than the sheet.
-->
<script lang="ts">
  import CheckIcon from '@lucide/svelte/icons/check';

  import { m } from '$lib/i18n/paraglide/messages.js';

  import EffectList from './EffectList.svelte';
  import type { Names } from './rule-draft.ts';
  import { outcomesOf, type SampleCard, type SampleVerdict, type Trial } from './sample-run.ts';
  import { VERDICT_NAMES } from './texts.ts';

  const SAID: Record<SampleVerdict, () => string> = {
    ...VERDICT_NAMES,
    failed: m.automations_sample_failed,
    absent: m.automations_sample_absent,
  };

  let { trials, names }: { trials: readonly Trial[]; names: Names } = $props();

  const outcomes = $derived(outcomesOf(trials));
  const matched = $derived(outcomes.filter((outcome) => outcome.matches.length > 0));
  const titleOf = (card: SampleCard): string => card.title || m['KanbanCard.untitled']();
  const saidOf = (verdict: SampleVerdict): string => SAID[verdict]();
  /** Why a rule would not run, each reason once: card by card, so that one more moves no letter. */
  const reasons = $derived.by((): SampleVerdict[] => {
    const said = trials.flatMap((_, at) => outcomes.flatMap(({ verdicts }) => verdicts[at] ?? []));
    return [...new Set(said)].filter((verdict) => verdict !== 'fires');
  });
  const letterOf = (verdict: SampleVerdict): string =>
    String.fromCharCode('a'.charCodeAt(0) + reasons.indexOf(verdict));
</script>

{#if outcomes.length > 0}
  <div class="scroll" data-testid="automation-sample-matrix">
    <table class="text-sm">
      <thead>
        <tr>
          <th scope="col">{m.automations_sample_rule()}</th>
          {#each trials as trial, at (trial.card.id)}
            <th scope="col" class="mark" title={titleOf(trial.card)}>
              {at + 1}<span class="sr-only">: {titleOf(trial.card)}</span>
            </th>
          {/each}
          <th scope="col" class="count">{m.automations_sample_matched()}</th>
        </tr>
      </thead>
      <tbody>
        {#each outcomes as outcome (outcome.id)}
          <tr data-rule-id={outcome.id}>
            <th scope="row">{outcome.name}</th>
            <!-- The verdicts are of the cards, in their order: the place is the key. -->
            {#each outcome.verdicts as verdict, at (at)}
              <td class="mark" data-verdict={verdict} title={saidOf(verdict)}>
                {#if verdict === 'fires'}
                  <CheckIcon class="inline size-4" aria-hidden="true" />
                {:else}
                  <span aria-hidden="true">{letterOf(verdict)}</span>
                {/if}
                <span class="sr-only">{saidOf(verdict)}</span>
              </td>
            {/each}
            <td class="count">
              {m.automations_sample_of({
                count: String(outcome.matches.length),
                total: String(outcome.answered),
              })}
            </td>
          </tr>
        {/each}
      </tbody>
    </table>
  </div>
  {#if reasons.length > 0}
    <ul class="legend text-sm text-muted-foreground" data-testid="automation-sample-legend">
      {#each reasons as reason (reason)}
        <li><span aria-hidden="true">{letterOf(reason)}.</span> {saidOf(reason)}</li>
      {/each}
    </ul>
  {/if}
{/if}
{#if trials.length > 0}
  <section class="grid gap-1 text-sm">
    <h4 class="font-semibold">{m.automations_sample_cards()}</h4>
    <ol data-testid="automation-sample-cards">
      {#each trials as trial, at (trial.card.id)}
        <li class="min-w-0 break-words">
          {at + 1}. {titleOf(trial.card)}
          {#if !trial.rules}
            <span class="text-destructive">({m.automations_sample_failed()})</span>
          {/if}
        </li>
      {/each}
    </ol>
  </section>
{/if}
{#if matched.length > 0}
  <section class="grid gap-2 text-sm" data-testid="automation-sample-changes">
    <h4 class="font-semibold">{m.automations_sample_changes()}</h4>
    {#each matched as outcome (outcome.id)}
      <div class="grid gap-2 rounded-lg border p-3" data-rule-id={outcome.id}>
        <p class="font-medium break-words">{outcome.name}</p>
        {#each outcome.matches as match (match.card.id)}
          <div class="grid gap-1">
            <p class="min-w-0 break-words text-muted-foreground">{titleOf(match.card)}</p>
            <EffectList effects={match.effects} {names} />
          </div>
        {/each}
      </div>
    {/each}
  </section>
{/if}

<style>
  .scroll {
    min-width: 0;
    max-width: 100%;
    overflow-x: auto;
    overscroll-behavior-x: contain;
  }
  table {
    width: 100%;
    border-collapse: collapse;
  }
  th,
  td {
    padding: 0.375rem 0.25rem;
    border-bottom: 1px solid var(--border);
    font-weight: 500;
    text-align: start;
  }
  thead th {
    color: var(--muted-foreground);
    vertical-align: bottom;
  }
  tbody th {
    min-width: 6rem;
    overflow-wrap: anywhere;
  }
  .mark {
    min-width: 1.75rem;
    text-align: center;
    font-variant-numeric: tabular-nums;
  }
  [data-verdict] {
    color: var(--muted-foreground);
  }
  [data-verdict='fires'] {
    color: var(--primary);
  }
  .legend {
    display: flex;
    flex-wrap: wrap;
    gap: 0.25rem 1rem;
  }
  .count {
    text-align: end;
    font-variant-numeric: tabular-nums;
  }
</style>
