<!--
  The article open in the reader: its title and where it is from, the saved copy
  it is read from (with a link to the original), its tools (star, archive, unread,
  and the type: serif or sans, larger or not, kept on this device), then the
  text, drawn from its Markdown (reader-markdown.ts) with its highlights marked.

  Choosing a passage of the text offers "하이라이트" beside it, which opens the
  colour and the note (ReaderHighlightPopover). The highlights are listed beside
  the text where the pane is wide enough, under it otherwise (ReaderHighlights).
  An address that ends in `#hl-{id}` (the way back from a card) scrolls to it.
-->
<script lang="ts">
  import { untrack } from 'svelte';
  import ArchiveIcon from '@lucide/svelte/icons/archive';
  import ArrowLeftIcon from '@lucide/svelte/icons/arrow-left';
  import ExternalLinkIcon from '@lucide/svelte/icons/external-link';
  import MailIcon from '@lucide/svelte/icons/mail';
  import StarIcon from '@lucide/svelte/icons/star';
  import Trash2Icon from '@lucide/svelte/icons/trash-2';

  import ConfirmDialog from '$lib/components/confirm/ConfirmDialog.svelte';
  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { getLocale } from '$lib/i18n/paraglide/runtime.js';
  import type { HighlightColor, ReaderItemDetail } from '$lib/state/reader-types.ts';

  import ReaderHighlightPopover from './ReaderHighlightPopover.svelte';
  import ReaderHighlights from './ReaderHighlights.svelte';
  import { drawMarkdown, markHighlights, safeHref, selectionIn } from './reader-markdown.ts';
  import type { ReaderStore } from './reader-store.svelte.ts';
  import { readTypography, writeTypography } from './typography.ts';

  interface Props {
    store: ReaderStore;
    detail: ReaderItemDetail;
    onBack: () => void;
  }

  let { store, detail, onBack }: Props = $props();

  const item = $derived(detail.item);
  const marksKey = $derived(
    detail.highlights.map((h) => `${h.id}:${h.color}:${h.startOffset}:${h.endOffset}`).join('|'),
  );
  const renderKey = $derived(`${detail.item.id}\0${detail.contentMarkdown}\0${marksKey}`);
  let typography = $state(readTypography());
  let body = $state<HTMLElement | null>(null);
  let wrap = $state<HTMLElement | null>(null);

  /** The passage chosen, kept while its popover is open even as the selection goes. */
  let passage = $state.raw<{ start: number; end: number; text: string } | undefined>();
  let popoverOpen = $state(false);
  let confirmingDelete = $state(false);
  let at = $state.raw<{ top: number; left: number }>({ top: 0, left: 0 });

  /** Last rendered content+marks key so metadata-only updates never wipe DOM or selections. */
  let drawnKey: string | undefined;
  /** The last `#hl-` fragment scrolled to, allowing same-item jumps to other highlights. */
  let followedHash: string | undefined;

  const published = $derived(
    item.publishedAt === null
      ? ''
      : new Intl.DateTimeFormat(getLocale(), { dateStyle: 'medium' }).format(item.publishedAt),
  );
  const meta = $derived(
    [
      item.siteName,
      item.author,
      published,
      m.reader_minutes({ minutes: Math.max(item.readingMinutes, 1) }),
    ]
      .filter(Boolean)
      .join(' · '),
  );

  function followHash(): void {
    const hash = location.hash.slice(1);
    if (!hash.startsWith('hl-') || followedHash === hash) return;
    const mark = document.getElementById(hash);
    if (!mark) return;
    followedHash = hash;
    mark.scrollIntoView({ block: 'center' });
  }

  function draw(node: HTMLElement): void {
    const key = renderKey;
    if (drawnKey === key) return;
    drawnKey = key;
    drawMarkdown(
      untrack(() => detail.contentMarkdown),
      node,
    );
    markHighlights(
      node,
      untrack(() => detail.highlights),
    );
    followHash();
  }

  function chose(): void {
    if (!body || !wrap) return;
    const chosen = selectionIn(body, document.getSelection());
    if (!chosen) {
      if (!popoverOpen) passage = undefined;
      return;
    }
    const range = document.getSelection()?.getRangeAt(0);
    const rect = range?.getBoundingClientRect();
    const box = wrap.getBoundingClientRect();
    passage = chosen;
    if (rect) {
      at = {
        top: rect.bottom - box.top + 6,
        left: Math.min(Math.max(rect.left - box.left, 0), Math.max(box.width - 160, 0)),
      };
    }
  }

  /** Keeps the passage chosen as a highlight; undefined on success or problem text on failure. */
  async function keep(note: string, color: HighlightColor): Promise<string | undefined> {
    const chosen = passage;
    if (!chosen) return m.reader_problem_invalid();
    const made = await store.highlight(chosen, note, color);
    if (!made) return store.notice || m.reader_problem_offline();
    passage = undefined;
    document.getSelection()?.removeAllRanges();
    return undefined;
  }

  async function removeItem(): Promise<void> {
    if (await store.remove(item)) onBack();
  }

  /** A press in the text begins another choice: the passage kept is let go. */
  function anew(node: HTMLElement): () => void {
    const onpointerdown = (): void => {
      passage = undefined;
    };
    node.addEventListener('pointerdown', onpointerdown);
    return () => {
      node.removeEventListener('pointerdown', onpointerdown);
    };
  }

  function toggle(key: 'serif' | 'large'): void {
    typography = { ...typography, [key]: !typography[key] };
    writeTypography(typography);
  }
</script>

<svelte:window onhashchange={followHash} />
<svelte:document onselectionchange={chose} />

<article
  class="reader-article"
  data-testid="reader-article"
  data-serif={typography.serif ? 'true' : undefined}
  data-large={typography.large ? 'true' : undefined}
>
  <header class="reader-head">
    <div class="head-row">
      <span class="reader-back">
        <IconButton label={m.reader_back()} onclick={onBack} data-testid="reader-back">
          <ArrowLeftIcon />
        </IconButton>
      </span>
      <div class="tools" role="toolbar" aria-label={m.reader_title()}>
        <IconButton
          label={m.reader_star()}
          aria-pressed={item.isStarred}
          data-testid="reader-star"
          onclick={() => void store.change(item, { isStarred: !item.isStarred })}
        >
          <StarIcon />
        </IconButton>
        <IconButton
          label={m.reader_archive()}
          aria-pressed={item.isArchived}
          data-testid="reader-archive"
          onclick={() => void store.change(item, { isArchived: !item.isArchived })}
        >
          <ArchiveIcon />
        </IconButton>
        <IconButton
          label={m.reader_mark_unread()}
          aria-pressed={!item.isRead}
          onclick={() => void store.change(item, { isRead: !item.isRead })}
        >
          <MailIcon />
        </IconButton>
        <IconButton
          label={m.reader_font_serif()}
          aria-pressed={typography.serif}
          data-testid="reader-serif"
          onclick={() => {
            toggle('serif');
          }}
        >
          <span class="glyph serif-glyph" aria-hidden="true">가</span>
        </IconButton>
        <IconButton
          label={m.reader_text_larger()}
          aria-pressed={typography.large}
          data-testid="reader-larger"
          onclick={() => {
            toggle('large');
          }}
        >
          <span class="glyph" aria-hidden="true">A+</span>
        </IconButton>
        <IconButton
          label={m.reader_item_delete()}
          disabled={store.busy}
          data-testid="reader-delete"
          onclick={() => {
            confirmingDelete = true;
          }}
        >
          <Trash2Icon />
        </IconButton>
      </div>
    </div>
    <h2 class="title" data-testid="reader-article-title">{item.title}</h2>
    <p class="meta">{meta}</p>
    <p class="source">
      <span class="badge" title={m.reader_snapshot_hint()} data-testid="reader-snapshot">
        {m.reader_snapshot()}
      </span>
      <a
        class="original"
        href={safeHref(item.url)}
        target="_blank"
        rel="noopener noreferrer nofollow"
        data-testid="reader-original"
      >
        {m.reader_original()}
        <ExternalLinkIcon aria-hidden="true" />
      </a>
    </p>
  </header>

  <div class="reader-columns">
    <div class="doc-wrap" bind:this={wrap}>
      <div
        class="doc"
        bind:this={body}
        data-testid="reader-body"
        {@attach draw}
        {@attach anew}
      ></div>
      {#if passage}
        <div class="mark-at" style:top="{at.top}px" style:left="{at.left}px">
          <ReaderHighlightPopover
            bind:open={popoverOpen}
            onSave={keep}
            onDismiss={() => (passage = undefined)}
          />
        </div>
      {/if}
    </div>
    <ReaderHighlights {store} {detail} />
  </div>
</article>

<ConfirmDialog
  bind:open={confirmingDelete}
  title={m.reader_item_delete_title()}
  description={m.reader_item_delete_description({ title: item.title })}
  confirmLabel={m.reader_item_delete()}
  destructive
  onConfirm={() => {
    void removeItem();
  }}
/>

<style>
  .head-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 0.5rem;
  }

  .tools {
    display: flex;
    flex-wrap: wrap;
    gap: 0.125rem;
    margin-inline-start: auto;
  }

  .tools :global([aria-pressed='true']) {
    background: var(--secondary);
    color: var(--foreground);
  }

  .glyph {
    font-size: 0.8125rem;
    font-weight: 600;
  }

  .serif-glyph {
    font-family: ui-serif, Georgia, 'Noto Serif KR', serif;
  }

  .title {
    margin-top: 1rem;
    font-size: 1.75rem;
    font-weight: 700;
    line-height: 1.25;
    text-wrap-style: balance;
  }

  .meta {
    margin-top: 0.5rem;
    color: var(--muted-foreground);
    font-size: 0.875rem;
  }

  .source {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.75rem;
    margin-top: 0.75rem;
    font-size: 0.8125rem;
  }

  .badge {
    padding: 0.125rem 0.5rem;
    border: 1px solid var(--border);
    border-radius: 9999px;
    color: var(--muted-foreground);
  }

  .original {
    display: inline-flex;
    align-items: center;
    gap: 0.25rem;
    min-height: 2rem;
    color: var(--primary);
    text-underline-offset: 3px;
  }

  .original:hover {
    text-decoration: underline;
  }

  .original :global(svg) {
    width: 0.875rem;
    height: 0.875rem;
  }

  .doc-wrap {
    position: relative;
    width: 100%;
    max-width: var(--measure);
    margin-inline: auto;
    font-size: 1.0625rem;
    line-height: 1.75;
  }

  [data-large='true'] .doc-wrap {
    font-size: 1.25rem;
  }

  [data-serif='true'] .doc-wrap {
    font-family: ui-serif, Georgia, 'Noto Serif KR', serif;
  }

  .doc {
    overflow-wrap: anywhere;
  }

  .doc :global(:where(p, ul, ol, blockquote, pre, .reader-table, hr)) {
    margin-block: 0 1.1em;
  }

  .doc :global(:where(h2, h3, h4)) {
    margin-block: 1.6em 0.6em;
    font-weight: 700;
    line-height: 1.3;
  }

  .doc :global(h2) {
    font-size: 1.4em;
  }

  .doc :global(h3) {
    font-size: 1.2em;
  }

  .doc :global(h4) {
    font-size: 1.05em;
  }

  .doc :global(:where(ul, ol)) {
    padding-inline-start: 1.5em;
  }

  .doc :global(ul) {
    list-style: disc;
  }

  .doc :global(ol) {
    list-style: decimal;
  }

  .doc :global(blockquote) {
    padding-inline-start: 1em;
    border-inline-start: 3px solid var(--border);
    color: var(--muted-foreground);
  }

  .doc :global(:where(code, pre)) {
    border-radius: calc(var(--radius) - 2px);
    background: var(--muted);
    font-family: var(--font-mono-stack);
    font-size: 0.875em;
  }

  .doc :global(code) {
    padding: 0.1em 0.3em;
  }

  .doc :global(pre) {
    overflow-x: auto;
    padding: 0.75em 1em;
  }

  .doc :global(pre code) {
    padding: 0;
    background: none;
  }

  .doc :global(a) {
    color: var(--primary);
    text-decoration: underline;
    text-underline-offset: 3px;
  }

  .doc :global(.reader-table) {
    overflow-x: auto;
  }

  .doc :global(table) {
    border-collapse: collapse;
    font-size: 0.9em;
  }

  .doc :global(:where(th, td)) {
    padding: 0.35em 0.6em;
    border: 1px solid var(--border);
    text-align: start;
  }

  .doc :global(hr) {
    border: 0;
    border-top: 1px solid var(--border);
  }

  .doc :global(mark) {
    border-radius: 2px;
    color: inherit;
    scroll-margin-block: 6rem;
  }

  .doc :global(.reader-mark-yellow) {
    background: var(--option-yellow);
  }

  .doc :global(.reader-mark-green) {
    background: var(--option-green);
  }

  .doc :global(.reader-mark-blue) {
    background: var(--option-blue);
  }

  .doc :global(.reader-mark-pink) {
    background: var(--option-pink);
  }

  .doc :global(mark[data-fsrs-anchor-hit='true']) {
    outline: 2px solid var(--ring);
    outline-offset: 2px;
  }

  .mark-at {
    position: absolute;
    z-index: 10;
  }
</style>
