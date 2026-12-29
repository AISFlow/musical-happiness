<!--
  The search of a published site (⌘K / Ctrl+K): its pages or cards whose title or text
  holds every word typed, as the server finds them, each a link to its page. The words are
  marked in the title and in the text around the first of them, and a page picked opens at
  the section that has them.
-->
<script lang="ts">
  import SearchIcon from '@lucide/svelte/icons/search';
  import { tick } from 'svelte';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { afterOwnSteps, closeOnBack } from '$lib/layout/back.svelte.ts';
  import type { TextPart } from '$lib/logic/wiki-text-match.ts';
  import { SITE_SEARCH_MAX_CHARS } from '$lib/state/site-reader.ts';
  import { Button } from '$lib/ui/button/index.js';
  import * as Dialog from '$lib/ui/dialog/index.js';

  import { excerpt, markWords, searchWords } from './site-snippet.ts';
  import type { SiteView } from './site-view.svelte.ts';

  interface Props {
    open: boolean;
    view: SiteView;
    slug: string;
    hrefOf: (id: string) => string;
    onpick: (id: string) => void;
  }

  let { open = $bindable(), view, slug, hrefOf, onpick }: Props = $props();

  let query = $state('');
  /** Typed and not asked yet, for the wait between keys: nothing is found until it is. */
  let pending = $state(false);
  let timer: ReturnType<typeof setTimeout> | undefined;
  const words = $derived(searchWords(query));

  /** What was asked and found is forgotten, however the dialog closes. */
  function forget(): void {
    clearTimeout(timer);
    pending = false;
    query = '';
    void view.search(slug, '');
  }

  function close(): void {
    open = false;
    forget();
  }

  closeOnBack(() => open, close);

  function typed(text: string): void {
    query = text;
    clearTimeout(timer);
    pending = text.trim() !== '';
    timer = setTimeout(() => {
      pending = false;
      void view.search(slug, text);
    }, 200);
  }

  async function pick(id: string): Promise<void> {
    // Before the dialog forgets the words.
    const sought = { id, words };
    close();
    onpick(id);
    // Closing takes the dialog's entry out of the history, and the browser then scrolls to
    // where the page was: going to the words before that would be undone.
    await tick();
    afterOwnSteps(() => {
      requestAnimationFrame(() => {
        view.sought = sought;
      });
    });
  }
</script>

{#snippet marked(parts: TextPart[])}
  {#each parts as part (part.at)}{#if part.matched}<mark>
        {part.text}
      </mark>{:else}{part.text}{/if}{/each}
{/snippet}

<Dialog.Root
  bind:open
  onOpenChange={(now: boolean) => {
    if (!now) forget();
  }}
>
  <Dialog.Content
    data-testid="site-search-dialog"
    class="top-[12dvh] w-[min(36rem,calc(100%-2rem))] max-w-none translate-y-0 gap-3 sm:max-w-none"
  >
    <Dialog.Header>
      <Dialog.Title>{m.site_search()}</Dialog.Title>
    </Dialog.Header>
    <label class="search">
      <SearchIcon class="size-4 text-muted-foreground" aria-hidden="true" />
      <input
        type="search"
        value={query}
        maxlength={SITE_SEARCH_MAX_CHARS}
        placeholder={m.site_search_placeholder()}
        aria-label={m.site_search()}
        data-testid="site-search-input"
        oninput={(event: Event) => {
          typed((event.currentTarget as HTMLInputElement).value);
        }}
      />
    </label>
    <div aria-live="polite" class="results">
      {#if query.trim() === ''}
        <p class="note">{m.site_search_hint()}</p>
      {:else if (pending || view.searching) && view.hits.length === 0}
        <p class="note">{m.site_loading()}</p>
      {:else if view.searchFailed}
        <p class="note" role="alert">{m.site_search_failed()}</p>
        <Button
          variant="outline"
          class="roomy:min-h-touch"
          data-testid="site-search-retry"
          onclick={() => void view.search(slug, query)}
        >
          {m.site_retry()}
        </Button>
      {:else if view.hits.length === 0}
        <p class="note">{m.site_search_empty()}</p>
      {:else}
        <ul role="list">
          {#each view.hits as hit (hit.id)}
            <li>
              <a
                class="hit"
                href={hrefOf(hit.id)}
                data-testid="site-search-hit"
                onclick={(event: MouseEvent) => {
                  if (event.metaKey || event.ctrlKey || event.shiftKey) return;
                  event.preventDefault();
                  void pick(hit.id);
                }}
              >
                <span class="hit-title">
                  {#if hit.title}{@render marked(markWords(hit.title, words))}
                  {:else}{m.site_untitled()}{/if}
                </span>
                {#if hit.snippet}
                  <span class="snippet" data-testid="site-search-snippet">
                    {@render marked(excerpt(hit.snippet, words))}
                  </span>
                {/if}
              </a>
            </li>
          {/each}
        </ul>
      {/if}
    </div>
  </Dialog.Content>
</Dialog.Root>

<style>
  .search {
    display: flex;
    align-items: center;
    gap: 0.5rem;
    padding: 0 0.75rem;
    border: 1px solid var(--border);
    border-radius: 10px;
  }
  .search:focus-within {
    border-color: var(--foreground);
  }
  .search input {
    flex: 1;
    min-inline-size: 0;
    min-block-size: 2.75rem;
    background: transparent;
    outline: none;
  }
  .results {
    max-block-size: 50dvh;
    overflow-y: auto;
  }
  .note {
    padding: 0.75rem 0.25rem;
    color: var(--muted-foreground);
  }
  ul {
    display: grid;
    gap: 2px;
    margin: 0;
    padding: 0;
    list-style: none;
  }
  .hit {
    display: grid;
    gap: 0.125rem;
    min-block-size: 44px;
    padding: 0.5rem 0.75rem;
    border-radius: 6px;
    text-decoration: none;
    word-break: keep-all;
  }
  .hit:hover,
  .hit:focus-visible {
    background: var(--muted);
    outline: none;
  }
  .hit-title {
    font-weight: 500;
  }
  .snippet {
    display: -webkit-box;
    overflow: hidden;
    color: var(--muted-foreground);
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 2;
    line-clamp: 2;
  }
  mark {
    border-radius: 3px;
    background: color-mix(in oklab, var(--primary) 15%, transparent);
    color: var(--foreground);
    font-weight: 600;
  }
</style>
