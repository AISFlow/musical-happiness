<!--
  Saves the whole extraction to Drive: the server streams it from the service into a file
  attached to a new card of a board of the workspace, as CSV or Parquet, and says where.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { Container } from '$lib/logic/wire.ts';
  import type { AccountingExportFormat } from '$lib/state/accounting-types.ts';
  import { Button } from '$lib/ui/button/index.js';
  import { Input } from '$lib/ui/input/index.js';
  import { Label } from '$lib/ui/label/index.js';

  import { problemText } from './problem-text.ts';
  import type { AccountingWorkbench } from './workbench.svelte.ts';

  interface Props {
    bench: AccountingWorkbench;
    /** The boards of the workspace a card can be made on. */
    boards: readonly Container[];
    /** Where the card the file was attached to opens. */
    cardHref: (boardId: string, cardId: string) => string;
    /** Navigates to the card inside the SPA on unmodified primary clicks. */
    onOpenCard?: (boardId: string, cardId: string) => void;
  }

  let { bench, boards, cardHref, onOpenCard }: Props = $props();

  const uid = $props.id();
  const SELECT =
    'h-9 rounded-lg border border-input-border bg-transparent pr-8 pl-2 text-base focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/50 focus-visible:outline-none disabled:opacity-50 dark:bg-input/30 fine:md:text-sm roomy:min-h-touch';

  let chosenBoard = $state('');
  let name = $state('accounting-extract');

  /** The board chosen, or the first while none is. */
  const board = $derived(boards.find((one) => one.id === chosenBoard) ?? boards[0]);
  const stored = $derived(bench.exported);

  function save(format: AccountingExportFormat): void {
    if (!board) return;
    const trimmed = name.trim();
    const candidate = trimmed === '' ? 'accounting-extract' : trimmed;
    // Never pre-append extensions onto directory/dot names so server CleanFilename rejects them.
    const cleaned = /[\\/]$|^\.{1,2}$/.test(candidate)
      ? candidate
      : candidate.replace(/\.(csv|parquet)$/i, '') || candidate;
    void bench.exportTo(format, board.id, cleaned);
  }

  function handleCardClick(event: MouseEvent, boardId: string, cardId: string): void {
    if (
      !onOpenCard ||
      event.button !== 0 ||
      event.metaKey ||
      event.ctrlKey ||
      event.shiftKey ||
      event.altKey
    ) {
      return;
    }
    event.preventDefault();
    onOpenCard(boardId, cardId);
  }
</script>

<section
  class="grid gap-3 rounded-lg border bg-card p-4"
  aria-labelledby="{uid}-title"
  data-testid="accounting-export"
>
  <div class="grid gap-1">
    <h2 id="{uid}-title" class="text-base font-semibold">{m.accounting_export()}</h2>
    <p class="text-xs text-muted-foreground">{m.accounting_export_hint()}</p>
  </div>
  {#if boards.length === 0}
    <p class="text-sm text-muted-foreground">{m.accounting_export_no_board()}</p>
  {:else}
    <div class="fields">
      <div class="grid gap-1.5">
        <Label for="{uid}-board">{m.accounting_export_board()}</Label>
        <select
          id="{uid}-board"
          class={SELECT}
          bind:value={() => board?.id ?? '', (id: string) => (chosenBoard = id)}
          data-testid="accounting-export-board"
        >
          {#each boards as one (one.id)}
            <option value={one.id}>{one.title}</option>
          {/each}
        </select>
      </div>
      <div class="grid gap-1.5">
        <Label for="{uid}-name">{m.accounting_export_name()}</Label>
        <Input
          id="{uid}-name"
          bind:value={name}
          maxlength={200}
          spellcheck={false}
          class="roomy:h-touch roomy:text-base"
          data-testid="accounting-export-name"
        />
      </div>
    </div>
    <div class="flex flex-wrap items-center gap-2">
      <Button
        class="roomy:min-h-touch"
        disabled={bench.exporting}
        data-testid="accounting-export-csv"
        onclick={() => {
          save('csv');
        }}
      >
        {bench.exporting ? m.accounting_exporting() : m.accounting_export_csv()}
      </Button>
      <Button
        variant="outline"
        class="roomy:min-h-touch"
        disabled={bench.exporting}
        data-testid="accounting-export-parquet"
        onclick={() => {
          save('parquet');
        }}
      >
        {m.accounting_export_parquet()}
      </Button>
    </div>
  {/if}
  {#if bench.exportProblem}
    <p class="text-sm text-destructive" role="alert" data-testid="accounting-export-problem">
      {problemText(bench.exportProblem)}
    </p>
  {:else if stored}
    <p class="text-sm" role="status" data-testid="accounting-exported">
      {m.accounting_exported({
        name: stored.name,
        rows: stored.rows === undefined ? '—' : String(stored.rows),
      })}
      <a
        class="underline"
        href={cardHref(stored.containerId, stored.cardId)}
        onclick={(event) => {
          handleCardClick(event, stored.containerId, stored.cardId);
        }}
      >
        {m.accounting_exported_open()}
      </a>
    </p>
  {/if}
</section>

<style>
  .fields {
    display: grid;
    gap: 0.75rem;
    grid-template-columns: repeat(auto-fit, minmax(12rem, 1fr));
  }
</style>
