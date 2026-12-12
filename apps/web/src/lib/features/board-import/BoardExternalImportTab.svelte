<!--
  Board-level Calendar (.ics) and task-manager (Todoist, TickTick, Microsoft To Do)
  importer tab inside `ImportSpreadsheetDialog`. Supports appending cards onto the
  current board (with `.ics` UID deduplication) or creating a new board.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { BoardStore } from '$lib/state/board.svelte.ts';
  import { whileHere } from '$lib/state/here.ts';
  import {
    BOARD_EXTERNAL_FORMATS,
    type BoardExternalFormat,
    type ImportSummary,
  } from '$lib/state/import-types.ts';
  import { Button } from '$lib/ui/button/index.js';
  import * as Dialog from '$lib/ui/dialog/index.js';
  import { Label } from '$lib/ui/label/index.js';

  import { importErrorText, type ImportMode } from './spreadsheet-mapping.ts';

  interface Props {
    board: BoardStore;
    submitting?: boolean;
    onClose: () => void;
    onOpenBoard?: ((boardId: string, viewId: string) => void) | undefined;
  }

  let { board, submitting = $bindable(false), onClose, onOpenBoard }: Props = $props();

  const uid = $props.id();
  let mode = $state<ImportMode>('append');
  let format = $state<BoardExternalFormat>('ics');
  let file = $state<File | undefined>(undefined);
  let errorText = $state<string | undefined>(undefined);
  let summary = $state<ImportSummary | undefined>(undefined);
  let pendingOpen = $state<{ boardId: string; viewId: string } | undefined>(undefined);
  let fileInput = $state<HTMLInputElement | undefined>(undefined);

  const ACCEPT_BY_FORMAT: Record<BoardExternalFormat, string> = {
    ics: '.ics,.ical,text/calendar',
    todoist: '.csv,.json,text/csv,application/json',
    ticktick: '.csv,.json,text/csv,application/json',
    mstodo: '.csv,.json,text/csv,application/json',
  };

  const FORMAT_LABELS: Record<BoardExternalFormat, () => string> = {
    ics: m.shell_import_format_ics,
    todoist: m.shell_import_format_todoist,
    ticktick: m.shell_import_format_ticktick,
    mstodo: m.shell_import_format_mstodo,
  };

  const SELECT =
    'h-9 w-full rounded-md border border-input bg-background px-3 text-base text-foreground outline-none focus-visible:border-ring focus-visible:ring-[3px] focus-visible:ring-ring/50 disabled:cursor-not-allowed disabled:opacity-50 md:text-sm roomy:min-h-touch';

  function finish(): void {
    const made = pendingOpen;
    pendingOpen = undefined;
    onClose();
    if (made) onOpenBoard?.(made.boardId, made.viewId);
  }

  async function submit(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    const chosen = file;
    if (!chosen || submitting) return;
    submitting = true;
    errorText = undefined;
    try {
      const targetBoardId = mode === 'append' ? board.boardId : undefined;
      const reported = Math.max(0, ...board.workspace.problems.map((problem) => problem.id));
      /** Its transfer in the shell's stack, once it began. */
      let begun: number | undefined;
      const run = () =>
        board.workspace.importArchive(
          chosen,
          format,
          { boardId: targetBoardId },
          {
            begun: (id) => {
              begun = id;
            },
          },
        );
      const result = await whileHere(board, () =>
        mode === 'append' ? board.writeJoined(run) : run(),
      );
      if (board.workspace.transfers.list.some((one) => one.id === begun && one.unanswered)) {
        // Its answer was lost once the server held it: its card says so too.
        errorText = m.import_problem_unanswered();
        return;
      }
      if (!result) {
        // A failed import is reported as a problem of the workspace: its error says why.
        const problem = board.workspace.problems.findLast(
          (one) => one.id > reported && one.action === 'import',
        );
        errorText = problem?.error ? importErrorText(problem.error) : m.app_problem_import();
        return;
      }
      if (mode === 'append') {
        await board.refresh();
      } else {
        const createdId = result.containerIds[0];
        if (createdId) {
          // The board is made: it opens at no view if its views cannot be read, which is told.
          const views = await board.workspace.backend.views(createdId).catch((error: unknown) => {
            board.workspace.report('load', error);
            return [];
          });
          pendingOpen = { boardId: createdId, viewId: views[0]?.id ?? '' };
        }
      }
      if (result.skipped.length > 0 || result.warnings.length > 0) {
        summary = result;
        return;
      }
      finish();
    } catch (error) {
      errorText = importErrorText(error);
    } finally {
      submitting = false;
    }
  }
</script>

{#if summary}
  <div class="grid min-w-0 gap-4" data-testid="import-external-result">
    <Dialog.Header>
      <Dialog.Title>{m.board_import_done_title()}</Dialog.Title>
      <Dialog.Description data-testid="import-external-result-count">
        {m.board_import_done_count({ count: summary.imported.cards })}
      </Dialog.Description>
    </Dialog.Header>

    {#if summary.skipped.length > 0}
      <div class="grid min-w-0 gap-1">
        <h3 class="text-sm font-medium">
          {m.shell_import_skipped_summary({ count: summary.skipped.length })}
        </h3>
        <ul
          class="grid max-h-40 list-disc gap-0.5 overflow-y-auto ps-5 text-xs break-words text-muted-foreground"
          data-testid="import-external-skipped"
        >
          {#each summary.skipped.slice(0, 20) as entry, idx (`${idx}:${entry.item}`)}
            <li><span class="font-medium text-foreground">{entry.item}</span>: {entry.reason}</li>
          {/each}
        </ul>
      </div>
    {/if}

    {#if summary.warnings.length > 0}
      <div class="grid min-w-0 gap-1">
        <h3 class="text-sm font-medium">
          {m.shell_import_warnings_summary({ count: summary.warnings.length })}
        </h3>
        <ul
          class="grid max-h-40 list-disc gap-0.5 overflow-y-auto ps-5 text-xs break-words text-muted-foreground"
          data-testid="import-external-warnings"
        >
          {#each summary.warnings.slice(0, 20) as entry, idx (`${idx}:${entry.item}`)}
            <li><span class="font-medium text-foreground">{entry.item}</span>: {entry.reason}</li>
          {/each}
        </ul>
      </div>
    {/if}

    <Dialog.Footer>
      <Button
        type="button"
        class="roomy:min-h-touch"
        data-testid="import-external-done"
        onclick={finish}
      >
        {m.ui_done()}
      </Button>
    </Dialog.Footer>
  </div>
{:else}
  <form
    class="grid min-w-0 gap-4"
    data-testid="import-external-form"
    onsubmit={(event: SubmitEvent) => void submit(event)}
  >
    <p class="text-sm text-muted-foreground">{m.board_import_external_description()}</p>

    <div
      role="radiogroup"
      aria-label={m.board_import_mode_label()}
      class="grid grid-cols-2 gap-1 rounded-lg bg-muted p-1"
    >
      {#each [{ value: 'append', label: m.board_import_mode_append() }, { value: 'new', label: m.board_import_mode_new() }] as const as choice (choice.value)}
        <label
          class={[
            'relative flex min-h-9 cursor-pointer items-center justify-center rounded-md px-2 text-center text-sm font-medium roomy:min-h-touch',
            'has-focus-visible:ring-[3px] has-focus-visible:ring-ring/50',
            mode === choice.value
              ? 'bg-background text-foreground shadow-sm'
              : 'text-muted-foreground',
          ]}
        >
          <input
            type="radio"
            class="sr-only"
            name="{uid}-ext-mode"
            value={choice.value}
            checked={mode === choice.value}
            disabled={submitting}
            data-testid="import-external-mode-{choice.value}"
            onchange={() => {
              mode = choice.value;
              errorText = undefined;
            }}
          />
          {choice.label}
        </label>
      {/each}
    </div>

    <div class="grid min-w-0 gap-1.5">
      <Label for="{uid}-format">{m.shell_import_format()}</Label>
      <select
        id="{uid}-format"
        class={SELECT}
        value={format}
        disabled={submitting}
        data-testid="import-external-format"
        onchange={(event: Event) => {
          format = (event.currentTarget as HTMLSelectElement).value as BoardExternalFormat;
          // The file chosen was for the other format: the picker lets it go with `file`.
          file = undefined;
          if (fileInput) fileInput.value = '';
          errorText = undefined;
        }}
      >
        {#each BOARD_EXTERNAL_FORMATS as fmt (fmt)}
          <option value={fmt}>{FORMAT_LABELS[fmt]()}</option>
        {/each}
      </select>
    </div>

    <div class="grid min-w-0 gap-1.5">
      <Label for="{uid}-ext-file">{m.board_import_external_file_label()}</Label>
      <input
        bind:this={fileInput}
        id="{uid}-ext-file"
        type="file"
        accept={ACCEPT_BY_FORMAT[format]}
        disabled={submitting}
        data-testid="import-external-file"
        class="block w-full min-w-0 cursor-pointer rounded-md border border-input bg-background px-3 py-2 text-base text-foreground file:mr-3 file:rounded-sm file:border-0 file:bg-muted file:px-2.5 file:py-1 file:text-xs file:font-medium file:text-foreground hover:file:bg-accent disabled:cursor-not-allowed disabled:opacity-50 md:text-sm roomy:min-h-touch"
        onchange={(event: Event) => {
          file = (event.currentTarget as HTMLInputElement).files?.[0];
          errorText = undefined;
        }}
      />
    </div>

    {#if errorText}
      <p
        role="alert"
        data-testid="import-external-error"
        class="rounded-md border border-destructive/40 bg-destructive/10 px-3 py-2 text-sm text-destructive"
      >
        {errorText}
      </p>
    {/if}

    <Dialog.Footer>
      <Button
        type="button"
        variant="outline"
        disabled={submitting}
        class="roomy:min-h-touch"
        onclick={onClose}
      >
        {m.shared_cancel()}
      </Button>
      <Button
        type="submit"
        disabled={!file || submitting}
        class="roomy:min-h-touch"
        data-testid="import-external-submit"
      >
        {#if submitting}
          {m.board_import_submitting()}
        {:else if mode === 'append'}
          {m.board_import_submit_append()}
        {:else}
          {m.board_import_submit_new()}
        {/if}
      </Button>
    </Dialog.Footer>
  </form>
{/if}
