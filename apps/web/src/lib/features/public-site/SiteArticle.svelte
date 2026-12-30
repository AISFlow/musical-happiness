<!--
  What a published site shows of itself: the page or the card open, with its body, and
  on a wide screen the headings of that page beside it; or, for a board's site with no
  card open, the list of its cards. A reference in a body opens a page of the site; one
  to anything else was emptied by the server and is drawn as nothing to open.

  Under its title a page says how long it takes to read, and beside it are the buttons
  that copy the page as Markdown and print it. Under the page are the steps to the ones
  read before and after it. Each heading has a button that copies the link to its section,
  and an address that has one opens there, as a page found by a search does at the section
  it was found by. On paper there is the site's title, the page's and its body, and nothing
  to press.
-->
<script lang="ts">
  import { untrack } from 'svelte';

  import PrinterIcon from '@lucide/svelte/icons/printer';

  import CopyButton from '$lib/components/copy-button/CopyButton.svelte';
  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import BodyView from '$lib/editor/BodyView.svelte';
  import type { FileSource } from '$lib/editor/files.ts';
  import type { ReferenceDrawing } from '$lib/editor/reference-chip.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { sectionAsked, sectionLink } from '$lib/logic/public-site-anchors.ts';
  import { readingOrder, stepsFrom } from '$lib/logic/public-site-nav.ts';
  import type { SiteShell } from '$lib/state/site-reader.ts';

  import SiteLinkRefused from './SiteLinkRefused.svelte';
  import SiteNeighbors from './SiteNeighbors.svelte';
  import SiteOutline from './SiteOutline.svelte';
  import SiteReading from './SiteReading.svelte';
  import { linkSections, type CopiedLink } from './section-links.ts';
  import {
    headingElements,
    headingsOf,
    revealHeading,
    sectionHolding,
    type OutlineHeading,
  } from './site-outline.ts';
  import { pageMarkdown } from './site-reading.ts';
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

  /** The element the page's body is drawn into, below its title. */
  let body = $state<HTMLElement>();

  const byId = $derived(new Map(entries.map((entry) => [entry.id, entry])));
  const headings = $derived(headingsOf(view.page?.body));
  const order = $derived(readingOrder(view.tree));
  const steps = $derived(stepsFrom(order, current));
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
      if (byId.has(id)) follow(id);
    },
  };

  /** The page asked for from within the article, whose title takes the focus once it is drawn. */
  let followed: string | undefined;

  /** Opens a page by something in the article, which goes with the page it is in. */
  function follow(id: string): void {
    followed = id;
    onopen(id);
  }

  /** The focus goes to the title of the page followed to, and is read out from there. */
  function takeFocus(title: HTMLElement): void {
    const wanted = followed;
    // Another page drawn instead was opened otherwise since: it was not followed to.
    followed = undefined;
    if (wanted !== undefined && view.page?.id === wanted) title.focus({ preventScroll: true });
  }

  /** Scrolls to the section the address asks for, if the page has it. */
  function goToAddress(): void {
    const slug = sectionAsked(location.hash);
    const heading = headings.find((each) => each.slug === slug);
    if (heading) revealHeading(body, heading);
  }

  /**
   * Scrolls to a section picked from the outline: at once for who asked for less motion, and
   * for who enters the page from contents that covered it, with the focus.
   */
  function reveal(heading: OutlineHeading, entering = false): void {
    const still = entering || window.matchMedia('(prefers-reduced-motion: reduce)').matches;
    revealHeading(body, heading, { behavior: still ? 'auto' : 'smooth', focused: entering });
  }

  /**
   * Opens a page picked from the search at the section it was found by, once: at its top
   * where the words are in its title or before its first heading.
   */
  function goToSought(drawn: HTMLElement): void {
    const { page, sought } = view;
    if (!page || sought?.id !== page.id) return;
    view.sought = undefined;
    const at = sectionHolding(page.body, sought.words);
    if (at === undefined) window.scrollTo({ top: 0 });
    else revealHeading(drawn, { at });
  }

  /** The page as Markdown, with the addresses that open its pages and its files elsewhere. */
  function markdown(): string {
    const { page } = view;
    if (!page) return '';
    const absolute = (address: string): string => new URL(address, location.origin).href;
    return pageMarkdown(page.title || m.site_untitled(), page.body, {
      person: () => m['centerPanel.unknown-user'](),
      page: (id) => {
        const entry = byId.get(id);
        return entry && { title: entry.title || m.site_untitled(), href: absolute(hrefOf(id)) };
      },
      file: m.site_copy_file(),
      image: m.site_copy_image(),
      fileUrl: (id) => {
        const url = view.fileUrl(slug, id);
        return url === undefined ? undefined : absolute(url);
      },
    });
  }

  /** Whether the browser would not let the page open be copied. */
  let refused = $state(false);

  /** The last link to a section that was asked for, while there is something to say of it. */
  let asked = $state.raw<CopiedLink | undefined>();

  function closeRefused(): void {
    const button = asked?.button;
    asked = undefined;
    button?.focus();
  }

  /** The body drawn has the links to its sections, and is opened at the one asked for. */
  function drawSections(drawn: HTMLElement): (() => void) | undefined {
    const id = view.page?.id;
    if (id === undefined) return undefined;
    const elements = headingElements(drawn);
    const unfollow = view.sections.follow(drawn, headings, elements, reveal);
    const unlink = linkSections(drawn, elements, headings, {
      // The address of the page itself: a site's own shows whichever page is its first.
      linkTo: (slug) => sectionLink(new URL(hrefOf(id), location.origin), slug),
      tell: (link) => {
        asked = link;
      },
    });
    untrack(goToAddress);
    return () => {
      unfollow();
      unlink();
      refused = false;
    };
  }
</script>

<svelte:window onhashchange={goToAddress} />

<div class="columns">
  <article class="article" data-testid="site-article">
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
                follow(card.id);
              }}
            >
              <span class="card-title">{card.title || m.site_untitled()}</span>
              {#if card.preview?.text}<span class="card-text">{card.preview.text}</span>{/if}
            </a>
          </li>
        {/each}
      </ul>
      {#if !shell.cardsComplete}
        <p class="lead more" role="note">{m.site_cards_more({ count: shell.cards.length })}</p>
      {/if}
    {:else if view.pageStatus === 'missing'}
      <p class="lead" role="status">{m.site_page_missing()}</p>
    {:else if view.pageStatus === 'failed'}
      <p class="lead" role="alert">{m.site_failed()}</p>
    {:else if view.page}
      <p class="site-name" data-print-document-title>{shell.siteTitle}</p>
      <div class="head">
        <h1 class="page-title" tabindex="-1" data-testid="site-page-title" {@attach takeFocus}>
          {#if view.page.icon}<span aria-hidden="true">{view.page.icon}</span>{/if}
          {view.page.title || m.site_untitled()}
        </h1>
        <span data-print-hide>
          <CopyButton
            text={markdown()}
            label={m.site_copy_markdown()}
            iconOnly
            variant="ghost"
            testId="site-copy-markdown"
            onCopied={() => {
              refused = false;
            }}
            onFailed={() => {
              refused = true;
            }}
          />
        </span>
        <IconButton
          label={m.public_site_print()}
          data-testid="site-print"
          data-print-hide
          onclick={() => {
            window.print();
          }}
        >
          <PrinterIcon />
        </IconButton>
      </div>
      <SiteReading body={view.page.body} sections={headings.length} />
      {#if refused}
        <p class="lead" role="alert" data-print-hide>{m.site_copy_refused()}</p>
      {/if}
      <div class="body" bind:this={body} {@attach drawSections} {@attach goToSought}>
        <BodyView doc={view.page.body} {references} {files}>
          {#snippet empty()}
            <p class="lead">{m.site_empty_page()}</p>
          {/snippet}
        </BodyView>
      </div>
    {:else if current === undefined}
      <p class="lead" role="status">{m.site_no_pages()}</p>
    {:else}
      <div class="article-skeleton" role="status" data-testid="site-article-skeleton">
        <span class="sr-only">{m.site_loading()}</span>
        <div class="skel-bar skel-heading" aria-hidden="true"></div>
        <div class="skel-bar" aria-hidden="true"></div>
        <div class="skel-bar skel-mid" aria-hidden="true"></div>
      </div>
    {/if}
    <SiteNeighbors {steps} drawn={view.pageStatus !== 'loading'} {hrefOf} onstep={follow} />
  </article>
  {#if headings.length > 1}
    <aside class="site-outline" aria-label={m.site_on_this_page()} data-print-hide>
      <SiteOutline {headings} reading={view.sections.reading} onpick={reveal} />
    </aside>
  {/if}
</div>
<span class="sr-only empty:hidden" role="status" data-testid="site-section-said">
  {#key asked}{asked?.copied ? m.ui_copied() : ''}{/key}
</span>
{#if asked && !asked.copied}<SiteLinkRefused link={asked.link} onclose={closeRefused} />{/if}

<style>
  .columns {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
  }
  .article {
    inline-size: 100%;
    max-inline-size: 52rem;
    margin-inline: auto;
    padding: 2rem 1.25rem 6rem;
  }
  /* Only on paper, where the bar that says it is not (styles/print.css). */
  .site-name {
    display: none;
  }
  .head {
    display: flex;
    align-items: start;
    gap: 0.5rem;
  }
  .page-title {
    display: flex;
    flex: 1;
    min-inline-size: 0;
    gap: 0.5rem;
    margin-block-end: 1.25rem;
    font-size: 2rem;
    font-weight: 600;
    line-height: 1.25;
  }
  /* It takes the focus to be read from, not to be pressed. */
  .page-title:focus {
    outline: none;
  }
  .lead {
    margin-block-end: 1.5rem;
    color: var(--muted-foreground);
  }
  /* A heading scrolled to stays clear of the site's bar (3.5rem, sticky). */
  .body :global(:is(h1, h2, h3)) {
    scroll-margin-block-start: 4.5rem;
  }
  .body :global(:is(h1, h2, h3):focus) {
    outline: none;
  }
  /* As tall as a finger where it has to be, and the line of the heading no taller for it. */
  .body :global(.section-link) {
    display: inline-flex;
    margin-block: -0.75rem;
    color: var(--muted-foreground);
    vertical-align: middle;
    white-space: normal;
  }
  .body :global(.section-link button[data-copied] .section-copy),
  .body :global(.section-link button:not([data-copied]) .section-copied) {
    display: none;
  }
  /* Seen only when pointed at, it takes no room: a full line would go on to an empty one. */
  @media (hover: hover) and (pointer: fine) {
    .article {
      overflow-x: clip;
    }
    .body :global(.section-link) {
      inline-size: 0;
    }
    .body :global(.section-link:not(:focus-within, :has([data-copied]))) {
      opacity: 0;
    }
    .body :global(:is(h1, h2, h3):hover .section-link) {
      opacity: 1;
    }
  }
  .more {
    margin-block: 1.5rem 0;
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
    font-weight: 500;
  }
  .article-skeleton {
    display: grid;
    gap: 0.75rem;
  }
  .skel-bar {
    block-size: 1rem;
    inline-size: 100%;
    border-radius: 6px;
    background: var(--muted);
  }
  .skel-heading {
    block-size: 2rem;
    inline-size: 50%;
    margin-block-end: 0.5rem;
  }
  .skel-mid {
    inline-size: 76%;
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
  @media (min-width: 90rem) {
    .columns {
      grid-template-columns: minmax(0, 1fr) 15.5rem;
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
    .cards {
      grid-template-columns: repeat(3, minmax(0, 1fr));
    }
  }
  @media (min-width: 120rem) {
    .columns {
      grid-template-columns: minmax(0, 1fr) 17rem;
    }
  }
  /* The colours of paper and what is not on it are the app's (styles/print.css). */
  @media print {
    .columns {
      display: block;
    }
    .article {
      max-inline-size: none;
      padding: 0;
      overflow: visible;
    }
    .page-title {
      break-after: avoid;
    }
    .card,
    .body :global(:is(pre, table)) {
      break-inside: avoid;
    }
  }
</style>
