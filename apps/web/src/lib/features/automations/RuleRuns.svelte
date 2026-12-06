<!--
  The log of a rule: its last runs, the newest first, each with when, how it
  ended, the card it ran on, and what it did or why it did nothing. Read as
  it opens.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { displayDateTime, type DisplayContext } from '$lib/logic/format.ts';
  import type {
    Automation,
    AutomationRun,
    BoardAutomations,
  } from '$lib/state/board-automation-types.ts';

  import { effectText, type Names } from './rule-draft.ts';
  import { OUTCOME_NAMES, REASON_NAMES } from './texts.ts';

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
  <ol class="grid gap-2" data-testid="automation-runs">
    {#each runs as run (run.id)}
      <li class="grid gap-1 rounded-lg border p-3 text-sm" data-outcome={run.outcome}>
        <p class="flex flex-wrap items-baseline gap-x-2">
          <span class="font-medium">{OUTCOME_NAMES[run.outcome]()}</span>
          <time
            class="text-xs text-muted-foreground"
            datetime={new Date(run.createdAt).toISOString()}
          >
            {displayDateTime(run.createdAt, context)}
          </time>
        </p>
        <p class="min-w-0 break-words text-muted-foreground">
          {cardTitle(run.cardId) || run.cardId}
        </p>
        <!-- Effects have no identity, and the list is never reordered: the place is the key. -->
        {#each run.effects as effect, index (index)}
          <p class="min-w-0 break-words">{effectText(effect, names)}</p>
        {/each}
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
