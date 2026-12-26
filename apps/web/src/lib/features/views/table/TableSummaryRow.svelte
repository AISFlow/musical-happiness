<!--
  The summary row at the foot of a table: under each column what its cards come
  to (CalculationCell.svelte), for every card the view shows, whatever group it
  is in. The title counts them and a checkbox says how many are ticked, until
  another calculation is chosen; the other columns say nothing until one is.

  Whoever may change the view chooses for everyone who opens it. Any other
  reader chooses for themselves, on this device (../own-choices.svelte.ts):
  what they choose stands in place of what the view says, on their screen only.
-->
<script lang="ts" module>
  import { OwnChoices } from '../own-choices.svelte.ts';

  const readersCalculations = new OwnChoices('table-calculation');
</script>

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
    /** Who looks at the table: none on a public link. */
    reader: string | undefined;
    /** The reader may change the view. */
    canEdit: boolean;
    /** Where the row stands among all of a table that is drawn in part. */
    rowIndex: number | undefined;
    /** Stores what an editor chose in the view. */
    onChoose: (columnId: string, option: CalculationOption) => void;
  }

  let { view, cards, columns, context, reader, canEdit, rowIndex, onChoose }: Props = $props();

  /** What the view says, with what a reader who may not change it chose over it. */
  const chosen = $derived.by((): Readonly<Record<string, string>> => {
    const stored = view.fields.columnCalculations;
    if (canEdit) return stored;
    const own = columns.flatMap(({ id }): [string, string][] => {
      const option = readersCalculations.get(reader, view.id, id);
      return option === undefined ? [] : [[id, option]];
    });
    return { ...stored, ...Object.fromEntries(own) };
  });

  function choose(columnId: string, option: CalculationOption): void {
    if (canEdit) onChoose(columnId, option);
    else readersCalculations.set(reader, view.id, columnId, option);
  }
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
      {@const option = calculationOf(chosen, template)}
      <CalculationCell
        {id}
        name={template.name}
        pinned={id === TITLE_COLUMN_ID}
        {option}
        result={calculationResult(option, cards, template, context)}
        options={calculationOptions(template)}
        onChoose={(next: CalculationOption) => {
          choose(id, next);
        }}
      />
    {/each}
    <div role="presentation" class="border-t bg-background"></div>
  </div>
</div>
