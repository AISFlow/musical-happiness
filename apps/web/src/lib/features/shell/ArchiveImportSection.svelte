<!--
  Archive export and multi-format import (`fvoci`, `trello`, `notion`, `obsidian`,
  `confluence`, `jira`, `linear`, `github`, `asana`, and the notes of Evernote, Google
  Keep, Bear, Apple Notes, Logseq and Roam, which may be grouped by month:
  `import-formats.ts`) inside the workspace settings dialog. Shows inline upload
  progress while an import runs, then what came of it (`ImportOutcome.svelte`).
-->
<script lang="ts">
  import ArrowRightIcon from '@lucide/svelte/icons/arrow-right';
  import DownloadIcon from '@lucide/svelte/icons/download';
  import FolderUpIcon from '@lucide/svelte/icons/folder-up';
  import UploadIcon from '@lucide/svelte/icons/upload';
  import { onDestroy, untrack } from 'svelte';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { ContainerPlace } from '$lib/logic/urls.ts';
  import { saveBlob } from '$lib/save.ts';
  import {
    IMPORT_FORMATS,
    NOTE_FORMATS,
    type ImportSummary,
    type WorkspaceImportFormat,
  } from '$lib/state/import-types.ts';
  import { isGuest } from '$lib/state/people.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';

  import type { PackFolderError } from './folder-zip.ts';
  import { ACCEPT_BY_FORMAT, FOLDER_FORMATS, FORMAT_LABELS, importHint } from './import-formats.ts';
  import ImportOutcome from './ImportOutcome.svelte';
  import { migrationOpener } from './migration-opener.ts';
  import SettingChoice from './SettingChoice.svelte';
  import { underWay } from './transfer-words.ts';

  interface Props {
    workspace: Workspace;
    workspaceName: string;
    /** Completed summary for the current workspace, cleared when the dialog closes. */
    summary?: ImportSummary | undefined;
    onStartImport: () => number;
    onImported: (workspaceId: string, summary: ImportSummary, session: number) => void;
    containerHref?: ((container: ContainerPlace) => string) | undefined;
    onOpenContainer?: ((container: ContainerPlace) => void) | undefined;
  }

  let {
    workspace,
    workspaceName,
    summary,
    onStartImport,
    onImported,
    containerHref,
    onOpenContainer,
  }: Props = $props();

  const uid = $props.id();
  const migrate = migrationOpener();
  const migrateHref = $derived(migrate?.href());
  let format = $state<WorkspaceImportFormat>('fvoci');
  let groupByMonth = $state(false);
  let alive = true;
  let packSession = 0;
  let lastWorkspaceId = untrack(() => workspace.info?.id);
  let packingState = $state<{ session: number; workspaceId: string } | undefined>(undefined);
  let folderErrorState = $state<{ workspaceId: string; message: string } | undefined>(undefined);
  const packingFolder = $derived(
    packingState !== undefined && packingState.workspaceId === workspace.info?.id,
  );
  const folderError = $derived(
    folderErrorState !== undefined && folderErrorState.workspaceId === workspace.info?.id
      ? folderErrorState.message
      : undefined,
  );

  onDestroy(() => {
    alive = false;
    packSession += 1;
  });

  $effect(() => {
    const currentId = workspace.info?.id;
    if (currentId === lastWorkspaceId) return;
    lastWorkspaceId = currentId;
    packSession += 1;
  });
  let importField: HTMLInputElement | null = null;
  let folderField: HTMLInputElement | null = null;
  function attachImportField(node: HTMLInputElement): () => void {
    importField = node;
    return () => {
      if (importField === node) importField = null;
    };
  }
  function attachFolderField(node: HTMLInputElement): () => void {
    folderField = node;
    return () => {
      if (folderField === node) folderField = null;
    };
  }

  const hintText = $derived(importHint(format, workspaceName));

  const activeImport = $derived(
    workspace.transfers
      .of(workspace.info?.id)
      .find((transfer) => transfer.kind === 'import' && underWay(transfer)),
  );

  async function exportWorkspace(): Promise<void> {
    const archive = await workspace.exportWorkspace();
    if (archive) saveBlob(archive.bytes, archive.name);
  }

  function handleFileChange(event: Event & { currentTarget: HTMLInputElement }): void {
    const field = event.currentTarget;
    const file = field.files?.[0];
    // Clear value so the same file can be chosen again.
    field.value = '';
    folderErrorState = undefined;
    const workspaceId = workspace.info?.id;
    if (!file || workspaceId === undefined) return;
    const chosenFormat = format;
    const grouping = NOTE_FORMATS.has(chosenFormat) && groupByMonth ? 'month' : undefined;
    const session = onStartImport();
    void workspace.importArchive(file, chosenFormat, { grouping }).then((result) => {
      if (result) onImported(workspaceId, result, session);
    });
  }

  function finishPacking(run: number): void {
    if (packingState?.session === run) packingState = undefined;
  }

  async function handleFolderChange(
    event: Event & { currentTarget: HTMLInputElement },
  ): Promise<void> {
    const field = event.currentTarget;
    const files = field.files;
    const workspaceId = workspace.info?.id;
    const packedAs = format;
    if (!files || files.length === 0 || workspaceId === undefined) return;
    const run = ++packSession;
    const session = onStartImport();
    const stillHere = (): boolean =>
      alive && run === packSession && workspace.info?.id === workspaceId;
    packingState = { session: run, workspaceId };
    folderErrorState = undefined;
    let packed: File | PackFolderError;
    try {
      const [{ packFolderAsZip }, maxBytes] = await Promise.all([
        import('./folder-zip.ts'),
        // dropped: fall back to DEFAULT_MAX_IMPORT_BYTES when client-config cannot be read; server enforces the exact cap
        workspace.backend.maxImportBytes?.().catch(() => undefined),
      ]);
      if (!stillHere()) return;
      packed = await packFolderAsZip(
        files,
        packedAs === 'obsidian' ? 'leave-out' : 'keep',
        maxBytes,
      );
    } catch {
      // The packer did not load, or a file of the folder could not be read.
      if (stillHere()) folderErrorState = { workspaceId, message: m.shell_import_folder_failed() };
      return;
    } finally {
      // Clear value so the same folder can be chosen again.
      field.value = '';
      finishPacking(run);
    }
    if (!stillHere()) return;
    if (typeof packed === 'string') {
      const message =
        packed === 'empty' ? m.shell_import_folder_empty() : m.shell_import_folder_too_large();
      folderErrorState = { workspaceId, message };
      return;
    }
    const result = await workspace.importArchive(packed, packedAs);
    if (result) onImported(workspaceId, result, session);
  }

  function isPlainClick(event: MouseEvent): boolean {
    return (
      event.button === 0 && !event.metaKey && !event.ctrlKey && !event.shiftKey && !event.altKey
    );
  }
</script>

<section class="grid gap-3 border-t pt-4" aria-labelledby="{uid}-archives">
  <h4 id="{uid}-archives" class="font-medium">{m.shell_archive_title()}</h4>

  {#if !isGuest(workspace)}
    <SettingChoice
      name="importFormat"
      label={m.shell_import_format()}
      value={format}
      options={IMPORT_FORMATS.map((value) => ({ value, label: FORMAT_LABELS[value]() }))}
      onChange={(next: WorkspaceImportFormat) => {
        format = next;
      }}
    />
    {#if NOTE_FORMATS.has(format)}
      <label class="flex items-center gap-2 text-xs">
        <input
          type="checkbox"
          class="accent-primary"
          bind:checked={groupByMonth}
          data-testid="import-group-by-month"
        />
        {m.shell_import_group_by_month()}
      </label>
    {/if}
  {/if}

  <div class="flex flex-wrap gap-2">
    <Button
      variant="outline"
      class="roomy:min-h-touch"
      data-testid="export-workspace"
      onclick={() => void exportWorkspace()}
    >
      <DownloadIcon aria-hidden="true" />
      {m.shell_export_workspace()}
    </Button>
    <!-- A guest brings no boards in: importing makes boards. -->
    {#if !isGuest(workspace)}
      <Button
        variant="outline"
        class="roomy:min-h-touch"
        aria-describedby="{uid}-import-hint"
        data-testid="import-archive-trigger"
        disabled={activeImport !== undefined || packingFolder}
        onclick={() => importField?.click()}
      >
        <UploadIcon aria-hidden="true" />
        {m.shell_import()}
      </Button>
      <input
        {@attach attachImportField}
        type="file"
        accept={ACCEPT_BY_FORMAT[format]}
        hidden
        data-testid="import-archive"
        onchange={handleFileChange}
      />
      {#if FOLDER_FORMATS.includes(format)}
        <Button
          variant="outline"
          class="roomy:min-h-touch"
          aria-describedby="{uid}-import-hint"
          data-testid="import-folder-trigger"
          disabled={activeImport !== undefined || packingFolder}
          onclick={() => folderField?.click()}
        >
          <FolderUpIcon aria-hidden="true" />
          {packingFolder ? m.shell_import_folder_packing() : m.shell_import_folder_button()}
        </Button>
        <input
          {@attach attachFolderField}
          type="file"
          webkitdirectory
          multiple
          hidden
          data-testid="import-folder"
          onchange={(event) => void handleFolderChange(event)}
        />
      {/if}
    {/if}
  </div>

  {#if !isGuest(workspace)}
    <p id="{uid}-import-hint" class="text-xs text-muted-foreground" data-testid="import-hint">
      {hintText}
    </p>
    {#if migrate && migrateHref}
      <div>
        <a
          href={migrateHref}
          class="inline-flex min-h-touch items-center gap-1.5 text-xs font-medium text-primary underline-offset-2 hover:underline"
          data-testid="open-migration-hub"
          onclick={(event) => {
            if (!isPlainClick(event)) return;
            event.preventDefault();
            migrate.open();
          }}
        >
          <span>{m.shell_migrate_from_service()}</span>
          <ArrowRightIcon class="size-3.5" aria-hidden="true" />
        </a>
      </div>
    {/if}
    {#if folderError}
      <p class="text-xs text-destructive" role="alert" data-testid="import-folder-error">
        {folderError}
      </p>
    {/if}
  {/if}

  {#if activeImport}
    <div
      class="grid gap-1 rounded-md border bg-muted/40 p-2.5 text-xs"
      data-testid="import-progress"
    >
      <div class="flex items-center justify-between gap-2">
        <span class="truncate font-medium">
          {m.shell_transfer_import({ name: activeImport.name })}
        </span>
        {#if activeImport.total > 0}
          <span class="shrink-0 text-muted-foreground tabular-nums">
            {Math.min(100, Math.round((activeImport.done / activeImport.total) * 100))}%
          </span>
        {/if}
      </div>
      <progress
        class="h-1.5 w-full accent-primary"
        max={activeImport.total || undefined}
        value={activeImport.total ? activeImport.done : undefined}
        aria-label={m.shell_transfer_import({ name: activeImport.name })}
      ></progress>
    </div>
  {/if}

  <ImportOutcome {workspace} {workspaceName} {summary} {containerHref} {onOpenContainer} />
</section>
