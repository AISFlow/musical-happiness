<!--
  The log of a rule: its last runs, the newest first, each with when, how it
  ended, the card it ran on, and what it did or why it did nothing. Read as
  it opens. The runs that did something and those that did not can be shown
  apart, each with how many there are, and those shown copy as Markdown.
-->
<script lang="ts">
  import CopyButton from '$lib/components/copy-button/CopyButton.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { displayDateTime, type DisplayContext } from '$lib/logic/format.ts';
  import type {
    Automation,
    AutomationRun,
    BoardAutomations,
  } from '$lib/state/board-automation-types.ts';

  import EffectList from './EffectList.svelte';
  import type { Names } from './rule-draft.ts';
  import { FILTER_NAMES, RUN_FILTERS, runLogMarkdown, runsOf, type RunFilter } from './run-log.ts';
  import { OUTCOME_NAMES, REASON_NAMES } from './texts.ts';
  import Toggles from './Toggles.svelte';

  interface Props {
    calls: () => Promise<BoardAutomations>;
    workspaceId: string;
    rule: Automation;
    names: Names;
    context: DisplayContext;
    /** The title of a card of the board, if it is there. */
    cardTitle: (cardId: string) => string | undefined;
  }

  let { calls, workspaceId, rule, names, context, cardTitle }: Props = $props();

  let runs = $state.raw<AutomationRun[]>([]);
  let loaded = $state(false);
  let failure = $state('');
  let filter = $state<RunFilter>('all');
  const shown = $derived(runsOf(runs, filter));
  const filters = $derived(
    RUN_FILTERS.map((value) => ({
      value,
      label: `${FILTER_NAMES[value]()} ${String(runsOf(runs, value).length)}`,
    })),
  );
  /** A card by its title, or by its identifier where the board no longer has it. */
  const cardName = (cardId: string): string => cardTitle(cardId) || cardId;
  const report = $derived(runLogMarkdown({ rule, runs: shown, filter, names, context, cardName }));

  async function load(): Promise<void> {
    try {
      runs = await (await calls()).runs(workspaceId, rule.boardId, rule.id);
    } catch {
      failure = m.automation_load_failed();
    } finally {
      loaded = true;
    }
  }
  void load();
</script>

<section class="grid gap-3" aria-label={m.automation_runs({ name: rule.name })}>
  <h3 class="text-base font-semibold">{m.automation_runs({ name: rule.name })}</h3>
  {#if loaded && runs.length === 0 && !failure}
    <p class="text-sm text-muted-foreground">{m.automation_runs_empty()}</p>
  {/if}
  {#if runs.length > 0}
    <Toggles
      label={m.automations_runs_filter()}
      choices={filters}
      value={filter}
      testId="automation-runs-filter"
      onchange={(chosen: RunFilter) => {
        filter = chosen;
      }}
    />
    <div class="flex">
      <CopyButton
        text={report}
        label={m.automations_runs_copy()}
        class="roomy:min-h-touch"
        testId="automation-runs-copy"
        onCopied={() => (failure = '')}
        onFailed={() => (failure = m.automations_runs_copy_failed())}
      />
    </div>
    {#if shown.length === 0}
      <p class="text-sm text-muted-foreground">{m.automations_runs_none()}</p>
    {/if}
  {/if}
  <ol class="grid gap-2" data-testid="automation-runs">
    {#each shown as run (run.id)}
      <li class="grid gap-1 rounded-lg border p-3 text-sm" data-outcome={run.outcome}>
        <p class="min-w-0 font-medium break-words" data-testid="automation-run-card">
          {cardName(run.cardId)}
        </p>
        <p class="flex flex-wrap items-baseline gap-x-2">
          <span>{OUTCOME_NAMES[run.outcome]()}</span>
          <time
            class="text-xs text-muted-foreground"
            datetime={new Date(run.createdAt).toISOString()}
          >
            {displayDateTime(run.createdAt, context)}
          </time>
        </p>
        <EffectList effects={run.effects} {names} />
        {#if run.reason}
          <p class="min-w-0 break-words text-muted-foreground" data-reason={run.reason}>
            {REASON_NAMES[run.reason]()}
          </p>
        {/if}
      </li>
    {/each}
  </ol>
  <p class="text-sm text-destructive empty:hidden" role="alert">{failure}</p>
</section>
