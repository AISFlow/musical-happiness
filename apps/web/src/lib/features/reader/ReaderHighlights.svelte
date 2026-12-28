<!--
  The highlights of the article open, in the order of the text: each with its
  note, a way to it in the text, its quote copied as Markdown
  (`> 인용문 — [제목](url)`) and, for the one who marked it, "FSRS 카드 만들기",
  which makes a card of it in one press (a second press finds the same card),
  a way to change its note and colour, and a way to take it away. Where there
  are several they are narrowed by their colour and by words, and what is shown
  is what is made something of (`ReaderExport`).
-->
<script lang="ts">
  import CopyIcon from '@lucide/svelte/icons/copy';
  import PencilIcon from '@lucide/svelte/icons/pencil';
  import Trash2Icon from '@lucide/svelte/icons/trash-2';
  import { tick, type ComponentProps } from 'svelte';

  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import { focusRevealed } from '$lib/focus.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { inTextOrder, quoteMarkdown } from '$lib/logic/reader-digest.ts';
  import { countColors, narrowHighlights } from '$lib/logic/reader-filter.ts';
  import {
    HIGHLIGHT_COLORS,
    type HighlightColor,
    type ReaderHighlight,
    type ReaderItemDetail,
  } from '$lib/state/reader-types.ts';
  import { Button } from '$lib/ui/button/index.js';
  import { Input } from '$lib/ui/input/index.js';

  import { COLOR_NAMES } from './reader-colors.ts';
  import ReaderExport from './ReaderExport.svelte';
  import ReaderHighlightEdit from './ReaderHighlightEdit.svelte';
  import type { ReaderStore } from './reader-store.svelte.ts';

  interface Props extends Pick<
    ComponentProps<typeof ReaderExport>,
    'progress' | 'sections' | 'workspace' | 'onNavigate'
  > {
    store: ReaderStore;
    detail: ReaderItemDetail;
  }

  let { store, detail, ...made }: Props = $props();

  /** The highlight whose note and colour are being changed. */
  let editing = $state<string | undefined>(undefined);
  let list = $state<HTMLUListElement | null>(null);
  let editTurn = 0;

  async function finishEdit(highlightId: string): Promise<void> {
    const turn = ++editTurn;
    editing = undefined;
    await tick();
    if (turn !== editTurn) return;
    const trigger = Array.from(
      list?.querySelectorAll<HTMLElement>('[data-highlight-edit]') ?? [],
    ).find((button) => button.dataset.highlightEdit === highlightId);
    // Changed so that it is not among those shown, it has taken its button along.
    focusRevealed(trigger ?? wordsField);
  }

  const highlights = $derived(inTextOrder(detail.highlights));
  const counts = $derived(countColors(highlights));
  let chosen = $state<HighlightColor>();
  let words = $state('');
  let wordsField = $state<HTMLInputElement | null>(null);
  $effect(() => {
    // With its last highlight a colour is given up: one marked in it later narrows nothing unasked.
    if (chosen && !counts.has(chosen)) chosen = undefined;
  });
  const shown = $derived(narrowHighlights(highlights, chosen, words));
  /** Those shown, and the one being changed: what is typed of it is not lost as others are narrowed. */
  const listed = $derived(highlights.filter((one) => one.id === editing || shown.includes(one)));

  const source = $derived(detail.item.canonicalUrl || detail.item.url);

  async function copy(highlight: ReaderHighlight): Promise<void> {
    const text = quoteMarkdown(highlight.quoteText, detail.item.title, source);
    try {
      await navigator.clipboard.writeText(text);
      store.say(m.reader_notice_quote_copied());
    } catch {
      store.say(m.reader_problem_clipboard());
    }
  }

  function show(highlight: ReaderHighlight): void {
    const mark = document.getElementById(`hl-${highlight.id}`);
    if (!mark) return;
    const reduced = window.matchMedia('(prefers-reduced-motion: reduce)').matches;
    mark.scrollIntoView({ behavior: reduced ? 'auto' : 'smooth', block: 'center' });
  }
</script>

{#snippet pill(of: HighlightColor | undefined, name: string, count: number)}
  <button
    type="button"
    class="pill"
    data-color={of}
    aria-pressed={chosen === of}
    data-testid="reader-filter-{of ?? 'all'}"
    onclick={() => {
      chosen = of;
    }}
  >
    {name} <span class="count">{count}</span>
  </button>
{/snippet}

<aside class="reader-highlights" data-testid="reader-highlights">
  <div class="head">
    <h3 class="title">{m.reader_highlights_title({ count: highlights.length })}</h3>
  </div>
  <ReaderExport {store} item={detail.item} highlights={shown} {...made} />
  <!-- With words still in it the field stays: the one highlight left may be hidden by them. -->
  {#if highlights.length > 1 || words}
    <div class="narrow">
      <div class="pills" role="group" aria-label={m.reader_filter_color()}>
        {@render pill(undefined, m.reader_filter_all(), highlights.length)}
        {#each HIGHLIGHT_COLORS as one (one)}
          {@const count = counts.get(one)}
          {#if count}{@render pill(one, COLOR_NAMES[one](), count)}{/if}
        {/each}
      </div>
      <Input
        type="search"
        bind:ref={wordsField}
        bind:value={words}
        aria-label={m.reader_filter_words()}
        placeholder={m.reader_filter_words()}
        data-testid="reader-filter-words"
      />
    </div>
  {/if}
  {#if highlights.length === 0}
    <p class="empty">{m.reader_highlights_empty()}</p>
  {:else if listed.length === 0}
    <p class="empty" role="status" data-testid="reader-filter-none">{m.reader_filter_none()}</p>
  {:else}
    <ul class="list" bind:this={list}>
      {#each listed as highlight (highlight.id)}
        <li class="one" data-color={highlight.color} data-testid="reader-highlight">
          <button
            type="button"
            class="quote"
            title={m.reader_highlight_go()}
            onclick={() => {
              show(highlight);
            }}
          >
            {highlight.quoteText}
          </button>
          {#if editing === highlight.id}
            <ReaderHighlightEdit {store} {highlight} onDone={() => void finishEdit(highlight.id)} />
          {:else if highlight.note}
            <p class="note">{highlight.note}</p>
          {/if}
          <div class="actions">
            {#if highlight.mine}
              <Button
                size="sm"
                variant={highlight.fsrsCardId ? 'ghost' : 'secondary'}
                class="roomy:min-h-touch"
                disabled={store.busy}
                data-testid="reader-make-card"
                onclick={() => void store.highlighting.makeCard(highlight)}
              >
                {highlight.fsrsCardId ? m.reader_card_exists() : m.reader_make_card()}
              </Button>
            {/if}
            <IconButton
              label={m.reader_copy_quote()}
              data-testid="reader-copy-quote"
              onclick={() => void copy(highlight)}
            >
              <CopyIcon />
            </IconButton>
            {#if highlight.mine}
              <IconButton
                label={m.reader_highlight_edit()}
                disabled={store.busy || editing === highlight.id}
                data-highlight-edit={highlight.id}
                data-testid="reader-highlight-edit-open"
                onclick={() => {
                  editTurn += 1;
                  editing = highlight.id;
                }}
              >
                <PencilIcon />
              </IconButton>
              <IconButton
                label={m.reader_highlight_delete()}
                disabled={store.busy}
                data-testid="reader-highlight-delete"
                onclick={() => void store.highlighting.remove(highlight)}
              >
                <Trash2Icon />
              </IconButton>
            {/if}
          </div>
        </li>
      {/each}
    </ul>
  {/if}
</aside>

<style>
  .head {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 0.375rem 0.75rem;
    margin-bottom: 0.625rem;
  }

  .title {
    color: var(--muted-foreground);
    font-size: 0.8125rem;
    font-weight: 600;
  }

  .empty {
    color: var(--muted-foreground);
    font-size: 0.875rem;
  }

  .list {
    display: flex;
    flex-direction: column;
    gap: 0.75rem;
  }

  .one {
    padding-inline-start: 0.75rem;
    border-inline-start: 3px solid var(--swatch, var(--border));
  }

  .narrow {
    display: grid;
    gap: 0.5rem;
    margin-bottom: 0.75rem;
  }

  .pills {
    display: flex;
    flex-wrap: wrap;
    gap: 0.375rem;
  }

  .pill {
    display: inline-flex;
    align-items: center;
    gap: 0.375rem;
    min-height: 2rem;
    padding-inline: 0.625rem;
    border: 1px solid var(--border);
    border-radius: 9999px;
    font-size: 0.75rem;
  }

  :global([data-density='comfortable']) .pill {
    min-height: var(--spacing-touch, 2.75rem);
  }

  @media (pointer: coarse) {
    :global(html:not([data-density])) .pill {
      min-height: var(--spacing-touch, 2.75rem);
    }
  }

  .pill[data-color]::before {
    width: 0.5rem;
    height: 0.5rem;
    border-radius: 9999px;
    background: var(--swatch);
    content: '';
  }

  .pill[aria-pressed='true'] {
    border-color: var(--foreground);
    background: var(--secondary);
  }

  .pill:focus-visible {
    outline: 2px solid var(--ring);
    outline-offset: 2px;
  }

  .count {
    color: var(--muted-foreground);
  }

  [data-color='yellow'] {
    --swatch: var(--option-yellow);
  }

  [data-color='green'] {
    --swatch: var(--option-green);
  }

  [data-color='blue'] {
    --swatch: var(--option-blue);
  }

  [data-color='pink'] {
    --swatch: var(--option-pink);
  }

  .quote {
    display: -webkit-box;
    overflow: hidden;
    font-size: 0.875rem;
    line-height: 1.5;
    text-align: start;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 6;
    line-clamp: 6;
  }

  .quote:hover {
    text-decoration: underline;
    text-underline-offset: 3px;
  }

  .quote:focus-visible {
    outline: 2px solid var(--ring);
    outline-offset: 2px;
  }

  .note {
    margin-top: 0.25rem;
    color: var(--muted-foreground);
    font-size: 0.8125rem;
    white-space: pre-wrap;
  }

  .actions {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.25rem;
    margin-top: 0.375rem;
  }
</style>
