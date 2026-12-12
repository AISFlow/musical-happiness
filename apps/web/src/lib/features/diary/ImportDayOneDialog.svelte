<!--
  Personal-space Day One (.zip) diary importer dialog, opened from the quiet
  overflow menu item on `DiaryPage`. Loaded on first open via `LazyDialog`.
  Cancel gives the import up while its file goes up; once the server holds it, the
  same button closes the dialog, which says the import goes on, and the import's card
  (shell/TransferCard) tells what came in. Its answer lost, it may still be going on.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { isBackendError } from '$lib/state/backend.ts';
  import type { DiaryStore } from '$lib/state/diary.svelte.ts';
  import { whileHere } from '$lib/state/here.ts';
  import type { ImportSummary } from '$lib/state/import-types.ts';
  import type { BackendError } from '$lib/state/problems.ts';
  import { Button } from '$lib/ui/button/index.js';
  import * as Dialog from '$lib/ui/dialog/index.js';
  import { Label } from '$lib/ui/label/index.js';

  interface Props {
    open: boolean;
    diary: DiaryStore;
  }

  let { open = $bindable(), diary }: Props = $props();

  const uid = $props.id();
  const session = $derived(open ? { diaryId: diary.diaryId } : undefined);
  let file = $derived<File | undefined>(session ? undefined : undefined);
  let submitting = $state(false);
  let errorText = $derived<string | undefined>(session ? undefined : undefined);
  let summary = $derived<ImportSummary | undefined>(session ? undefined : undefined);
  /**
   * The import's transfer in the shell's stack (`Transfers.run`), once it began: kept as
   * the dialog closes and opens again while it goes on.
   */
  let transferId = $state<number>();
  const transfer = $derived(
    transferId === undefined
      ? undefined
      : diary.workspace.transfers.list.find((one) => one.id === transferId),
  );
  /** The server holds it: closing the dialog leaves it going on. */
  const held = $derived(transfer?.finishing === true);
  /** Gives up the import under way: the reader closed the dialog while it was sent or waited. */
  let cancel: AbortController | undefined;

  /**
   * Closing gives the import up while it can be (Cancel): by its transfer too, where the
   * dialog was closed once the server held it, and opened again. Held, it goes on.
   */
  function giveUp(): void {
    if (submitting && !held && transferId !== undefined) {
      diary.workspace.transfers.dismiss(transferId);
    }
    cancel?.abort();
  }

  function close(): void {
    giveUp();
    open = false;
  }

  /**
   * Why an import was not done, in the words the shell's problem line has for it: the
   * file is blamed for a 400 alone, not for a full storage or for waiting its turn.
   */
  function failureText(error: BackendError | undefined): string {
    if (error?.status === 507 || error?.reason === 'storage_full') {
      return m.app_problem_storage_full();
    }
    // Refused only once the server had no room for a while (`api/import-room.ts`).
    if (error?.reason === 'server_imports_busy') return m.import_problem_server_busy();
    if (error?.reason === 'import_running') return m.import_problem_busy();
    if (error?.reason === 'too_many_uploads') return m.app_problem_upload_busy();
    if (error?.status === 429) return m.problem_not_now();
    if (error?.status === 413) return m.app_problem_import_too_big();
    if (error?.status === 400) return m.diary_import_dayone_failed();
    return m.app_problem_import();
  }

  /** What came in, for the import's card to keep when the dialog was closed before it ended. */
  function told({ imported, skipped, warnings }: ImportSummary): string {
    return [
      m.diary_import_dayone_done({ entries: imported.entries ?? 0, files: imported.files }),
      skipped.length > 0 ? m.shell_import_skipped_summary({ count: skipped.length }) : '',
      warnings.length > 0 ? m.shell_import_warnings_summary({ count: warnings.length }) : '',
    ]
      .filter(Boolean)
      .join(' · ');
  }

  async function submit(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    const chosen = file;
    if (!chosen || submitting) return;
    submitting = true;
    errorText = undefined;
    transferId = undefined;
    const stop = new AbortController();
    cancel = stop;
    try {
      const target = diary;
      await target.settleBodies();
      const reported = Math.max(0, ...target.workspace.problems.map((problem) => problem.id));
      const result = await whileHere(target.workspace, () =>
        target.workspace.importDiaryDayOne(target.diaryId, chosen, {
          signal: stop.signal,
          begun: (id) => {
            transferId = id;
          },
          told,
        }),
      );
      if (transfer?.unanswered) {
        errorText = m.import_problem_unanswered();
        await target.reload();
        return;
      }
      if (!result && stop.signal.aborted) {
        // Given up, it says nothing; it may have gone in all the same as it was given up.
        await target.reload();
        return;
      }
      if (!result && transfer && !transfer.finished) {
        // The same file goes in already (the dialog that sent it was closed): this follows it.
        errorText = m.import_problem_busy();
        return;
      }
      if (!result) {
        // A failed import is reported as a problem of the workspace: its error says why.
        const problem = target.workspace.problems.findLast(
          (one) => one.id > reported && one.action === 'import',
        );
        errorText = failureText(problem?.error);
        return;
      }
      await target.reload();
      summary = result;
    } catch (error) {
      errorText = failureText(isBackendError(error) ? error : undefined);
    } finally {
      if (cancel === stop) cancel = undefined;
      submitting = false;
    }
  }
</script>

<Dialog.Root
  bind:open
  onOpenChange={(next: boolean) => {
    if (!next) giveUp();
  }}
>
  <Dialog.Content
    class="max-h-[calc(100dvh-2rem-var(--safe-top)-var(--safe-bottom)-var(--keyboard))] overflow-x-hidden overflow-y-auto sm:max-w-md"
    data-testid="import-dayone-dialog"
    onInteractOutside={(event: Event) => {
      if (submitting) event.preventDefault();
    }}
  >
    {#if summary}
      <div class="grid min-w-0 gap-4" data-testid="import-dayone-result">
        <Dialog.Header>
          <Dialog.Title>{m.shell_import_summary_title()}</Dialog.Title>
          <Dialog.Description data-testid="import-dayone-summary-text">
            {m.diary_import_dayone_done({
              entries: summary.imported.entries ?? 0,
              files: summary.imported.files,
            })}
          </Dialog.Description>
        </Dialog.Header>

        {#if summary.skipped.length > 0}
          <details
            class="rounded border bg-muted/30 p-2 text-xs"
            data-testid="import-dayone-skipped"
          >
            <summary class="cursor-pointer font-medium text-foreground">
              {m.shell_import_skipped_summary({ count: summary.skipped.length })}
            </summary>
            <ul class="mt-1.5 grid max-h-36 gap-1 overflow-y-auto text-muted-foreground">
              {#each summary.skipped.slice(0, 20) as entry, idx (`${idx}:${entry.item}`)}
                <li class="break-words">
                  <span class="font-medium text-foreground">{entry.item}</span>: {entry.reason}
                </li>
              {/each}
            </ul>
          </details>
        {/if}

        {#if summary.warnings.length > 0}
          <details
            class="rounded border bg-muted/30 p-2 text-xs"
            data-testid="import-dayone-warnings"
          >
            <summary class="cursor-pointer font-medium text-foreground">
              {m.shell_import_warnings_summary({ count: summary.warnings.length })}
            </summary>
            <ul class="mt-1.5 grid max-h-36 gap-1 overflow-y-auto text-muted-foreground">
              {#each summary.warnings.slice(0, 20) as entry, idx (`${idx}:${entry.item}`)}
                <li class="break-words">
                  <span class="font-medium text-foreground">{entry.item}</span>: {entry.reason}
                </li>
              {/each}
            </ul>
          </details>
        {/if}

        <Dialog.Footer>
          <Button
            type="button"
            class="roomy:min-h-touch"
            data-testid="import-dayone-done"
            onclick={() => {
              open = false;
            }}
          >
            {m.ui_done()}
          </Button>
        </Dialog.Footer>
      </div>
    {:else}
      <form class="grid min-w-0 gap-4" onsubmit={(event: SubmitEvent) => void submit(event)}>
        <Dialog.Header>
          <Dialog.Title>{m.diary_import_dayone_title()}</Dialog.Title>
          <Dialog.Description>{m.diary_import_dayone_description()}</Dialog.Description>
        </Dialog.Header>

        <div class="grid min-w-0 gap-1.5">
          <Label for="{uid}-file">{m.diary_import_dayone_file()}</Label>
          <input
            id="{uid}-file"
            type="file"
            accept=".zip,application/zip"
            disabled={submitting}
            data-testid="import-dayone-file"
            class="block w-full min-w-0 cursor-pointer rounded-md border border-input bg-background px-3 py-2 text-base text-foreground file:mr-3 file:rounded-sm file:border-0 file:bg-muted file:px-2.5 file:py-1 file:text-xs file:font-medium file:text-foreground hover:file:bg-accent disabled:cursor-not-allowed disabled:opacity-50 md:text-sm roomy:min-h-touch"
            onchange={(event: Event) => {
              file = (event.currentTarget as HTMLInputElement).files?.[0];
              errorText = undefined;
            }}
            {@attach (input: HTMLInputElement) => {
              if (session) input.value = '';
            }}
          />
        </div>

        {#if errorText}
          <p
            role="alert"
            data-testid="import-dayone-error"
            class="rounded-md border border-destructive/40 bg-destructive/10 px-3 py-2 text-sm text-destructive"
          >
            {errorText}
          </p>
        {/if}

        {#if held}
          <p class="text-sm text-muted-foreground" data-testid="import-dayone-finishing">
            {m.diary_import_dayone_finishing()}
          </p>
        {/if}

        <Dialog.Footer>
          <!-- One button whose words change: the focus on it stays as the server takes the import. -->
          <Button type="button" variant="outline" class="roomy:min-h-touch" onclick={close}>
            {held ? m.ui_close() : m.shared_cancel()}
          </Button>
          <Button
            type="submit"
            disabled={!file || submitting}
            class="roomy:min-h-touch"
            data-testid="import-dayone-submit"
          >
            {submitting ? m.diary_import_dayone_submitting() : m.diary_import_dayone_submit()}
          </Button>
        </Dialog.Footer>
      </form>
    {/if}
  </Dialog.Content>
</Dialog.Root>
