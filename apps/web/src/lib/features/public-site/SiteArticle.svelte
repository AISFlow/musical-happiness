<!--
  What a published site shows of itself: the page or the card open, with its body, and
  on a wide screen the headings of that page beside it; or, for a board's site with no
  card open, the list of its cards. A reference in a body opens a page of the site; one
  to anything else was emptied by the server and is drawn as nothing to open.
-->
<script lang="ts">
  import BodyView from '$lib/editor/BodyView.svelte';
  import type { FileSource } from '$lib/editor/files.ts';
  import type { ReferenceDrawing } from '$lib/editor/reference-chip.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { SiteShell } from '$lib/state/site-reader.ts';

  import type { SiteEntry, SiteView } from './site-view.svelte.ts';

  interface Props {
    view: SiteView;
    slug: string;
    shell: SiteShell;
    entries: SiteEntry[];
    current: string | undefined;
    hrefOf: (id: string) => string;
    onopen: (id: string) => void;
  }

  let { view, slug, shell, entries, current, hrefOf, onopen }: Props = $props();

  let article = $state<HTMLElement>();

  const byId = $derived(new Map(entries.map((entry) => [entry.id, entry])));
  const headings = $derived(headingsOf(view.page?.body));
  // The images and file blocks of the site's pages are its files, read without a session.
  const files: FileSource = $derived({ url: (fileId: string) => view.fileUrl(slug, fileId) });

  const references: ReferenceDrawing = {
    shown: (id) => {
      const entry = byId.get(id);
      if (!entry) return null;
      const kind = shell.containerKind === 'wiki' ? 'page' : 'card';
      return { title: entry.title, icon: entry.icon, kind, href: hrefOf(id) };
    },
    open: (id) => {
      if (byId.has(id)) onopen(id);
    },
  };

  interface Heading {
    text: string;
    level: number;
  }

  /** The headings of a body, in their order, with their text. */
  function headingsOf(doc: unknown): Heading[] {
    const found: Heading[] = [];
    const textOf = (node: unknown): string => {
      if (typeof node !== 'object' || node === null) return '';
      const { text, content } = node as { text?: unknown; content?: unknown };
      if (typeof text === 'string') return text;
      return Array.isArray(content) ? content.map(textOf).join('') : '';
    };
    const walk = (node: unknown): void => {
      if (typeof node !== 'object' || node === null) return;
      const { type, attrs, content } = node as {
        type?: unknown;
        attrs?: unknown;
        content?: unknown;
      };
      if (type === 'heading') {
        const level = (attrs as { level?: unknown } | undefined)?.level;
        const text = textOf(node).trim();
        if (text) found.push({ text, level: typeof level === 'number' ? level : 1 });
        return;
      }
      if (Array.isArray(content)) content.forEach(walk);
    };
    walk(doc);
    return found;
  }

  function goToHeading(at: number): void {
    const shown = article?.querySelectorAll('h1, h2, h3, h4, h5, h6')[at];
    shown?.scrollIntoView({ block: 'start', behavior: 'smooth' });
  }
</script>

<div class="columns">
  <article class="article" bind:this={article} data-testid="site-article">
    {#if current === undefined && shell.containerKind === 'board'}
      <h1 class="page-title">{shell.siteTitle}</h1>
      {#if shell.siteDescription}<p class="lead">{shell.siteDescription}</p>{/if}
      <ul class="cards" role="list">
        {#each shell.cards as card (card.id)}
          <li>
            <a
              class="card"
              href={hrefOf(card.id)}
              data-testid="site-card"
              onclick={(event: MouseEvent) => {
                if (event.metaKey || event.ctrlKey || event.shiftKey || event.button !== 0) return;
                event.preventDefault();
                onopen(card.id);
              }}
            >
              <span class="card-title">{card.title || m.site_untitled()}</span>
              {#if card.preview?.text}<span class="card-text">{card.preview.text}</span>{/if}
            </a>
          </li>
        {/each}
      </ul>
    {:else if view.pageStatus === 'missing'}
      <p class="lead" role="status">{m.site_page_missing()}</p>
    {:else if view.pageStatus === 'failed'}
      <p class="lead" role="alert">{m.site_failed()}</p>
    {:else if view.page}
      <h1 class="page-title" data-testid="site-page-title">
        {#if view.page.icon}<span aria-hidden="true">{view.page.icon}</span>{/if}
        {view.page.title || m.site_untitled()}
      </h1>
      <BodyView doc={view.page.body} {references} {files}>
        {#snippet empty()}
          <p class="lead">{m.site_empty_page()}</p>
        {/snippet}
      </BodyView>
    {:else if current === undefined}
      <p class="lead" role="status">{m.site_no_pages()}</p>
    {:else}
      <p class="lead" role="status">{m.site_loading()}</p>
    {/if}
  </article>
  {#if headings.length > 1}
    <aside class="site-outline" aria-label={m.site_on_this_page()}>
      <p class="site-outline-title">{m.site_on_this_page()}</p>
      <ul role="list">
        {#each headings as heading, at (at)}
          <li style:--indent={Math.max(0, heading.level - 1)}>
            <button
              type="button"
              onclick={() => {
                goToHeading(at);
              }}
            >
              {heading.text}
            </button>
          </li>
        {/each}
      </ul>
    </aside>
  {/if}
</div>

<style>
  .columns {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
  }
  .article {
    inline-size: 100%;
    max-inline-size: 46rem;
    margin-inline: auto;
    padding: 2rem 1.25rem 6rem;
  }
  .page-title {
    display: flex;
    gap: 0.5rem;
    margin-block-end: 1.25rem;
    font-size: 2rem;
    font-weight: 600;
    line-height: 1.25;
  }
  .lead {
    margin-block-end: 1.5rem;
    color: var(--muted-foreground);
  }
  .cards {
    display: grid;
    gap: 0.75rem;
    margin: 0;
    padding: 0;
    list-style: none;
  }
  .card {
    display: grid;
    gap: 0.25rem;
    min-block-size: 44px;
    padding: 0.75rem 1rem;
    border: 1px solid var(--border);
    border-radius: 12px;
    text-decoration: none;
  }
  .card:hover {
    border-color: var(--muted-foreground);
  }
  .card-title {
    font-weight: 600;
  }
  .card-text {
    display: -webkit-box;
    overflow: hidden;
    color: var(--muted-foreground);
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 3;
    line-clamp: 3;
  }
  .site-outline {
    display: none;
  }
  @media (min-width: 640px) {
    .cards {
      grid-template-columns: repeat(2, minmax(0, 1fr));
    }
    .article {
      padding-inline: 2rem;
    }
  }
  @media (min-width: 1600px) {
    .columns {
      grid-template-columns: minmax(0, 1fr) 15rem;
    }
    .site-outline {
      position: sticky;
      inset-block-start: 3.5rem;
      display: block;
      align-self: start;
      max-block-size: calc(100dvh - 3.5rem);
      overflow-y: auto;
      padding: 2rem 1rem;
      border-inline-start: 1px solid var(--border);
    }
    .site-outline-title {
      margin-block-end: 0.5rem;
      color: var(--muted-foreground);
      font-size: 0.75rem;
      font-weight: 500;
    }
    .site-outline ul {
      display: grid;
      gap: 2px;
      margin: 0;
      padding: 0;
      list-style: none;
    }
    .site-outline button {
      inline-size: 100%;
      padding: 0.25rem 0.5rem;
      padding-inline-start: calc(0.5rem + var(--indent) * 0.75rem);
      border-radius: 6px;
      color: var(--muted-foreground);
      text-align: start;
    }
    .site-outline button:hover {
      background: var(--muted);
      color: var(--foreground);
    }
    .cards {
      grid-template-columns: repeat(3, minmax(0, 1fr));
    }
  }
</style>
