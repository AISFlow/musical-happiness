<!--
  How long the document is, in the studio's panel: its characters, words and
  paragraphs, about how many pages of A4 and minutes to read that is, and how
  far it is from the length its writer means it to be. The goal is set here,
  in characters or in words, changed and cleared; where it is not kept on this
  browser (a diary's file, one of the own space, storage off), it says so.
-->
<script lang="ts">
  import { onMount, tick } from 'svelte';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { getLocale } from '$lib/i18n/paraglide/runtime.js';
  import { isComposing } from '$lib/keys.ts';
  import { Button } from '$lib/ui/button/index.js';
  import { Input } from '$lib/ui/input/index.js';

  import {
    lengthOf,
    progressOf,
    TARGET_MAX,
    targetOf,
    type BudgetProgress,
    type BudgetUnit,
  } from './studio-budget.ts';
  import type { StudioGoal } from './studio-goal.svelte.ts';
  import type { Stats } from './studio-outline.ts';

  interface Props {
    goal: StudioGoal;
    stats: Stats;
    /** The document's text: its paragraphs', or a text file's whole. */
    texts: readonly string[];
  }

  let { goal, stats, texts }: Props = $props();

  onMount(() => {
    goal.refresh();
  });

  const uid = $props.id();
  const numbers = new Intl.NumberFormat(getLocale());
  const count = (value: number): string => numbers.format(value);

  const length = $derived(lengthOf(stats, texts));
  const progress = $derived(goal.budget && progressOf(goal.budget, stats));
  const progressText = $derived(
    progress
      ? m.viewer_studio_goal_progress({
          current: count(progress.current),
          target: count(progress.target),
          percent: count(progress.percent),
        })
      : '',
  );

  /** The goal being set: what is typed, and whether it was refused. */
  let editing = $state(false);
  let typed = $state('');
  let unit = $state<BudgetUnit>('chars');
  let refused = $state(false);
  let stays = $state(false);
  let field = $state<HTMLInputElement | null>(null);
  let opener = $state<HTMLElement | null>(null);

  async function edit(): Promise<void> {
    typed = goal.budget ? String(goal.budget.target) : '';
    unit = goal.budget?.unit ?? 'chars';
    [editing, refused, stays] = [true, false, false];
    await tick();
    field?.focus();
  }

  /** The form goes, and the focus is on the button that opens it again. */
  async function done(): Promise<void> {
    editing = false;
    await tick();
    opener?.focus();
  }

  function submit(event: SubmitEvent): void {
    event.preventDefault();
    const target = targetOf(typed);
    refused = target === undefined;
    if (target === undefined) {
      field?.focus();
      return;
    }
    goal.set({ unit, target });
    void done();
  }

  function onkeydown(event: KeyboardEvent): void {
    if (event.key !== 'Escape' || isComposing(event)) return;
    event.preventDefault();
    void done();
  }

  function clear(): void {
    stays = !goal.set(undefined);
    void done();
  }

  /** What is left to write, or what is too much. */
  function standing({ remaining, overBy }: BudgetProgress, of: BudgetUnit): string {
    const chars = of === 'chars';
    if (remaining > 0) {
      const left = { count: count(remaining) };
      return chars ? m.viewer_studio_goal_chars_left(left) : m.viewer_studio_goal_words_left(left);
    }
    if (overBy === 0) return m.viewer_studio_goal_met();
    const over = { count: count(overBy) };
    return chars ? m.viewer_studio_goal_chars_over(over) : m.viewer_studio_goal_words_over(over);
  }
</script>

<svelte:window
  onstorage={(event: StorageEvent) => {
    goal.follow(event.key);
  }}
/>

{#snippet figure(name: string, value: string, testid: string)}
  <dt class="text-muted-foreground">{name}</dt>
  <dd class="text-right tabular-nums" data-testid="studio-stats-{testid}">{value}</dd>
{/snippet}

<dl class="stats grid gap-x-3 gap-y-1 text-sm" data-testid="studio-stats">
  {@render figure(m.documentStudio_stats_characters(), count(stats.characters), 'characters')}
  {@render figure(m.documentStudio_stats_words(), count(stats.words), 'words')}
  {@render figure(m.documentStudio_stats_paragraphs(), count(stats.paragraphs), 'paragraphs')}
  {@render figure(
    m.viewer_studio_pages(),
    m.viewer_studio_pages_value({ count: count(length.pages) }),
    'pages',
  )}
  {@render figure(
    m.editor_info_reading(),
    m.viewer_studio_minutes_value({ count: count(length.minutes) }),
    'minutes',
  )}
</dl>

<section class="grid gap-2 text-sm" aria-labelledby="{uid}-goal" data-testid="studio-goal">
  <h3 id="{uid}-goal" class={goal.budget || editing ? 'font-medium' : 'sr-only'}>
    {m.viewer_studio_goal()}
  </h3>
  {#if editing}
    <form class="grid gap-2" novalidate onsubmit={submit} data-testid="studio-goal-form">
      <div class="flex items-center gap-2">
        <Input
          bind:ref={field}
          bind:value={typed}
          class="flex-1 roomy:min-h-touch"
          inputmode="numeric"
          autocomplete="off"
          aria-labelledby="{uid}-goal"
          aria-invalid={refused}
          aria-describedby={refused ? `${uid}-refused` : undefined}
          data-testid="studio-goal-target"
          {onkeydown}
        />
        <select
          bind:value={unit}
          class="h-8 min-w-0 rounded-lg border border-input-border bg-transparent pr-8 pl-2 text-base text-foreground focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/50 focus-visible:outline-none dark:bg-input/30 fine:md:text-sm roomy:min-h-touch"
          aria-label={m.viewer_studio_goal_unit()}
          data-testid="studio-goal-unit"
          {onkeydown}
        >
          <option value="chars">{m.documentStudio_stats_characters()}</option>
          <option value="words">{m.documentStudio_stats_words()}</option>
        </select>
      </div>
      {#if refused}
        <p id="{uid}-refused" class="text-xs text-destructive" role="alert">
          {m.viewer_studio_goal_invalid({ max: count(TARGET_MAX) })}
        </p>
      {/if}
      <div class="flex flex-wrap gap-2">
        <Button type="submit" size="sm" class="roomy:min-h-touch" data-testid="studio-goal-save">
          {m.viewer_studio_goal_save()}
        </Button>
        <Button
          variant="outline"
          size="sm"
          class="roomy:min-h-touch"
          data-testid="studio-goal-cancel"
          onclick={done}
        >
          {m.viewer_studio_goal_cancel()}
        </Button>
      </div>
    </form>
  {:else}
    {#if goal.budget && progress}
      <p class="tabular-nums" data-testid="studio-goal-progress">{progressText}</p>
      <div
        role="progressbar"
        aria-labelledby="{uid}-goal"
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={Math.min(100, progress.percent)}
        aria-valuetext={progressText}
        class="h-1.5 w-full overflow-hidden rounded-full bg-muted"
        data-testid="studio-goal-bar"
      >
        <div
          class={[
            'h-full rounded-full transition-[width] duration-200 motion-reduce:transition-none',
            progress.overBy > 0 ? 'bg-destructive' : 'bg-primary',
          ]}
          style:width="{Math.min(100, progress.percent)}%"
        ></div>
      </div>
      <p
        class={[
          'text-xs tabular-nums',
          progress.overBy > 0 ? 'text-destructive' : 'text-muted-foreground',
        ]}
        data-testid="studio-goal-standing"
      >
        {standing(progress, goal.budget.unit)}
      </p>
      {#if !goal.kept}
        <p class="text-xs text-muted-foreground" data-testid="studio-goal-unkept">
          {m.viewer_studio_goal_unkept()}
        </p>
      {/if}
      {#if stays}
        <p class="text-xs text-destructive" role="alert">{m.app_problem_save()}</p>
      {/if}
    {/if}
    <div class="flex flex-wrap gap-2">
      <Button
        bind:ref={opener}
        variant="outline"
        size="sm"
        class="roomy:min-h-touch"
        data-testid="studio-goal-edit"
        onclick={edit}
      >
        {goal.budget ? m.viewer_studio_goal_change() : m.viewer_studio_goal_set()}
      </Button>
      {#if goal.budget}
        <Button
          variant="outline"
          size="sm"
          class="roomy:min-h-touch"
          data-testid="studio-goal-clear"
          onclick={clear}
        >
          {m.viewer_studio_goal_clear()}
        </Button>
      {/if}
    </div>
  {/if}
</section>

<style>
  /* Each figure's name, and its number at the end of the line. */
  .stats {
    grid-template-columns: 1fr auto;
  }
</style>
