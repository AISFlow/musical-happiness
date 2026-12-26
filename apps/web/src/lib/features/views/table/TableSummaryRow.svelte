<!--
  The summary row at the foot of a table: under each column what its cards come
  to (CalculationCell.svelte), for every card the view shows, whatever group it
  is in. The title counts them and a checkbox says how many are ticked, until
  another calculation is chosen; the other columns say nothing until one is.

  Whoever may change the view chooses, for everyone who opens it.
-->
<script lang="ts">
  import type { DisplayContext } from '$lib/logic/format.ts';
  import type { CalculationOption } from '$lib/logic/properties.ts';
  import { TITLE_COLUMN_ID, type BoardView, type Card } from '$lib/logic/wire.ts';

  import { calculationOf, calculationOptions, calculationResult } from './calculation-names.ts';
  import CalculationCell from './CalculationCell.svelte';
  import type { TableColumn } from './columns.ts';
  import { ROW } from './host.ts';

  interface Props {
    view: BoardView;
    /** Every card the view shows. */
    cards: readonly Card[];
    /** The columns of the table, the title column among them. */
    columns: readonly TableColumn[];
    context: DisplayContext;
    /** The reader may change the view. */
    canEdit: boolean;
    /** Where the row stands among all of a table that is drawn in part. */
    rowIndex: number | undefined;
    /** Stores in the view what was chosen. */
    onChoose: (columnId: string, option: CalculationOption) => void;
  }

  let { view, cards, columns, context, canEdit, rowIndex, onChoose }: Props = $props();
</script>

<div role="rowgroup" data-sticky="bottom" class="sticky bottom-0 z-20">
  <div
    role="row"
    aria-rowindex={rowIndex}
    data-nav-row
    data-row="calculations"
    class={['group/calculations', ROW]}
  >
    {#each columns as { id, template } (id)}
      {@const option = calculationOf(view.fields.columnCalculations, template)}
      <CalculationCell
        {id}
        name={template.name}
        pinned={id === TITLE_COLUMN_ID}
        {option}
        result={calculationResult(option, cards, template, context)}
        options={calculationOptions(template)}
        {canEdit}
        onChoose={(next: CalculationOption) => {
          onChoose(id, next);
        }}
      />
    {/each}
    <div role="presentation" class="border-t bg-background"></div>
  </div>
</div>
