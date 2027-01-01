<!--
  The first step of the migration wizard: a file dropped here or chosen, or a folder where the
  source gives one (`onFolder`), and how far the file has been sent while it is looked at.
-->
<script lang="ts">
  import FolderUpIcon from '@lucide/svelte/icons/folder-up';
  import UploadIcon from '@lucide/svelte/icons/upload';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { Button } from '$lib/ui/button/index.js';

  interface Props {
    /** The file being sent and looked at; none is taken until it is done. */
    inspectingName: string | undefined;
    progress: { sent: number; total: number } | undefined;
    /** A folder is being put into one file. */
    packing: boolean;
    onFile: (file: File) => void;
    onFolder?: ((event: Event & { currentTarget: HTMLInputElement }) => void) | undefined;
    onCancel: () => void;
  }

  let { inspectingName, progress, packing, onFile, onFolder, onCancel }: Props = $props();

  const ACCEPT_FILES =
    '.fvoci,.zip,.json,.hwp,.hwpx,.docx,.xlsx,.csv,.tsv,.apkg,.imscc,.xml,.enw,.bib,.ris,application/zip,application/json,text/csv';

  let dragActive = $state(false);
  let fileField: HTMLInputElement | null = null;
  let folderField: HTMLInputElement | null = null;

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
</script>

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
    if (dropped && !inspectingName && !packing) onFile(dropped);
  }}
>
  <div class="grid justify-items-center gap-2">
    <UploadIcon class="size-8 text-muted-foreground" aria-hidden="true" />
    <p class="text-sm font-medium text-foreground">{m.migrate_drop_title()}</p>
    <p class="text-xs text-muted-foreground">{m.migrate_drop_formats()}</p>
  </div>

  {#if inspectingName}
    <div class="grid gap-2 rounded-md border bg-muted/30 p-3 text-left text-xs" role="status">
      <div class="flex items-center justify-between gap-2">
        <span class="truncate font-medium text-foreground">
          {m.migrate_inspecting_status({ name: inspectingName })}
        </span>
        {#if progress && progress.total > 0}
          <span class="shrink-0 text-muted-foreground tabular-nums">
            {Math.min(100, Math.round((progress.sent / progress.total) * 100))}%
          </span>
        {/if}
      </div>
      <progress
        class="h-1.5 w-full accent-primary"
        aria-label={m.migrate_inspecting_status({ name: inspectingName })}
        max={progress?.total || undefined}
        value={progress?.total ? progress.sent : undefined}
      ></progress>
      <div>
        <Button
          variant="outline"
          class="min-h-touch"
          data-testid="migration-cancel-upload"
          onclick={onCancel}
        >
          {m.migrate_cancel_upload()}
        </Button>
      </div>
    </div>
  {:else}
    <div class="flex flex-wrap justify-center gap-2">
      <Button
        class="min-h-touch"
        disabled={packing}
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
          if (chosen) onFile(chosen);
        }}
      />

      {#if onFolder}
        <Button
          variant="outline"
          class="min-h-touch"
          disabled={packing}
          data-testid="migration-choose-folder"
          onclick={() => folderField?.click()}
        >
          <FolderUpIcon aria-hidden="true" />
          {packing ? m.migrate_packing_folder() : m.migrate_choose_folder()}
        </Button>
        <input
          {@attach attachFolderField}
          type="file"
          webkitdirectory
          multiple
          hidden
          data-testid="migration-folder-input"
          onchange={onFolder}
        />
      {/if}
    </div>
  {/if}
</section>
