<!--
  Archive export and multi-format import (`fvoci`, `trello`, `notion`, `obsidian`,
  `confluence`, `jira`, `linear`, `github`, `asana`, and the notes of Evernote, Google
  Keep, Bear, Apple Notes, Logseq and Roam, which may be grouped by month:
  `import-formats.ts`) inside the workspace settings dialog. Shows inline upload
  progress while an import runs, then renders a structured result summary with created
  counts, skipped/warning details, members left out, and direct links to newly created
  boards or wikis.
-->
<script lang="ts">
  import ArrowRightIcon from '@lucide/svelte/icons/arrow-right';
  import DownloadIcon from '@lucide/svelte/icons/download';
  import FolderUpIcon from '@lucide/svelte/icons/folder-up';
  import UploadIcon from '@lucide/svelte/icons/upload';
  import { onDestroy, untrack } from 'svelte';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { ContainerPlace } from '$lib/logic/urls.ts';
  import type { Container } from '$lib/logic/wire.ts';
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

  const leftOutCount = $derived(summary?.membersLeftOut ?? 0);

  const createdContainers = $derived(
    (summary?.containerIds ?? [])
      .map((id) => workspace.containers.find((one) => one.id === id))
      .filter((one): one is Container => one !== undefined),
  );

  /** What an import made, in the order it is said, and how each count is said. */
  const COUNTED = [
    ['boards', (count: number) => m.shell_import_count_boards({ count })],
    ['wikis', (count: number) => m.shell_import_count_wikis({ count })],
    ['courses', (count: number) => m.shell_import_count_courses({ count })],
    ['journals', (count: number) => m.shell_import_count_journals({ count })],
    ['cards', (count: number) => m.shell_import_count_cards({ count })],
    ['pages', (count: number) => m.shell_import_count_pages({ count })],
    ['units', (count: number) => m.shell_import_count_units({ count })],
    ['entries', (count: number) => m.shell_import_count_entries({ count })],
    ['journalEntries', (count: number) => m.shell_import_count_journal_entries({ count })],
    ['comments', (count: number) => m.shell_import_count_comments({ count })],
    ['files', (count: number) => m.shell_import_count_files({ count })],
  ] as const;

  const countBadges = $derived.by(() => {
    const counts = summary?.imported;
    if (!counts) return [];
    return COUNTED.filter(([key]) => (counts[key] ?? 0) > 0).map(([key, label]) => ({
      key,
      label: label(counts[key] ?? 0),
    }));
  });

  const hasSummaryCard = $derived(
    summary !== undefined &&
      (countBadges.length > 0 ||
        createdContainers.length > 0 ||
        summary.skipped.length > 0 ||
        summary.warnings.length > 0 ||
        (summary.warningsOmitted ?? 0) > 0),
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

  function openCreated(event: MouseEvent, { id, workspaceId, kind }: Container): void {
    if (!onOpenContainer || !isPlainClick(event)) return;
    event.preventDefault();
    onOpenContainer({ id, workspaceId, kind });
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

  {#if hasSummaryCard && summary}
    <div
      class="grid gap-2.5 rounded-md border bg-muted/30 p-3 text-xs"
      data-testid="import-summary"
    >
      <div class="flex items-center justify-between gap-2">
        <span class="font-medium text-foreground">{m.shell_import_summary_title()}</span>
        <span class="rounded bg-muted px-1.5 py-0.5 text-[11px] text-muted-foreground uppercase">
          {summary.format}
        </span>
      </div>

      {#if countBadges.length > 0}
        <ul class="flex flex-wrap gap-1.5" data-testid="import-counts">
          {#each countBadges as badge (badge.key)}
            <li
              class="rounded bg-background px-2 py-0.5 font-medium text-foreground shadow-xs ring-1 ring-border"
              data-import-count={badge.key}
            >
              {badge.label}
            </li>
          {/each}
        </ul>
      {/if}

      {#if createdContainers.length > 0}
        <div class="grid gap-1" data-testid="import-created-links">
          <span class="text-muted-foreground">{m.shell_import_created_heading()}</span>
          <ul class="flex flex-wrap gap-1.5">
            {#each createdContainers as container (container.id)}
              {@const place = {
                id: container.id,
                workspaceId: container.workspaceId,
                kind: container.kind,
              }}
              <li>
                {#if containerHref}
                  <a
                    href={containerHref(place)}
                    class="inline-flex items-center rounded border bg-background px-2 py-1 font-medium text-primary underline-offset-2 hover:underline"
                    data-testid="import-created-link"
                    onclick={(event) => {
                      openCreated(event, container);
                    }}
                  >
                    {container.title}
                  </a>
                {:else if onOpenContainer}
                  <button
                    type="button"
                    class="inline-flex items-center rounded border bg-background px-2 py-1 font-medium text-primary underline-offset-2 hover:underline"
                    data-testid="import-created-link"
                    onclick={(event) => {
                      openCreated(event, container);
                    }}
                  >
                    {container.title}
                  </button>
                {:else}
                  <span
                    class="inline-flex items-center rounded border bg-background px-2 py-1 font-medium"
                  >
                    {container.title}
                  </span>
                {/if}
              </li>
            {/each}
          </ul>
        </div>
      {/if}

      {#if summary.skipped.length > 0}
        <details class="rounded border bg-background/80 p-2" data-testid="import-skipped">
          <summary class="cursor-pointer font-medium text-foreground">
            {m.shell_import_skipped_summary({ count: summary.skipped.length })}
          </summary>
          <ul class="mt-1.5 grid max-h-40 gap-1 overflow-y-auto text-muted-foreground">
            {#each summary.skipped as entry, index (`${index}:${entry.code}:${entry.item}`)}
              <li class="break-words">
                <span class="font-medium text-foreground">{entry.item}</span>: {entry.reason}
              </li>
            {/each}
          </ul>
        </details>
      {/if}

      {#if summary.warnings.length > 0}
        <details class="rounded border bg-background/80 p-2" data-testid="import-warnings">
          <summary class="cursor-pointer font-medium text-foreground">
            {m.shell_import_warnings_summary({ count: summary.warnings.length })}
          </summary>
          <ul class="mt-1.5 grid max-h-40 gap-1 overflow-y-auto text-muted-foreground">
            {#each summary.warnings as entry, index (`${index}:${entry.code}:${entry.item}`)}
              <li class="break-words">
                <span class="font-medium text-foreground">{entry.item}</span>: {entry.reason}
              </li>
            {/each}
          </ul>
        </details>
      {/if}

      {#if (summary.warningsOmitted ?? 0) > 0}
        <p class="text-muted-foreground" data-testid="import-warnings-omitted">
          {m.shell_import_warnings_omitted({ count: summary.warningsOmitted ?? 0 })}
        </p>
      {/if}
    </div>
  {/if}

  <!-- Present before it says anything, so that what it says is announced. -->
  <p role="status" class="sr-only" data-testid="import-status">
    {#if hasSummaryCard && summary}
      {m.shell_import_summary_title()}{#if countBadges.length > 0}: {countBadges
          .map((badge) => badge.label)
          .join(', ')}{/if}
    {/if}
  </p>
  <p role="status" class={leftOutCount > 0 ? 'text-xs' : 'sr-only'} data-testid="import-left-out">
    {#if leftOutCount > 0}{m.shell_import_left_out({
        count: leftOutCount,
        workspace: workspaceName,
      })}{/if}
  </p>
</section>
