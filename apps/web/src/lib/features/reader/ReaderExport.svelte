<!--
  What may be made of an article and the highlights shown of it: a digest in Markdown, copied
  or saved as a file, a page of a wiki or an entry of a journal, and flashcards. The code of
  the two dialogs is fetched at the first press, and each opening is of the article as it is
  then, with nothing left of the last.
-->
<script lang="ts" module>
  import { LazyChunk } from '$lib/chunk-reload.svelte.ts';

  const sendChunk = new LazyChunk(() => import('./ReaderSendDialog.svelte'));
  const cardsChunk = new LazyChunk(() => import('./ReaderFlashcardsDialog.svelte'));
</script>

<script lang="ts">
  import DownloadIcon from '@lucide/svelte/icons/download';
  import LayersIcon from '@lucide/svelte/icons/layers';
  import SendIcon from '@lucide/svelte/icons/send';

  import CopyButton from '$lib/components/copy-button/CopyButton.svelte';
  import LazyDialog from '$lib/components/lazy-dialog/LazyDialog.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { getLocale } from '$lib/i18n/paraglide/runtime.js';
  import { digestFileName, digestMarkdown } from '$lib/logic/reader-digest.ts';
  import type { Section } from '$lib/logic/reader-flashcards.ts';
  import { regional } from '$lib/regional.ts';
  import { saveBlob } from '$lib/save.ts';
  import {
    HIGHLIGHT_COLORS,
    type ReaderHighlight,
    type ReaderItem,
  } from '$lib/state/reader-types.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';

  import { COLOR_NAMES } from './reader-colors.ts';
  import type { SentPlace } from './reader-place.ts';
  import type { ReaderStore } from './reader-store.svelte.ts';

  interface Props {
    store: ReaderStore;
    item: ReaderItem;
    /** The highlights shown: what is made is of these. */
    highlights: readonly ReaderHighlight[];
    /** How far the article was read, 0 to 1, where that is known. */
    progress?: number | undefined;
    sections?: (() => readonly Section[]) | undefined;
    /** Where the article's workspace writes; without one nothing is made in it. */
    workspace?: Workspace | undefined;
    onNavigate?: ((to: SentPlace) => void) | undefined;
  }

  let { store, item, highlights, progress, sections, workspace, onNavigate }: Props = $props();

  /** What a dialog was opened of. */
  interface Opened {
    readonly item: ReaderItem;
    readonly highlights: readonly ReaderHighlight[];
    readonly sections: readonly Section[];
  }

  let sendOpen = $state(false);
  let cardsOpen = $state(false);
  let sending = $state.raw<Opened>();
  let drafting = $state.raw<Opened>();

  const digest = $derived(
    digestMarkdown(item, highlights, {
      words: {
        source: m.reader_digest_source(),
        author: m.reader_digest_author(),
        published: m.reader_digest_published(),
        saved: m.reader_digest_saved(),
        read: m.reader_digest_read(),
      },
      colors: HIGHLIGHT_COLORS.map((color) => ({ color, name: COLOR_NAMES[color]() })),
      timeZone: regional(getLocale()).timeZone,
      progress,
    }),
  );

  const opened = (): Opened => ({ item, highlights, sections: sections?.() ?? [] });

  /** An article being sent, or sent and not seen to its end, is shown as it was left. */
  function openSend(): void {
    const send = store.sends.of(item.id);
    if (!send || send.seen) {
      store.sends.forget(item.id);
      sending = undefined;
    }
    sending ??= opened();
    sendOpen = true;
  }

  function turnSend(open: boolean): void {
    sendOpen = open;
    if (!open) store.sends.closed(item.id);
  }
</script>

<div class="made" role="group" aria-label={m.reader_export_label()}>
  {#if highlights.length > 0}
    <CopyButton
      size="sm"
      text={digest}
      label={m.reader_highlights_copy()}
      testId="reader-copy-highlights"
      onFailed={() => {
        store.say(m.reader_problem_clipboard());
      }}
    />
    <Button
      variant="outline"
      size="sm"
      class="roomy:min-h-touch"
      data-testid="reader-download-highlights"
      onclick={() => {
        const file = new Blob([digest], { type: 'text/markdown;charset=utf-8' });
        saveBlob(file, digestFileName(item.title));
      }}
    >
      <DownloadIcon aria-hidden="true" />
      {m.reader_digest_download()}
    </Button>
  {/if}
  {#if workspace && onNavigate}
    <Button
      variant="outline"
      size="sm"
      class="roomy:min-h-touch"
      data-testid="reader-send-open"
      onclick={openSend}
    >
      <SendIcon aria-hidden="true" />
      {m.reader_send_open()}
    </Button>
  {/if}
  {#if workspace?.backend.fsrs && highlights.length > 0}
    <Button
      variant="outline"
      size="sm"
      class="roomy:min-h-touch"
      data-testid="reader-cards-open"
      onclick={() => {
        drafting = opened();
        cardsOpen = true;
      }}
    >
      <LayersIcon aria-hidden="true" />
      {m.reader_cards_open()}
    </Button>
  {/if}
</div>

{#if workspace && onNavigate}
  <LazyDialog chunk={sendChunk} bind:open={() => sendOpen, turnSend}>
    {#snippet children(ReaderSendDialog)}
      {#key sending}
        {#if sending}
          <ReaderSendDialog
            bind:open={() => sendOpen, turnSend}
            {workspace}
            {store}
            item={sending.item}
            highlights={sending.highlights}
            {onNavigate}
          />
        {/if}
      {/key}
    {/snippet}
  </LazyDialog>
{/if}
{#if workspace}
  <LazyDialog chunk={cardsChunk} bind:open={cardsOpen}>
    {#snippet children(ReaderFlashcardsDialog)}
      {#key drafting}
        {#if drafting}
          <ReaderFlashcardsDialog
            bind:open={cardsOpen}
            {workspace}
            {store}
            item={drafting.item}
            highlights={drafting.highlights}
            sections={drafting.sections}
          />
        {/if}
      {/key}
    {/snippet}
  </LazyDialog>
{/if}

<style>
  .made {
    display: flex;
    flex-wrap: wrap;
    gap: 0.375rem;
    margin-bottom: 0.75rem;
  }
</style>
