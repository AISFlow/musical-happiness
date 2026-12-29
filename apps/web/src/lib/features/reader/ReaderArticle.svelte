<!--
  Open reader article: title, tools, the way to its headings and how far it was read,
  Markdown body with highlights, and `#hl-{id}` scroll.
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
  import { safeHref } from '$lib/logic/reader-digest.ts';
  import type { HighlightColor, ReaderApi, ReaderItemDetail } from '$lib/state/reader-types.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';

  import ReaderHighlightPopover from './ReaderHighlightPopover.svelte';
  import ReaderHighlights from './ReaderHighlights.svelte';
  import ReaderOutline from './ReaderOutline.svelte';
  import ReaderProgress from './ReaderProgress.svelte';
  import { drawMarkdown, markHighlights, selectionIn } from './reader-markdown.ts';
  import {
    goToHeading,
    minutesToRead,
    outlineOf,
    sectionsOf,
    type OutlineEntry,
  } from './reader-outline.ts';
  import type { SentPlace } from './reader-place.ts';
  import type { ReaderStore } from './reader-store.svelte.ts';
  import { readTypography, writeTypography } from './typography.ts';

  interface Props {
    store: ReaderStore;
    detail: ReaderItemDetail;
    onBack: () => void;
    /** Keeps how far the article was read on this device, where the backend does. */
    reader?: (() => Promise<ReaderApi>) | undefined;
    workspace?: Workspace | undefined;
    onNavigate?: ((to: SentPlace) => void) | undefined;
  }

  let { store, detail, onBack, reader, workspace, onNavigate }: Props = $props();

  const item = $derived(detail.item);
  /** One article for as long as this is shown (ReaderScreen.svelte). */
  const itemId = untrack(() => detail.item.id);
  const renderKey = $derived(
    `${detail.item.id}\0${detail.contentMarkdown}\0${detail.highlights.map((h) => `${h.id}:${h.color}:${h.startOffset}:${h.endOffset}`).join('|')}`,
  );
  let typography = $state(readTypography());
  let body = $state<HTMLElement | null>(null);
  let wrap = $state<HTMLElement | null>(null);
  let markBox: HTMLElement | null = null;
  let passage = $state.raw<{ start: number; end: number; text: string } | undefined>();
  let popoverOpen = $state(false);
  let pressingMark = false;
  let confirmingDelete = $state(false);
  let at = $state.raw<{ top: number; left: number }>({ top: 0, left: 0 });
  /** The headings of the text as it was drawn last. */
  let outline = $state.raw<readonly OutlineEntry[]>([]);
  /** How far the article was read, as it was kept or last told. */
  let read = $state<number>();
  let drawnKey: string | undefined;
  let followedHash: string | undefined;

  /** Heard and focused as ever, but not to be pressed (`ReaderMarks.free`). */
  const held = $derived(!store.marks.free(item));
  const markdown = $derived(detail.contentMarkdown);
  const minutes = $derived(minutesToRead(markdown));
  const meta = $derived(
    [
      item.siteName,
      item.author,
      item.publishedAt === null
        ? ''
        : new Intl.DateTimeFormat(getLocale(), { dateStyle: 'medium' }).format(item.publishedAt),
      m.reader_reading_time({ minutes }),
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
    // The pane is the same for every article: a new one is read from its top.
    const pane = drawnKey === undefined ? node.closest('.reader-pane') : null;
    if (pane) pane.scrollTop = 0;
    drawnKey = key;
    drawMarkdown(
      untrack(() => detail.contentMarkdown),
      node,
    );
    markHighlights(
      node,
      untrack(() => detail.highlights),
    );
    outline = outlineOf(node);
    followHash();
  }

  function clearPassage(): void {
    passage = undefined;
    popoverOpen = false;
    pressingMark = false;
  }

  function endMarkPress(): void {
    if (!pressingMark) return;
    setTimeout(() => {
      pressingMark = false;
      chose();
    }, 0);
  }

  function chose(): void {
    if (!body || !wrap) return;
    const chosen = selectionIn(body, document.getSelection());
    if (!chosen) {
      if (!popoverOpen && !pressingMark && !markBox?.contains(document.activeElement)) {
        clearPassage();
      }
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

  async function keep(note: string, color: HighlightColor): Promise<string | undefined> {
    const chosen = passage;
    if (!chosen) return m.reader_problem_invalid();
    const made = await store.highlighting.add(chosen, note, color);
    if (!made) return store.notice || m.reader_problem_offline();
    clearPassage();
    document.getSelection()?.removeAllRanges();
    return undefined;
  }

  async function removeItem(): Promise<void> {
    if ((await store.remove(item)) && !store.open && !store.opening) onBack();
  }

  function anew(node: HTMLElement): () => void {
    node.addEventListener('pointerdown', clearPassage);
    return () => {
      node.removeEventListener('pointerdown', clearPassage);
    };
  }

  function markArea(node: HTMLElement): () => void {
    markBox = node;
    const stop = new AbortController();
    const setPress = (on: boolean) => (): void => {
      pressingMark = on;
    };
    const onOut = (): void => {
      queueMicrotask(chose);
    };
    node.addEventListener('pointerdown', setPress(true), { signal: stop.signal });
    node.addEventListener('click', setPress(false), { signal: stop.signal });
    node.addEventListener('focusout', onOut, { signal: stop.signal });
    return () => {
      if (markBox === node) markBox = null;
      stop.abort();
    };
  }

  function toggle(key: 'serif' | 'large'): () => void {
    return () => {
      typography = { ...typography, [key]: !typography[key] };
      writeTypography(typography);
    };
  }
</script>

<svelte:window
  onhashchange={followHash}
  onpointerup={endMarkPress}
  onpointercancel={endMarkPress}
/>
<svelte:document onselectionchange={chose} />

<article
  class="reader-article"
  data-testid="reader-article"
  data-serif={typography.serif ? 'true' : undefined}
  data-large={typography.large ? 'true' : undefined}
>
  <ReaderProgress
    {body}
    resume={async () => {
      const kept = await (await reader?.())?.progress?.(store.workspaceId, itemId);
      // Read further while this was asked, the article is as far as it was last told.
      read ??= kept;
      return kept;
    }}
    onRead={(progress: number) => {
      read = progress;
      void reader?.().then((api) => api.keepProgress?.(store.workspaceId, itemId, progress));
    }}
  />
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
          tooltip="{m.reader_star()} (S)"
          aria-keyshortcuts="s"
          aria-pressed={item.isStarred}
          aria-disabled={held}
          data-testid="reader-star"
          onclick={() => void store.marks.turn(item, 'star')}
        >
          <StarIcon />
        </IconButton>
        <IconButton
          label={m.reader_archive()}
          tooltip="{m.reader_archive()} (E)"
          aria-keyshortcuts="e"
          aria-pressed={item.isArchived}
          aria-disabled={held}
          data-testid="reader-archive"
          onclick={() => void store.marks.turn(item, 'archive')}
        >
          <ArchiveIcon />
        </IconButton>
        <IconButton
          label={m.reader_mark_unread()}
          aria-pressed={!item.isRead}
          aria-disabled={held}
          data-testid="reader-unread"
          onclick={() => void store.marks.turn(item, 'read')}
        >
          <MailIcon />
        </IconButton>
        <IconButton
          label={m.reader_font_serif()}
          aria-pressed={typography.serif}
          data-testid="reader-serif"
          onclick={toggle('serif')}
        >
          <span class="glyph serif-glyph" aria-hidden="true">가</span>
        </IconButton>
        <IconButton
          label={m.reader_text_larger()}
          aria-pressed={typography.large}
          data-testid="reader-larger"
          onclick={toggle('large')}
        >
          <span class="glyph" aria-hidden="true">A+</span>
        </IconButton>
        <span class="tools-sep" aria-hidden="true"></span>
        <IconButton
          label={m.reader_item_delete()}
          disabled={store.busy || store.opening}
          data-testid="reader-delete"
          class="text-muted-foreground hover:text-destructive"
          onclick={() => (confirmingDelete = true)}
        >
          <Trash2Icon />
        </IconButton>
      </div>
    </div>
    <h2 class="title" data-testid="reader-article-title">{item.title}</h2>
    <p class="meta" data-testid="reader-meta">{meta}</p>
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
    {#if outline.length >= 2}
      <ReaderOutline
        entries={outline}
        onGo={(at: number) => {
          if (body) goToHeading(body, at);
        }}
      />
    {/if}
  </header>

  <div class="reader-columns">
    <div class="doc-wrap" bind:this={wrap}>
      <div
        class="reader-doc"
        bind:this={body}
        data-testid="reader-body"
        {@attach draw}
        {@attach anew}
      ></div>
      {#if passage}
        <div class="mark-at" style:top="{at.top}px" style:left="{at.left}px" {@attach markArea}>
          <ReaderHighlightPopover bind:open={popoverOpen} onSave={keep} onDismiss={clearPassage} />
        </div>
      {/if}
    </div>
    <ReaderHighlights
      {store}
      {detail}
      {workspace}
      {onNavigate}
      progress={read}
      sections={() => (body ? sectionsOf(body) : [])}
    />
  </div>
</article>

<ConfirmDialog
  bind:open={confirmingDelete}
  title={m.reader_item_delete_title()}
  description={m.reader_item_delete_description({ title: item.title })}
  confirmLabel={m.reader_item_delete()}
  destructive
  onConfirm={() => void removeItem()}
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

  /* Only what is held for long is seen to be: a mark is most often taken at once. */
  .tools :global([aria-disabled='true']) {
    opacity: 0.5;
    transition: opacity 0.1s 0.3s;
  }

  .tools :global([aria-pressed='true']) {
    background: var(--secondary);
    color: var(--foreground);
  }

  .tools-sep {
    width: 1px;
    height: 1.25rem;
    margin-inline: 0.25rem;
    align-self: center;
    background: var(--border);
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
    font-weight: 600;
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

  .mark-at {
    position: absolute;
    z-index: 10;
  }
</style>
