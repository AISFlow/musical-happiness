<!--
  3-Step Soft-Landing Migration Wizard Hub (`/w/{workspaceId}/migrate`).
  Adapts smoothly via `Room` across `390×844` (single-column stacked), `1280×800`
  (2-pane wizard + concept bridge), and `1920×1080` / `2560×1440` (`wide` 3-pane workbench).
-->
<script lang="ts">
  import { onDestroy } from 'svelte';

  import CheckIcon from '@lucide/svelte/icons/check';
  import FolderUpIcon from '@lucide/svelte/icons/folder-up';
  import UploadIcon from '@lucide/svelte/icons/upload';

  import { nameOfWorkspace } from '$lib/components/workspace-name.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { Room } from '$lib/layout/room.svelte.ts';
  import { nameWindow } from '$lib/layout/window-title.svelte.ts';
  import type { ContainerPlace } from '$lib/logic/urls.ts';
  import { isOwnSpace } from '$lib/state/backend.ts';
  import type {
    BridgeSourcePillKey,
    CommitMigrationResponse,
    PreparedMigrationUpload,
  } from '$lib/state/migration-types.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';

  import { filterAuthorMap, initialAuthorMap } from './author-map.ts';
  import { bridgeGuideOf, pillForBridgeKey } from './concept-bridge.ts';
  import { academicFormatOf, takeMigrationFocus } from './migration-focus.ts';
  import { commitProblem, inspectProblem, keepsStagedUpload } from './migration-problem.ts';
  import MigrationPreviewStep from './MigrationPreviewStep.svelte';
  import SoftLandingBridge from './SoftLandingBridge.svelte';
  import SoftLandingLaunchpad from './SoftLandingLaunchpad.svelte';
  import './migration-hub.css';

  export type FolderPackResult = File | 'empty' | 'too_large';

  interface Props {
    workspace: Workspace;
    workspaceId: string;
    containerHref: (place: ContainerPlace) => string;
    onOpenContainer: (place: ContainerPlace) => void;
    packFolder?: ((files: FileList) => Promise<FolderPackResult>) | undefined;
  }

  let { workspace, workspaceId, containerHref, onOpenContainer, packFolder }: Props = $props();

  const ACCEPT_FILES =
    '.fvoci,.zip,.json,.hwp,.hwpx,.docx,.xlsx,.csv,.tsv,.apkg,.imscc,.xml,.enw,.bib,.ris,application/zip,application/json,text/csv';

  const room = new Room();
  nameWindow(() => [m.migrate_page_title()]);

  // A quick-import link (a course's, the library's, the flashcards') names a format.
  const linkedFocus = takeMigrationFocus();
  let selectedPill = $state<BridgeSourcePillKey>(linkedFocus ? 'academic_lms' : 'notion');
  let dragActive = $state(false);
  let inspectingName = $state<string | undefined>(undefined);
  let uploadProgress = $state<{ sent: number; total: number } | undefined>(undefined);
  let packingFolder = $state(false);
  let prepared = $state.raw<PreparedMigrationUpload | undefined>(undefined);
  let authorMap = $state.raw<Record<string, string>>({});
  let skipDuplicates = $state(false);
  let keepScheduling = $state(true);
  let committing = $state(false);
  /** The import done, and the dry run it was made from. */
  let committed = $state.raw<{ result: CommitMigrationResponse; from: PreparedMigrationUpload }>();
  let errorMessage = $state<string | undefined>(undefined);

  let fileField: HTMLInputElement | null = null;
  let folderField: HTMLInputElement | null = null;
  let activeAbort: AbortController | undefined;
  /** Gives up the commit: its waits for the server's room, and every send after them. */
  let commitAbort: AbortController | undefined;
  let runToken = 0;
  let destroyed = false;

  const stepLabel = (label: string): string => label.replace(/^\d+\.\s*/, '');

  const step = $derived<1 | 2 | 3>(committed ? 3 : prepared ? 2 : 1);
  const ownSpace = $derived(isOwnSpace(workspace.info));
  const workspaceName = $derived(nameOfWorkspace(workspace.info, m.shell_workspace_unnamed));
  const members = $derived(prepared?.inspection.availableMembers ?? []);
  const activeGuide = $derived(bridgeGuideOf(selectedPill));
  const focus = $derived(academicFormatOf(prepared?.inspection.detectedFormat) ?? linkedFocus);
  const layoutMode = $derived<'stacked' | 'two-pane' | 'wide'>(
    !room.measured || room.width < 820 ? 'stacked' : room.width >= 1340 ? 'wide' : 'two-pane',
  );
  const gridColumns = $derived(
    layoutMode === 'wide'
      ? '15rem minmax(0, 1.18fr) minmax(0, 0.96fr)'
      : layoutMode === 'two-pane'
        ? 'minmax(0, 1.12fr) minmax(0, 0.94fr)'
        : 'minmax(0, 1fr)',
  );

  function attachFileField(node: HTMLInputElement): () => void {
    fileField = node;
    return () => {
      if (fileField === node) fileField = null;
    };
  }

  function attachFolderField(node: HTMLInputElement): () => void {
    folderField = node;
    return () => {
      if (folderField === node) folderField = null;
    };
  }

  function discardStaged(uploadId: string | undefined, targetWorkspace = workspaceId): void {
    if (!uploadId || !workspace.backend.migrations) return;
    void workspace.backend
      .migrations()
      .then((api) => api.discardUpload(targetWorkspace, uploadId))
      .catch((error: unknown) => {
        console.warn('Migration staged upload cleanup failed', error);
      });
  }

  function isDestroyed(): boolean {
    return destroyed;
  }

  function isActiveRun(token: number): boolean {
    return !destroyed && token === runToken;
  }

  function isCurrentRun(token: number, targetWorkspace: string): boolean {
    return isActiveRun(token) && targetWorkspace === workspaceId;
  }

  onDestroy(() => {
    destroyed = true;
    runToken += 1;
    activeAbort?.abort();
    // A commit given up here discards its upload when it ends (`commitPrepared`).
    commitAbort?.abort();
    if (!committing) discardStaged(prepared?.uploadId);
  });

  async function inspectFile(file: File): Promise<void> {
    if (isDestroyed() || !workspace.backend.migrations) return;
    const token = ++runToken;
    const targetWorkspace = workspaceId;
    activeAbort?.abort();
    const controller = new AbortController();
    activeAbort = controller;
    discardStaged(prepared?.uploadId, targetWorkspace);
    prepared = undefined;
    committed = undefined;
    errorMessage = undefined;
    inspectingName = file.name;
    uploadProgress = { sent: 0, total: file.size };

    try {
      const api = await workspace.backend.migrations();
      const next = await api.uploadAndInspect(targetWorkspace, file, {
        signal: controller.signal,
        onProgress: ({ sentBytes, totalBytes }) => {
          if (isActiveRun(token)) {
            uploadProgress = { sent: sentBytes, total: totalBytes };
          }
        },
      });
      if (!isCurrentRun(token, targetWorkspace)) {
        discardStaged(next.uploadId, targetWorkspace);
        return;
      }
      authorMap = initialAuthorMap(
        ownSpace,
        next.inspection.availableMembers,
        next.inspection.detectedAuthors,
      );
      selectedPill = pillForBridgeKey(next.inspection.conceptBridgeKey, selectedPill);
      prepared = next;
    } catch (error) {
      if (!isActiveRun(token) || controller.signal.aborted) return;
      errorMessage = inspectProblem(error);
    } finally {
      if (isActiveRun(token)) {
        inspectingName = undefined;
        uploadProgress = undefined;
      }
    }
  }

  async function handleFolderInput(
    event: Event & { currentTarget: HTMLInputElement },
  ): Promise<void> {
    const field = event.currentTarget;
    const files = field.files;
    if (isDestroyed() || !files || files.length === 0 || !packFolder) return;
    const token = ++runToken;
    const targetWorkspace = workspaceId;
    activeAbort?.abort();
    packingFolder = true;
    errorMessage = undefined;
    let packed: FolderPackResult;
    try {
      packed = await packFolder(files);
    } catch {
      if (isCurrentRun(token, targetWorkspace)) {
        errorMessage = m.shell_import_folder_failed();
      }
      return;
    } finally {
      field.value = '';
      if (isActiveRun(token)) {
        packingFolder = false;
      }
    }
    if (!isCurrentRun(token, targetWorkspace)) return;
    if (packed === 'empty') {
      errorMessage = m.shell_import_folder_empty();
      return;
    }
    if (packed === 'too_large') {
      errorMessage = m.shell_import_folder_too_large();
      return;
    }
    await inspectFile(packed);
  }

  async function commitPrepared(): Promise<void> {
    const current = prepared;
    if (isDestroyed() || !current || committing || !workspace.backend.migrations) return;
    const token = ++runToken;
    const targetWorkspace = workspaceId;
    committing = true;
    errorMessage = undefined;
    const stop = new AbortController();
    commitAbort = stop;
    try {
      const api = await workspace.backend.migrations();
      const filteredMap = filterAuthorMap(ownSpace, current.inspection.availableMembers, authorMap);
      const res = await api.commit(
        targetWorkspace,
        {
          uploadId: current.uploadId,
          format: current.inspection.detectedFormat,
          authorMap: filteredMap,
          skipDuplicates,
          keepScheduling,
        },
        stop.signal,
      );
      if (!isCurrentRun(token, targetWorkspace)) return;
      prepared = undefined;
      committed = { result: res, from: current };
      void workspace.refreshContainers().catch((refreshError: unknown) => {
        workspace.report('load', refreshError);
      });
    } catch (error) {
      // Given up as the wizard closed, waiting for the server's room or under way: the
      // server refuses to discard an upload an import has claimed, so this discards only
      // one no import took, and none is started after the wizard is gone.
      if (stop.signal.aborted) discardStaged(current.uploadId, targetWorkspace);
      if (!isActiveRun(token)) return;
      if (!keepsStagedUpload(error)) {
        prepared = undefined;
      }
      errorMessage = commitProblem(error);
    } finally {
      if (commitAbort === stop) commitAbort = undefined;
      if (isActiveRun(token)) committing = false;
    }
  }

  function resetToUpload(): void {
    runToken += 1;
    activeAbort?.abort();
    discardStaged(prepared?.uploadId);
    prepared = undefined;
    committed = undefined;
    inspectingName = undefined;
    uploadProgress = undefined;
    errorMessage = undefined;
    // Another file starts from the defaults, not from the last file's choices.
    skipDuplicates = false;
    keepScheduling = true;
  }
</script>

{#snippet stepperList(vertical: boolean)}
  <ol
    class={vertical ? 'migration-stepper-rail' : 'migration-stepper-bar'}
    data-testid="migration-stepper"
  >
    {#each [{ num: 1 as const, label: m.migrate_step_1() }, { num: 2 as const, label: m.migrate_step_2() }, { num: 3 as const, label: m.migrate_step_3() }] as item (item.num)}
      {@const current = step === item.num}
      {@const done = step > item.num}
      <li
        class="migration-step-item"
        aria-current={current ? 'step' : undefined}
        data-done={done ? 'true' : undefined}
        data-testid="migration-step-{item.num}"
      >
        <span class="migration-step-badge" aria-hidden="true">
          {#if done}<CheckIcon class="size-3.5" />{:else}{item.num}{/if}
        </span>
        <span>{stepLabel(item.label)}</span>
        {#if done}
          <span class="sr-only"> ({m.migrate_step_done()})</span>
        {/if}
      </li>
    {/each}
  </ol>
{/snippet}

<div
  {@attach room.attach}
  class="h-full w-full overflow-y-auto p-4 sm:p-6"
  data-testid="migration-hub-page"
  data-layout={layoutMode}
>
  <div class="migration-hub-inner">
    <header class="migration-hub-head">
      <h1 class="text-xl font-semibold tracking-tight text-foreground">{m.migrate_page_title()}</h1>
      <p class="text-sm text-muted-foreground">{m.migrate_page_subtitle()}</p>
    </header>

    {#if layoutMode !== 'wide'}
      {@render stepperList(false)}
    {/if}

    {#if errorMessage}
      <div class="migration-error-alert" role="alert" data-testid="migration-error">
        {errorMessage}
      </div>
    {/if}

    <div class="grid items-start gap-5" style:grid-template-columns={gridColumns}>
      {#if layoutMode === 'wide'}
        {@render stepperList(true)}
      {/if}

      <div class="grid min-w-0 gap-4">
        {#if step === 1}
          <section
            class="migration-dropzone grid gap-4 rounded-lg border p-6 text-center {dragActive
              ? 'border-primary bg-muted/40'
              : 'bg-card'}"
            aria-label={m.migrate_step_1()}
            data-testid="migration-dropzone"
            ondragover={(event) => {
              event.preventDefault();
              dragActive = true;
            }}
            ondragleave={(event) => {
              const next = event.relatedTarget;
              if (next instanceof Node && event.currentTarget.contains(next)) return;
              dragActive = false;
            }}
            ondrop={(event) => {
              event.preventDefault();
              dragActive = false;
              const dropped = event.dataTransfer?.files[0];
              if (dropped && !inspectingName && !packingFolder) void inspectFile(dropped);
            }}
          >
            <div class="grid justify-items-center gap-2">
              <UploadIcon class="size-8 text-muted-foreground" aria-hidden="true" />
              <p class="text-sm font-medium text-foreground">{m.migrate_drop_title()}</p>
              <p class="text-xs text-muted-foreground">{m.migrate_drop_formats()}</p>
            </div>

            {#if inspectingName}
              <div
                class="grid gap-2 rounded-md border bg-muted/30 p-3 text-left text-xs"
                role="status"
              >
                <div class="flex items-center justify-between gap-2">
                  <span class="truncate font-medium text-foreground">
                    {m.migrate_inspecting_status({ name: inspectingName })}
                  </span>
                  {#if uploadProgress && uploadProgress.total > 0}
                    <span class="shrink-0 text-muted-foreground tabular-nums">
                      {Math.min(
                        100,
                        Math.round((uploadProgress.sent / uploadProgress.total) * 100),
                      )}%
                    </span>
                  {/if}
                </div>
                <progress
                  class="h-1.5 w-full accent-primary"
                  aria-label={m.migrate_inspecting_status({ name: inspectingName })}
                  max={uploadProgress?.total || undefined}
                  value={uploadProgress?.total ? uploadProgress.sent : undefined}
                ></progress>
                <div>
                  <Button
                    variant="outline"
                    class="min-h-touch"
                    data-testid="migration-cancel-upload"
                    onclick={resetToUpload}
                  >
                    {m.migrate_cancel_upload()}
                  </Button>
                </div>
              </div>
            {:else}
              <div class="flex flex-wrap justify-center gap-2">
                <Button
                  class="min-h-touch"
                  disabled={packingFolder}
                  data-testid="migration-choose-file"
                  onclick={() => fileField?.click()}
                >
                  <UploadIcon aria-hidden="true" />
                  {m.migrate_choose_file()}
                </Button>
                <input
                  {@attach attachFileField}
                  type="file"
                  accept={ACCEPT_FILES}
                  hidden
                  data-testid="migration-file-input"
                  onchange={(event) => {
                    const chosen = event.currentTarget.files?.[0];
                    event.currentTarget.value = '';
                    if (chosen) void inspectFile(chosen);
                  }}
                />

                {#if packFolder && activeGuide.supportsFolder}
                  <Button
                    variant="outline"
                    class="min-h-touch"
                    disabled={packingFolder}
                    data-testid="migration-choose-folder"
                    onclick={() => folderField?.click()}
                  >
                    <FolderUpIcon aria-hidden="true" />
                    {packingFolder ? m.migrate_packing_folder() : m.migrate_choose_folder()}
                  </Button>
                  <input
                    {@attach attachFolderField}
                    type="file"
                    webkitdirectory
                    multiple
                    hidden
                    data-testid="migration-folder-input"
                    onchange={(event) => void handleFolderInput(event)}
                  />
                {/if}
              </div>
            {/if}
          </section>
        {:else if step === 2 && prepared}
          <MigrationPreviewStep
            {prepared}
            {ownSpace}
            {members}
            {authorMap}
            {skipDuplicates}
            {keepScheduling}
            {committing}
            onAuthorChange={(externalKey: string, memberId: string) => {
              authorMap = { ...authorMap, [externalKey]: memberId };
            }}
            onSkipDuplicatesChange={(next: boolean) => {
              skipDuplicates = next;
            }}
            onKeepSchedulingChange={(next: boolean) => {
              keepScheduling = next;
            }}
            onChangeFile={resetToUpload}
            onCommit={() => void commitPrepared()}
          />
        {:else if step === 3 && committed}
          <SoftLandingLaunchpad
            {workspaceId}
            {workspaceName}
            result={committed.result}
            inspection={committed.from.inspection}
            {ownSpace}
            {containerHref}
            {onOpenContainer}
            onImportAnother={resetToUpload}
          />
        {/if}
      </div>

      <SoftLandingBridge
        selected={selectedPill}
        {focus}
        onSelect={(next: BridgeSourcePillKey) => {
          selectedPill = next;
        }}
      />
    </div>
  </div>
</div>
