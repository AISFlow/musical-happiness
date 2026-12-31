<!-- A wiki without pages: says so, with the ways to make the first one for whoever may write in it. -->
<script lang="ts">
  import FilePlusIcon from '@lucide/svelte/icons/file-plus';
  import FileUpIcon from '@lucide/svelte/icons/file-up';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { Button } from '$lib/ui/button/index.js';

  interface Props {
    canEdit: boolean;
    /** A page is being made: another is not asked for. */
    busy: boolean;
    onCreate: () => void;
    onImport: () => void;
  }

  let { canEdit, busy, onCreate, onImport }: Props = $props();
</script>

<div class="grid h-full place-items-center p-6 text-center" data-testid="wiki-empty">
  <div class="flex max-w-md flex-col items-center gap-3">
    <p class="text-muted-foreground">{m.wiki_no_pages()}</p>
    {#if canEdit}
      <div class="flex flex-wrap items-center justify-center gap-2">
        <Button
          class="roomy:min-h-touch"
          data-testid="wiki-first-page"
          disabled={busy}
          onclick={onCreate}
        >
          <FilePlusIcon aria-hidden="true" />
          {m.wiki_first_page()}
        </Button>
        <Button
          variant="outline"
          class="roomy:min-h-touch"
          data-testid="wiki-empty-import-document"
          disabled={busy}
          onclick={onImport}
        >
          <FileUpIcon aria-hidden="true" />
          {m.wiki_import_document()}
        </Button>
      </div>
    {/if}
  </div>
</div>
