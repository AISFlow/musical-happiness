<!--
  A page of the wiki opened beside the one shown (WikiWorkbench.svelte): its
  title, a button that swaps the two and one that closes this, and its body,
  edited together in its own room as the page shown is (`CardBody`), scrolled
  apart from it.

  Its page is read anew whenever it changes (a page store of its own, closed
  with it). A page no longer there says so.
-->
<script lang="ts">
  import ArrowLeftRightIcon from '@lucide/svelte/icons/arrow-left-right';
  import XIcon from '@lucide/svelte/icons/x';
  import { untrack } from 'svelte';

  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import { bodyReferences } from '$lib/features/card/body-references.ts';
  import { keepVersion, pageVersions } from '$lib/features/card/body-versions.svelte.ts';
  import CardBody from '$lib/features/card/CardBody.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { embeddedBoards } from '$lib/state/embedded-board.svelte.ts';
  import { embeddedTransclusions } from '$lib/state/embedded-transclusions.svelte.ts';
  import { PageStore } from '$lib/state/page.svelte.ts';
  import type { WikiStore } from '$lib/state/wiki.svelte.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';

  interface Props {
    workspace: Workspace;
    wiki: WikiStore;
    pageId: string;
    onSwap: () => void;
    onClose: () => void;
  }

  let { workspace, wiki, pageId, onSwap, onClose }: Props = $props();

  let store = $state.raw<PageStore | undefined>();

  $effect(() => {
    const [of, id] = [wiki, pageId];
    const opened = untrack(() => {
      const made = new PageStore(of, id, { beside: true });
      void made.load();
      return made;
    });
    store = opened;
    return () => {
      opened.close();
    };
  });

  const meta = $derived(wiki.page(pageId) ?? store?.meta);
  const title = $derived(meta?.title || m.wiki_page_untitled());
</script>

<section class="split" aria-label={m.wiki_split_label({ title })} data-testid="wiki-split-pane">
  <header class="bar">
    <h2 class="title" data-testid="wiki-split-title">
      {#if meta?.icon}<span aria-hidden="true">{meta.icon}</span>{/if}
      {title}
    </h2>
    <IconButton label={m.wiki_split_swap()} data-testid="wiki-split-swap" onclick={onSwap}>
      <ArrowLeftRightIcon />
    </IconButton>
    <IconButton label={m.wiki_split_close()} data-testid="wiki-split-close" onclick={onClose}>
      <XIcon />
    </IconButton>
  </header>
  <div class="scroll">
    {#if store?.missing}
      <p class="said" role="status">{m.wiki_split_missing()}</p>
    {:else if store}
      {@const shown = store}
      {#key shown}
        <CardBody
          container={wiki}
          card={shown}
          of="page"
          blockId={pageId}
          testId="split-page-body"
          references={bodyReferences(wiki, pageId)}
          boardViews={embeddedBoards(workspace).host}
          transclusions={embeddedTransclusions(workspace).hostFor(pageId)}
          keep={() => keepVersion(pageVersions(shown))}
        />
      {/key}
    {/if}
  </div>
</section>

<style>
  .split {
    display: flex;
    height: 100%;
    min-height: 0;
    min-width: 0;
    flex-direction: column;
  }
  .bar {
    display: flex;
    flex: none;
    align-items: center;
    gap: 0.25rem;
    border-block-end: 1px solid var(--border);
    padding: 0.375rem 0.5rem 0.375rem 1rem;
  }
  .title {
    margin: 0;
    display: flex;
    min-width: 0;
    min-height: 2.75rem;
    flex: 1 1 auto;
    align-items: center;
    gap: 0.375rem;
    overflow: hidden;
    border-radius: var(--radius-md);
    font-size: 1rem;
    font-weight: 600;
    white-space: nowrap;
    text-overflow: ellipsis;
  }
  .scroll {
    min-height: 0;
    flex: 1 1 auto;
    overflow-y: auto;
    overscroll-behavior: contain;
    padding: 1rem 1.25rem 2rem;
  }
  .said {
    margin: 0;
    color: var(--muted-foreground);
  }
</style>
