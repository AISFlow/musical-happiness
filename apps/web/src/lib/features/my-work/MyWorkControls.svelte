<!--
  Over the list of the reader's work: its headline counts, the lenses with how many cards each
  has, the two weeks ahead, what narrows and arranges the one shown, and what chooses its cards.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { WORK_GROUPINGS, WORK_LENSES, WORK_SORTINGS } from '$lib/logic/my-work.ts';
  import type { Container } from '$lib/logic/wire.ts';
  import { Button } from '$lib/ui/button/index.js';
  import { Checkbox } from '$lib/ui/checkbox/index.js';

  import { boardTitle, GROUPING_NAMES, LENS_NAMES, SORTING_NAMES } from './my-work-texts.ts';
  import type { MyWorkView } from './my-work-view.svelte.ts';
  import MyWorkHorizon from './MyWorkHorizon.svelte';

  interface Props {
    view: MyWorkView;
    boards: readonly Container[];
    locale: string;
    /** Cards are being changed together. */
    busy: boolean;
    onChooseShown: () => void;
  }

  let { view, boards, locale, busy, onChooseShown }: Props = $props();

  const uid = $props.id();
  const tiles = $derived([
    { key: 'assigned', label: m.my_work_kpi_assigned(), count: view.tally.open },
    { key: 'overdue', label: m.my_work_overdue(), count: view.tally.overdue },
    { key: 'week', label: m.my_work_kpi_week(), count: view.tally.thisWeek },
    { key: 'completed', label: m.my_work_lens_completed(), count: view.tally.lenses.completed },
  ]);
  const named = <Value extends string>(
    values: readonly Value[],
    names: Record<Value, () => string>,
  ) => values.map((id) => ({ id, name: names[id]() }));
</script>

{#snippet choice<Value extends string>(
  id: string,
  label: string,
  value: Value,
  options: readonly { id: Value; name: string }[],
  onchange: (value: Value) => void,
)}
  <label class="field">
    <span class="text-sm text-muted-foreground">{label}</span>
    <select
      class="h-9 w-full rounded-md border border-input-border bg-background px-3 text-base text-foreground outline-none focus-visible:border-ring focus-visible:ring-[3px] focus-visible:ring-ring/50 fine:md:text-sm roomy:min-h-touch"
      data-testid="my-work-{id}"
      bind:value={() => value, onchange}
    >
      {#each options as option (option.id)}
        <option value={option.id}>{option.name}</option>
      {/each}
    </select>
  </label>
{/snippet}

<section aria-label={m.my_work_kpis()} data-testid="my-work-kpis">
  <dl class="tiles">
    {#each tiles as { key, label, count } (key)}
      <div class="tile" class:late={key === 'overdue' && count > 0} data-kpi={key}>
        <dt>{label}</dt>
        <dd>{count}</dd>
      </div>
    {/each}
  </dl>
</section>

<div class="lenses" role="group" aria-label={m.my_work_lenses()}>
  {#each WORK_LENSES as lens (lens)}
    <Button
      variant="outline"
      aria-pressed={lens === view.lens}
      class="shrink-0 gap-1.5 px-2.5 roomy:h-touch roomy:px-3"
      data-testid="my-work-lens-{lens}"
      onclick={() => {
        view.lens = lens;
      }}
    >
      {LENS_NAMES[lens]()}
      <span class="text-xs text-muted-foreground tabular-nums">{view.lenses[lens]}</span>
    </Button>
  {/each}
</div>

<MyWorkHorizon {view} {locale} />

<div class="tools">
  <div class="field search">
    <input
      type="search"
      aria-label={m.my_work_search()}
      placeholder={m.my_work_search()}
      class="h-9 w-full rounded-md border border-input-border bg-background px-3 text-base text-foreground outline-none focus-visible:border-ring focus-visible:ring-[3px] focus-visible:ring-ring/50 fine:md:text-sm roomy:min-h-touch"
      data-testid="my-work-search"
      bind:value={view.query}
    />
  </div>
  {@render choice(
    'board',
    m.my_work_board(),
    view.boardId ?? '',
    [
      { id: '', name: m.my_work_all_boards() },
      ...boards.map(({ id, title }) => ({ id, name: boardTitle(title) })),
    ],
    (id) => {
      view.only(id || undefined);
    },
  )}
  {@render choice(
    'grouping',
    m.my_work_group(),
    view.grouping,
    named(WORK_GROUPINGS, GROUPING_NAMES),
    (grouping) => {
      view.arrange({ grouping });
    },
  )}
  {@render choice(
    'sorting',
    m.my_work_sort(),
    view.sorting,
    named(WORK_SORTINGS, SORTING_NAMES),
    (sorting) => {
      view.arrange({ sorting });
    },
  )}
  <div class="last">
    {#if view.lens === 'assigned'}
      <Checkbox id="{uid}-done" bind:checked={view.withDone} data-testid="my-work-with-done" />
      <label for="{uid}-done" class="text-sm">{m.my_work_with_done()}</label>
    {/if}
    <Button
      variant="outline"
      class="ml-auto aria-disabled:opacity-50 roomy:min-h-touch"
      disabled={view.items.length === 0}
      aria-disabled={busy ? 'true' : undefined}
      data-testid="my-work-choose-shown"
      onclick={onChooseShown}
    >
      {m.my_work_choose_shown()}
    </Button>
  </div>
</div>

<style>
  .tiles {
    display: grid;
    grid-template-columns: repeat(4, minmax(0, 1fr));
    gap: 0.5rem;
  }

  .tile {
    display: flex;
    flex-direction: column-reverse;
    justify-content: flex-end;
    min-width: 0;
    padding: 0.5rem 0.75rem;
    border-radius: 0.625rem;
    background: var(--muted);
  }

  .tile dt {
    color: var(--muted-foreground);
    font-size: 0.75rem;
    overflow-wrap: anywhere;
  }

  .tile dd {
    font-size: 1.25rem;
    font-weight: 600;
    font-variant-numeric: tabular-nums;
    line-height: 1.3;
  }

  .late dd {
    color: var(--destructive);
  }

  .lenses {
    display: flex;
    flex-wrap: wrap;
    gap: 0.25rem;
  }

  /* Not `aria-pressed:` classes: in the dark the outline button's own `dark:` ones win over them. */
  .lenses :global([aria-pressed='true']) {
    border-color: var(--primary);
    background: color-mix(in oklab, var(--primary) 12%, transparent);
    color: var(--primary);
  }

  .tools {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    align-items: end;
    gap: 0.5rem;
  }

  .field {
    display: grid;
    gap: 0.25rem;
    min-width: 0;
  }

  .last {
    display: flex;
    align-items: center;
    gap: 0.5rem;
    min-height: 2.25rem;
  }

  @container my-work (min-width: 48rem) {
    .tools {
      display: flex;
      flex-wrap: wrap;
    }

    .field {
      flex: 0 1 12rem;
    }

    .search {
      flex: 1 1 16rem;
    }
  }

  @container my-work (max-width: 47.99rem) {
    .search,
    .last {
      grid-column: 1 / -1;
    }

    .tile {
      padding: 0.375rem 0.5rem;
    }

    .field :global(select) {
      padding-inline: 0.5rem 0;
      text-overflow: ellipsis;
    }
  }
</style>
