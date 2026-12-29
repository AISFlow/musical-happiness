<!--
  Trying the board's rules, on one of its cards or on a few spread over it: for
  each rule, in the order they run, whether it would run if what fires it
  happened to the card now, and what it would do. The server writes nothing.
  The cards of a sample are asked of one after another, and what is known of
  them shows as it comes. An answer for a trial that is no longer the one asked
  for (another card or way to try chosen, the sheet closed) is let go, and the
  cards left of its sample are not asked of; one taken is summed up in a status
  line, which a screen reader announces.
-->
<script lang="ts">
  import { onDestroy } from 'svelte';

  import SubmitButton from '$lib/components/submit-button/SubmitButton.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { BoardAutomations, DryRunRule } from '$lib/state/board-automation-types.ts';

  import Choice from './Choice.svelte';
  import EffectList from './EffectList.svelte';
  import type { Names } from './rule-draft.ts';
  import { outcomesOf, SAMPLE_MAX, sampleOf, type SampleCard, type Trial } from './sample-run.ts';
  import SampleMatrix from './SampleMatrix.svelte';
  import { VERDICT_NAMES } from './texts.ts';
  import Toggles from './Toggles.svelte';

  interface Props {
    calls: () => Promise<BoardAutomations>;
    workspaceId: string;
    boardId: string;
    cards: readonly SampleCard[];
    names: Names;
  }

  let { calls, workspaceId, boardId, cards, names }: Props = $props();

  type Mode = 'card' | 'sample';
  let mode = $state<Mode>('card');
  let cardId = $state('');
  let rules = $state.raw<DryRunRule[] | undefined>(undefined);
  let trials = $state.raw<Trial[]>([]);
  /** How many cards the sample asked for tries. */
  let sampled = $state(0);
  /** Counts the trials asked for: an answer is taken only by the trial that is still the last. */
  let generation = 0;
  let trying = $state(false);
  let failure = $state('');
  const choices = $derived([
    { value: '', label: m.automation_dry_run_pick() },
    ...cards.map((card) => ({ value: card.id, label: card.title || card.id })),
  ]);
  const modes = [
    { value: 'card', label: m.automations_try_card() },
    { value: 'sample', label: m.automations_try_sample({ count: String(SAMPLE_MAX) }) },
  ] as const;
  const said = $derived.by((): string => {
    if (mode === 'card') {
      if (!rules) return '';
      const fires = rules.filter((rule) => rule.verdict === 'fires').length;
      return m.automation_dry_run_said({ count: String(rules.length), fires: String(fires) });
    }
    if (trying) {
      const at = Math.min(trials.length + 1, sampled);
      return m.automations_sample_progress({ at: String(at), count: String(sampled) });
    }
    if (trials.length === 0) return '';
    const count = trials.filter((trial) => trial.rules).length;
    const fires = outcomesOf(trials).filter((outcome) => outcome.matches.length > 0).length;
    return m.automations_sample_said({ count: String(count), fires: String(fires) });
  });

  /** Lets go of the trial under way and of what the last one said. */
  function forget(): void {
    generation += 1;
    trying = false;
    rules = undefined;
    trials = [];
    failure = '';
  }
  onDestroy(forget);

  /** Asks of one card; undefined where it could not be tried. */
  async function ask(card: string): Promise<DryRunRule[] | undefined> {
    try {
      return await (await calls()).dryRun(workspaceId, boardId, card);
    } catch {
      return undefined;
    }
  }

  async function tryCard(token: number): Promise<void> {
    const answer = await ask(cardId);
    if (generation !== token) return;
    rules = answer;
    if (!answer) failure = m.automation_dry_run_failed();
  }

  async function trySample(token: number): Promise<void> {
    const sample = sampleOf(cards);
    sampled = sample.length;
    for (const card of sample) {
      const answer = await ask(card.id);
      if (generation !== token) return;
      trials = [...trials, { card, rules: answer }];
    }
    if (trials.some((trial) => trial.rules)) return;
    trials = [];
    failure = m.automation_dry_run_failed();
  }

  async function tryRules(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    if (trying || (mode === 'card' ? cardId === '' : cards.length === 0)) return;
    // What the last trial said stays until the one card is answered; a sample starts empty.
    if (mode === 'sample') trials = [];
    failure = '';
    const token = ++generation;
    trying = true;
    await (mode === 'card' ? tryCard(token) : trySample(token));
    if (generation === token) trying = false;
  }
</script>

<form class="grid gap-3" onsubmit={tryRules} data-testid="automation-dry-run">
  <h3 class="text-base font-semibold">{m.automation_dry_run()}</h3>
  <Toggles
    label={m.automations_try_on()}
    choices={modes}
    value={mode}
    testId="automation-try-on"
    onchange={(chosen: Mode) => {
      if (chosen === mode) return;
      forget();
      mode = chosen;
    }}
  />
  <p class="text-sm text-muted-foreground">
    {mode === 'card'
      ? m.automation_dry_run_lead()
      : m.automations_sample_lead({ count: String(SAMPLE_MAX) })}
  </p>
  {#if mode === 'card'}
    <Choice
      label={m.automation_dry_run_card()}
      value={cardId}
      options={choices}
      testId="automation-dry-run-card"
      onchange={(chosen: string) => {
        forget();
        cardId = chosen;
      }}
    />
  {/if}
  <div class="flex justify-end">
    <SubmitButton
      working={trying}
      disabled={mode === 'card' ? cardId === '' : cards.length === 0}
      testId="automation-dry-run-go"
      class="roomy:min-w-touch"
    >
      {m.automation_dry_run_go()}
    </SubmitButton>
  </div>
  <p class="text-sm text-destructive empty:hidden" role="alert">{failure}</p>
  <!-- Mounted from the start, so that what it comes to say is announced. -->
  <p class="text-sm empty:hidden" role="status" data-testid="automation-dry-run-said">{said}</p>
  {#if mode === 'sample'}
    <SampleMatrix {trials} {names} />
  {:else if rules}
    <ol class="grid gap-2">
      {#each rules as rule (rule.automationId)}
        <li class="grid gap-1 rounded-lg border p-3 text-sm" data-verdict={rule.verdict}>
          <p class="flex flex-wrap items-baseline gap-x-2">
            <span class="font-medium">{rule.name}</span>
            <span class="text-muted-foreground">{VERDICT_NAMES[rule.verdict]()}</span>
          </p>
          <EffectList effects={rule.effects} {names} />
        </li>
      {/each}
    </ol>
  {/if}
</form>
