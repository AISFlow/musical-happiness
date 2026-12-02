<!--
  A Word or Hangul document on a page the width of A4 (794 pixels at 96 per
  inch), or of A4 across ("넓게"), zoomed from 80% to 150%: its paragraphs in
  order (StudioBlockField.svelte), and the paragraphs of a table's cells in
  the table's rows and cells. The page is never wider than the room it is in:
  on a phone it is the screen's width, and the zoom sets the size of its text.

  It draws the document edited, or an older version to be read (`readOnly`).
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';

  import type { Block } from './studio-package.ts';
  import { PAGE_WIDTHS, type PageWidth } from './studio-view.ts';

  import StudioBlockField from './StudioBlockField.svelte';

  interface Props {
    blocks: readonly Block[];
    /** A paragraph's text as edited. */
    textOf: (index: number) => string;
    readOnly: boolean;
    width: PageWidth;
    /** The zoom, in percent. */
    zoom: number;
    onText: (index: number, text: string) => void;
  }

  let { blocks, textOf, readOnly, width, zoom, onText }: Props = $props();

  type Item =
    | { readonly kind: 'block'; readonly index: number }
    | { readonly kind: 'table'; readonly key: number; rows: number[][][] };

  /** The paragraphs in order, those of a table's cells gathered in the table where it first comes. */
  const items = $derived.by((): Item[] => {
    const out: Item[] = [];
    const tables: (number[][][] | undefined)[] = [];
    blocks.forEach((block, index) => {
      const cell = block.cell;
      if (!cell) {
        out.push({ kind: 'block', index });
        return;
      }
      let rows = tables[cell.table];
      if (!rows) {
        rows = [];
        tables[cell.table] = rows;
        out.push({ kind: 'table', key: cell.table, rows });
      }
      const row = (rows[cell.row] ??= []);
      (row[cell.column] ??= []).push(index);
    });
    // A row or cell with no paragraph shown (an object's anchor) is drawn empty, not skipped.
    for (const item of out) {
      if (item.kind !== 'table') continue;
      item.rows = Array.from(item.rows, (row: number[][] | undefined) =>
        Array.from(row ?? [], (cell: number[] | undefined) => cell ?? []),
      );
    }
    return out;
  });

  function labelOf(index: number): string {
    const block = blocks[index];
    if (!block) return '';
    if (block.cell)
      return m.documentStudio_cell({ row: block.cell.row + 1, column: block.cell.column + 1 });
    return block.level > 0
      ? m.documentStudio_heading({ level: block.level })
      : m.documentStudio_paragraph({ number: index + 1 });
  }
</script>

{#snippet field(index: number)}
  {@const block = blocks[index]}
  {#if block}
    <StudioBlockField
      {index}
      text={textOf(index)}
      level={block.level}
      locked={block.locked}
      {readOnly}
      label={labelOf(index)}
      onText={(text: string) => {
        onText(index, text);
      }}
    />
  {/if}
{/snippet}

<article
  class="studio-paper page mx-auto bg-background text-foreground shadow-sm ring-1 ring-border"
  style:width="min({(PAGE_WIDTHS[width] * zoom) / 100}px, 100%)"
  style:font-size="{zoom}%"
  data-testid="studio-paper"
  data-width={width}
>
  {#each items as item (item.kind === 'block' ? `b${item.index}` : `t${item.key}`)}
    {#if item.kind === 'block'}
      {@render field(item.index)}
    {:else}
      <div class="my-1 overflow-x-auto">
        <table class="studio-table w-full border-collapse" data-testid="studio-table">
          <tbody>
            {#each item.rows as row, r (r)}
              <tr>
                {#each row as cell, c (c)}
                  <td class="border border-border p-1">
                    {#each cell as index (index)}
                      {@render field(index)}
                    {/each}
                  </td>
                {/each}
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
    {/if}
  {/each}
</article>

<style>
  /* The page's margins grow with it, as a document's do; in the studio's chunk, not the app's style sheet. */
  .page {
    padding: clamp(1.25rem, 8%, 5rem) clamp(1rem, 7%, 4.5rem);
  }
  .studio-table {
    font-size: 0.95em;
  }
  td {
    vertical-align: top;
  }
</style>
