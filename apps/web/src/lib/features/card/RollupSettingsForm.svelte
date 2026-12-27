<!--
  What a rollup property gathers, one choice after another: its source
  (sub-cards, the reader's time entries, the cards a relation links), the
  relation for linked cards, what it comes to, and the property that needs,
  of the board the gathered cards are on.
-->
<script lang="ts">
  import { untrack } from 'svelte';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import {
    ROLLUP_AGGREGATES,
    rollupProperties,
    rollupReadsProperty,
    rollupRelations,
    rollupToStore,
    type RollupAggregate,
    type RollupSource,
  } from '$lib/logic/computed-rollup.ts';
  import type { PropertyTemplate, RollupSettings } from '$lib/logic/wire.ts';
  import type { BoardStore } from '$lib/state/board.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';

  interface Props {
    board: BoardStore;
    template: PropertyTemplate;
    saving: boolean;
    /** Called at each change of what is chosen: what was said of the last save is over. */
    onEdit: () => void;
    onSave: (rollup: RollupSettings) => void;
  }

  let { board, template, saving, onEdit, onSave }: Props = $props();

  const SELECT =
    'min-h-touch w-full min-w-0 rounded-lg border border-input-border bg-transparent px-2.5 text-base fine:md:text-sm';

  const SOURCES: { value: RollupSource; label: () => string }[] = [
    { value: 'subCards', label: m.rollup_source_subCards },
    { value: 'relation', label: m.rollup_source_relation },
    { value: 'timeEntries', label: m.rollup_source_timeEntries },
  ];
  const AGGREGATES: Record<RollupAggregate, () => string> = {
    count: m.rollup_aggregate_count,
    completedPercent: m.rollup_aggregate_completedPercent,
    sum: m.rollup_aggregate_sum,
    average: m.rollup_aggregate_average,
    min: m.rollup_aggregate_min,
    max: m.rollup_aggregate_max,
    loggedHours: m.rollup_aggregate_loggedHours,
    remainingHours: m.rollup_aggregate_remainingHours,
    varianceHours: m.rollup_aggregate_varianceHours,
  };

  let rollup = $state.raw<RollupSettings>(
    untrack(() => template.rollup ?? { source: 'subCards', aggregate: 'count' }),
  );

  const properties = $derived(board.board?.cardProperties ?? []);
  const relations = $derived(rollupRelations(properties));
  const relation = $derived(relations.find((other) => other.id === rollup.relationPropertyId));
  /** The board the linked cards are on; none where its reader does not see it. */
  const linkedBoard = $derived(
    relation?.pairedBoardId
      ? board.workspace.containers.find((other) => other.id === relation.pairedBoardId)
      : relation && board.board,
  );
  const readable = $derived(
    rollupProperties(
      rollup,
      rollup.source === 'relation' ? (linkedBoard?.cardProperties ?? []) : properties,
      template.id,
    ),
  );
  const needsProperty = $derived(rollupReadsProperty(rollup.aggregate));
  const savable = $derived(
    !saving &&
      (rollup.source !== 'relation' || relation !== undefined) &&
      (!needsProperty || readable.some((other) => other.id === rollup.propertyId)),
  );
  const propertyLabel = $derived.by(() => {
    if (rollup.source === 'timeEntries') return m.rollup_property_estimate();
    if (rollup.source !== 'relation' || !linkedBoard) return m.rollup_property();
    return m.rollup_property_linked({
      board: linkedBoard.title || m['Sidebar.untitled-board'](),
    });
  });

  function choose(next: RollupSettings): void {
    onEdit();
    rollup = next;
    // What the new choice cannot read is let go of, for its reader to choose again.
    if (next.propertyId && !readable.some((other) => other.id === next.propertyId)) {
      rollup = { ...next, propertyId: undefined };
    }
  }

  function chooseSource(source: RollupSource): void {
    const only = relations.length === 1 ? relations[0]?.id : undefined;
    choose({
      source,
      aggregate: ROLLUP_AGGREGATES[source][0] ?? 'count',
      relationPropertyId: source === 'relation' ? only : undefined,
    });
  }
</script>

{#snippet select(
  label: string,
  id: string,
  value: string,
  options: { value: string; label: string }[],
  onChoose: (value: string) => void,
)}
  <label class="grid min-w-0 gap-1 text-sm">
    {label}
    <select
      class={SELECT}
      {value}
      data-testid={id}
      onchange={(event) => {
        onChoose(event.currentTarget.value);
      }}
    >
      {#if !options.some((option) => option.value === value)}
        <option {value} disabled></option>
      {/if}
      {#each options as option (option.value)}
        <option value={option.value}>{option.label}</option>
      {/each}
    </select>
  </label>
{/snippet}

{@render select(
  m.rollup_source(),
  'rollup-source',
  rollup.source,
  SOURCES.map(({ value, label }) => ({ value, label: label() })),
  (value) => {
    chooseSource(value as RollupSource);
  },
)}
{#if rollup.source === 'relation'}
  {#if relations.length === 0}
    <p class="text-sm text-muted-foreground" data-testid="rollup-note">
      {m.rollup_relation_none()}
    </p>
  {:else}
    {@render select(
      m.rollup_relation(),
      'rollup-relation',
      relation?.id ?? '',
      relations.map((other) => ({ value: other.id, label: other.name })),
      (value) => {
        choose({ ...rollup, relationPropertyId: value });
      },
    )}
    {#if relation && !linkedBoard}
      <p class="text-sm text-muted-foreground" data-testid="rollup-note">
        {m.rollup_relation_unread()}
      </p>
    {/if}
  {/if}
{/if}
{@render select(
  m.rollup_aggregate(),
  'rollup-aggregate',
  rollup.aggregate,
  ROLLUP_AGGREGATES[rollup.source].map((value) => ({ value, label: AGGREGATES[value]() })),
  (value) => {
    choose({ ...rollup, aggregate: value as RollupAggregate });
  },
)}
{#if needsProperty && readable.length === 0 && (rollup.source !== 'relation' || linkedBoard)}
  <p class="text-sm text-muted-foreground" data-testid="rollup-note">{m.rollup_property_none()}</p>
{:else if needsProperty}
  {@render select(
    propertyLabel,
    'rollup-property',
    readable.some((other) => other.id === rollup.propertyId) ? (rollup.propertyId ?? '') : '',
    readable.map((other) => ({ value: other.id, label: other.name })),
    (value) => {
      choose({ ...rollup, propertyId: value });
    },
  )}
{/if}
<Button
  size="sm"
  disabled={!savable}
  data-testid="rollup-save"
  onclick={() => {
    onSave(rollupToStore(rollup));
  }}
>
  {m.rollup_save()}
</Button>
