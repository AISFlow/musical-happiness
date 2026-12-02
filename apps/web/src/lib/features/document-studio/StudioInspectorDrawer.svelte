<!--
  The studio's panel beside the document (over it on a narrow screen): its
  outline and figures ("개요"), and its versions ("버전 이력").

  The outline lists the document's headings; a heading pressed takes the
  focus to it in the document. The figures count its characters, words and
  paragraphs, in figures of one width. Under them, the container the file is
  in (a link back to it) and a button that copies the document's text.

  The versions are the viewer's list (FileVersions.svelte): a version is
  shown in the edited one's place, to be read, downloaded, or gone back to.
-->
<script lang="ts">
  import CopyIcon from '@lucide/svelte/icons/copy';
  import XIcon from '@lucide/svelte/icons/x';

  import FileVersions from '$lib/components/file-viewer/FileVersions.svelte';
  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import type { FileVersion } from '$lib/file-viewer/versions.svelte.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { Regional } from '$lib/logic/regional.ts';
  import { saveBlob } from '$lib/save.ts';
  import { Button } from '$lib/ui/button/index.js';

  import type { StudioDocument } from './studio-document.svelte.ts';
  import { headingsOf, statsOf, type Heading } from './studio-outline.ts';
  import type { InspectorTab } from './studio-view.ts';

  interface Props {
    doc: StudioDocument;
    tab: InspectorTab;
    regional?: Regional | undefined;
    containerTitle: string | undefined;
    containerHref: string | undefined;
    onTab: (tab: InspectorTab) => void;
    onJump: (heading: Heading) => void;
    onClose: () => void;
  }

  let { doc, tab, regional, containerTitle, containerHref, onTab, onJump, onClose }: Props =
    $props();

  const uid = $props.id();
  const texts = $derived(
    doc.kind === 'text'
      ? [doc.text]
      : (doc.document?.blocks ?? []).map((_, index) => doc.blockText(index)),
  );
  const headings = $derived(headingsOf(doc.kind === 'text', doc.document?.blocks ?? [], texts));
  const stats = $derived(statsOf(doc.kind === 'text', texts));
  const extension = $derived(/\.[^./\\]+$/.exec(doc.name)?.[0] ?? '');
  let copied = $state(false);

  async function copyText(): Promise<void> {
    try {
      await navigator.clipboard.writeText(doc.wholeText());
      copied = true;
    } catch {
      copied = false;
    }
  }

  const TABS: readonly { id: InspectorTab; label: () => string }[] = [
    { id: 'outline', label: m.documentStudio_outline },
    { id: 'versions', label: m.documentStudio_versions },
  ];
</script>

<div class="flex h-full min-h-0 w-full flex-col bg-background" data-testid="studio-inspector">
  <div class="flex min-h-12 items-center gap-1 border-b px-2">
    <div role="tablist" aria-label={m.documentStudio_inspector()} class="flex flex-1 gap-1">
      {#each TABS as each (each.id)}
        <button
          type="button"
          role="tab"
          id="{uid}-{each.id}"
          aria-selected={tab === each.id}
          aria-controls="{uid}-panel"
          class={[
            'min-h-8 rounded-md px-2.5 text-sm roomy:min-h-touch',
            tab === each.id
              ? 'bg-accent font-medium text-foreground'
              : 'text-muted-foreground hover:bg-accent',
          ]}
          data-testid="studio-inspector-{each.id}"
          onclick={() => {
            onTab(each.id);
          }}
        >
          {each.label()}
        </button>
      {/each}
    </div>
    <IconButton label={m.ui_close()} data-testid="studio-inspector-close" onclick={onClose}>
      <XIcon aria-hidden="true" />
    </IconButton>
  </div>

  <div
    id="{uid}-panel"
    role="tabpanel"
    aria-labelledby="{uid}-{tab}"
    class="flex min-h-0 flex-1 flex-col"
  >
    {#if tab === 'versions' && doc.list && doc.source}
      <FileVersions
        list={doc.list}
        source={doc.source}
        shown={doc.older?.version ?? doc.base}
        accept={extension}
        fileName={doc.name}
        {regional}
        onView={(version: FileVersion) => void doc.showVersion(version)}
        onDownload={(version: FileVersion) => {
          void doc.source?.bytes(version.version).then((blob) => {
            if (blob) saveBlob(blob, doc.name);
          });
        }}
        onWritten={() => void doc.written()}
        {onClose}
      />
    {:else}
      <div class="flex min-h-0 flex-1 flex-col gap-4 overflow-y-auto p-3">
        <nav aria-label={m.documentStudio_outline()} data-testid="studio-outline">
          {#if headings.length === 0}
            <p class="text-sm text-muted-foreground">{m.documentStudio_outline_empty()}</p>
          {:else}
            <ol class="flex flex-col gap-0.5">
              {#each headings as heading (heading.at)}
                <li style:padding-inline-start="{(heading.level - 1) * 0.75}rem">
                  <button
                    type="button"
                    class="min-h-8 w-full truncate rounded-sm px-1.5 text-start text-sm hover:bg-accent roomy:min-h-touch"
                    data-testid="studio-outline-item"
                    onclick={() => {
                      onJump(heading);
                    }}
                  >
                    {heading.text || '—'}
                  </button>
                </li>
              {/each}
            </ol>
          {/if}
        </nav>
        <dl class="stats grid gap-x-3 gap-y-1 text-sm" data-testid="studio-stats">
          <dt class="text-muted-foreground">{m.documentStudio_stats_characters()}</dt>
          <dd class="text-right tabular-nums" data-testid="studio-stats-characters">
            {stats.characters}
          </dd>
          <dt class="text-muted-foreground">{m.documentStudio_stats_words()}</dt>
          <dd class="text-right tabular-nums">{stats.words}</dd>
          <dt class="text-muted-foreground">{m.documentStudio_stats_paragraphs()}</dt>
          <dd class="text-right tabular-nums" data-testid="studio-stats-paragraphs">
            {stats.paragraphs}
          </dd>
        </dl>
        {#if containerTitle !== undefined}
          <p class="text-sm">
            {#if containerHref}
              <a
                class="underline underline-offset-2"
                href={containerHref}
                data-testid="studio-container-link"
              >
                {m.documentStudio_container({ container: containerTitle })}
              </a>
            {:else}
              {m.documentStudio_container({ container: containerTitle })}
            {/if}
          </p>
        {/if}
        <div class="flex items-center gap-2">
          <Button
            variant="outline"
            size="sm"
            class="roomy:min-h-touch"
            data-testid="studio-copy-text"
            onclick={copyText}
          >
            <CopyIcon data-icon="inline-start" aria-hidden="true" />
            {m.documentStudio_copy_text()}
          </Button>
          <span class="text-sm text-muted-foreground" role="status">
            {copied ? m.documentStudio_copied() : ''}
          </span>
        </div>
      </div>
    {/if}
  </div>
</div>

<style>
  /* Each figure's name, and its number at the end of the line. */
  .stats {
    grid-template-columns: 1fr auto;
  }
</style>
