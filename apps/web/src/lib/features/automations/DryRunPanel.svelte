<!--
  Trying the board's rules on one of its cards: for each rule, in the order
  they run, whether it would run if what fires it happened to the card now,
  and what it would do. The server writes nothing. An answer for a card that
  is no longer the one chosen is let go; one taken is summed up in a status
  line, which a screen reader announces.
-->
<script lang="ts">
  import SubmitButton from '$lib/components/submit-button/SubmitButton.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { BoardAutomations, DryRunRule } from '$lib/state/board-automation-types.ts';

  import Choice from './Choice.svelte';
  import { effectText, type Names } from './rule-draft.ts';
  import { VERDICT_NAMES } from './texts.ts';

  interface Props {
    calls: () => Promise<BoardAutomations>;
    workspaceId: string;
    boardId: string;
    cards: readonly { id: string; title: string }[];
    names: Names;
  }

  let { calls, workspaceId, boardId, cards, names }: Props = $props();

  let cardId = $state('');
  let rules = $state.raw<DryRunRule[] | undefined>(undefined);
  let seq = 0;
  let active = $state(0);
  const trying = $derived(active !== 0);
  let failure = $state('');
  const choices = $derived([
    { value: '', label: m.automation_dry_run_pick() },
    ...cards.map((card) => ({ value: card.id, label: card.title || card.id })),
  ]);

  async function tryRules(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    const asked = cardId;
    if (asked === '' || trying) return;
    const token = ++seq;
    active = token;
    failure = '';
    try {
      const answer = await (await calls()).dryRun(workspaceId, boardId, asked);
      if (active === token && cardId === asked) rules = answer;
    } catch {
      if (active === token && cardId === asked) failure = m.automation_dry_run_failed();
    } finally {
      if (active === token) active = 0;
    }
  }
</script>

<form class="grid gap-3" onsubmit={tryRules} data-testid="automation-dry-run">
  <h3 class="text-base font-semibold">{m.automation_dry_run()}</h3>
  <p class="text-sm text-muted-foreground">{m.automation_dry_run_lead()}</p>
  <Choice
    label={m.automation_dry_run_card()}
    value={cardId}
    options={choices}
    testId="automation-dry-run-card"
    onchange={(chosen: string) => {
      seq += 1;
      active = 0;
      cardId = chosen;
      rules = undefined;
      failure = '';
    }}
  />
  <div class="flex justify-end">
    <SubmitButton
      working={trying}
      disabled={cardId === ''}
      testId="automation-dry-run-go"
      class="roomy:min-w-touch"
    >
      {m.automation_dry_run_go()}
    </SubmitButton>
  </div>
  <p class="text-sm text-destructive empty:hidden" role="alert">{failure}</p>
  <!-- Mounted from the start, so that what it comes to say is announced. -->
  <p class="text-sm empty:hidden" role="status" data-testid="automation-dry-run-said">
    {rules
      ? m.automation_dry_run_said({
          count: String(rules.length),
          fires: String(rules.filter((rule) => rule.verdict === 'fires').length),
        })
      : ''}
  </p>
  {#if rules}
    <ol class="grid gap-2">
      {#each rules as rule (rule.automationId)}
        <li class="grid gap-1 rounded-lg border p-3 text-sm" data-verdict={rule.verdict}>
          <p class="flex flex-wrap items-baseline gap-x-2">
            <span class="font-medium">{rule.name}</span>
            <span class="text-muted-foreground">{VERDICT_NAMES[rule.verdict]()}</span>
          </p>
          <!-- Effects have no identity, and the list is never reordered: the place is the key. -->
          {#each rule.effects as effect, index (index)}
            <p class="min-w-0 break-words">{effectText(effect, names)}</p>
          {/each}
        </li>
      {/each}
    </ol>
  {/if}
</form>
