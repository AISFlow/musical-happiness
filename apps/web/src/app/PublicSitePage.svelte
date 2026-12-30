<!--
  A published site (`/s/<slug>`, `/s/<slug>/<pageId>`), read by anybody without an
  account: a top bar with the site's title, its search (⌘K), the light or dark page and,
  where the site lets it, its one main action, a copy into the reader's workspace; its
  table of contents; and the page open. Three columns on a wide screen (contents, page,
  the page's headings), two on a laptop with the contents folding away, and on a phone
  the contents in a drawer under the bar.
-->
<script lang="ts" module>
  import { LazyChunk } from '$lib/chunk-reload.svelte.ts';

  // The page's body comes with the editor's drawing of it, loaded once a site is read.
  const articleChunk = new LazyChunk(() => import('$lib/features/public-site/SiteArticle.svelte'));
</script>

<script lang="ts">
  import { untrack } from 'svelte';
  import { MediaQuery } from 'svelte/reactivity';

  import CopyIcon from '@lucide/svelte/icons/copy';
  import ListIcon from '@lucide/svelte/icons/list';
  import MoonIcon from '@lucide/svelte/icons/moon';
  import SearchIcon from '@lucide/svelte/icons/search';
  import SunIcon from '@lucide/svelte/icons/sun';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { nameWindow } from '$lib/layout/window-title.svelte.ts';
  import SiteCloneDialog from '$lib/features/public-site/SiteCloneDialog.svelte';
  import SiteContents from '$lib/features/public-site/SiteContents.svelte';
  import SiteSearchDialog from '$lib/features/public-site/SiteSearchDialog.svelte';
  import { entriesOf, SiteView } from '$lib/features/public-site/site-view.svelte.ts';
  import { display } from '$lib/display.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';
  import * as Tooltip from '$lib/ui/tooltip/index.js';

  import { startPublicSites } from './backend.ts';
  import LazyView from './LazyView.svelte';
  import { keepSiteReturn } from './return-to.ts';
  import type { Router } from './router.svelte.ts';

  let {
    router,
    loadSite = startPublicSites,
  }: { router: Router; loadSite?: typeof startPublicSites } = $props();

  const view = new SiteView(untrack(() => loadSite));
  const wide = new MediaQuery('min-width: 1024px');

  const slug = $derived(router.route.kind === 'site' ? router.route.slug : '');
  const asked = $derived(router.route.kind === 'site' ? router.route.pageId : undefined);
  const shell = $derived(view.shell);
  const entries = $derived(shell ? entriesOf(shell) : []);
  // A wiki opens at its first page; a board at the list of its cards.
  const current = $derived(
    asked ?? (shell?.containerKind === 'wiki' ? view.tree[0]?.page.id : undefined),
  );
  const title = $derived(shell?.siteTitle ?? '');

  let contentsOpen = $state(true);
  let drawerOpen = $state(false);
  let searchOpen = $state(false);
  let cloneOpen = $state(false);
  let contentsButton = $state<HTMLElement | null>(null);
  /** Whether the contents are shown: a column on a wide screen, a drawer on a narrow one. */
  const contentsVisible = $derived(wide.current ? contentsOpen : drawerOpen);
  const drawerCovers = $derived(drawerOpen && !wide.current);

  nameWindow(() => [view.page?.title, title]);

  // Each read depends on the address alone: the view it fills is not read here, or an
  // answer, once shown, would ask for itself again.
  $effect(() => {
    const at = slug;
    untrack(() => void view.open(at));
  });

  $effect(() => {
    const at = slug;
    const pageId = current;
    untrack(() => {
      if (!pageId) view.closePage();
      else void view.openPage(at, pageId);
    });
  });

  function hrefOf(pageId: string): string {
    return router.href({ kind: 'site', slug, pageId });
  }

  /** Closes the drawer, which hides what had the focus: its button takes the focus back. */
  function closeDrawer(): void {
    if (!drawerOpen) return;
    drawerOpen = false;
    if (!wide.current) contentsButton?.focus();
  }

  function openPage(pageId: string): void {
    closeDrawer();
    router.go({ kind: 'site', slug, pageId });
    window.scrollTo({ top: 0 });
  }

  function copyHref(workspaceId: string, containerId: string): string {
    return shell?.containerKind === 'wiki'
      ? router.href({ workspaceId, wikiId: containerId })
      : router.href({ workspaceId, boardId: containerId });
  }

  function signIn(): void {
    keepSiteReturn(location.pathname);
    location.assign(router.href({}));
  }

  const dark = $derived(display.resolved.theme === 'dark');
  const contentsLabel = $derived(contentsVisible ? m.site_contents_hide() : m.site_contents_show());
  const themeLabel = $derived(dark ? m.site_theme_to_light() : m.site_theme_to_dark());

  /**
   * The other of light and dark, for this visit alone: `watchDisplay` applies it as it
   * does every setting, and what the device remembers (an account's, if any) stays.
   */
  function toggleTheme(): void {
    display.settings = { ...display.settings, theme: dark ? 'light' : 'dark' };
  }

  function onKeydown(event: KeyboardEvent): void {
    if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === 'k' && shell?.allowSearch) {
      event.preventDefault();
      searchOpen = true;
    } else if (event.key === 'Escape') {
      closeDrawer();
    }
  }
</script>

<svelte:window onkeydown={onKeydown} />

<Tooltip.Provider>
  <div class="site" data-testid="public-site">
    <header class="bar" data-print-hide>
      <Tooltip.Tip text={contentsLabel}>
        {#snippet child({ props: tipProps }: { props: Record<string, unknown> })}
          <Button
            variant="ghost"
            size="icon"
            class="bar-button"
            bind:ref={contentsButton}
            aria-label={contentsLabel}
            aria-expanded={contentsVisible}
            aria-controls="site-contents"
            data-testid="site-contents-toggle"
            {...Tooltip.mergeTipProps(tipProps, {
              onclick: () => {
                if (wide.current) contentsOpen = !contentsOpen;
                else drawerOpen = !drawerOpen;
              },
            })}
          >
            <ListIcon />
          </Button>
        {/snippet}
      </Tooltip.Tip>
      <a class="site-title" href={router.href({ kind: 'site', slug })} data-testid="site-title">
        {#if shell?.icon}<span aria-hidden="true">{shell.icon}</span>{/if}
        <span>{title}</span>
      </a>
      <div class="tools">
        {#if shell?.allowSearch}
          <Tooltip.Tip text={wide.current ? undefined : m.site_search()}>
            {#snippet child({ props: tipProps }: { props: Record<string, unknown> })}
              <Button
                variant="ghost"
                class="bar-button search-button"
                aria-label={m.site_search()}
                aria-keyshortcuts="Meta+K Control+K"
                data-testid="site-search"
                {...Tooltip.mergeTipProps(tipProps, {
                  onclick: () => {
                    searchOpen = true;
                  },
                })}
              >
                <SearchIcon />
                <span class="search-label">{m.site_search()}</span>
                <kbd class="search-label">⌘K</kbd>
              </Button>
            {/snippet}
          </Tooltip.Tip>
        {/if}
        <Tooltip.Tip text={themeLabel}>
          {#snippet child({ props: tipProps }: { props: Record<string, unknown> })}
            <Button
              variant="ghost"
              size="icon"
              class="bar-button"
              aria-label={themeLabel}
              data-testid="site-theme"
              {...Tooltip.mergeTipProps(tipProps, { onclick: toggleTheme })}
            >
              {#if dark}<MoonIcon />{:else}<SunIcon />{/if}
            </Button>
          {/snippet}
        </Tooltip.Tip>
        {#if shell?.allowTemplateClone}
          <Tooltip.Tip text={wide.current ? undefined : m.site_clone()}>
            {#snippet child({ props: tipProps }: { props: Record<string, unknown> })}
              <Button
                class="bar-button"
                aria-label={wide.current ? undefined : m.site_clone()}
                data-testid="site-clone"
                {...Tooltip.mergeTipProps(tipProps, {
                  onclick: () => {
                    cloneOpen = true;
                  },
                })}
              >
                <CopyIcon />
                <span class="clone-label">{m.site_clone()}</span>
              </Button>
            {/snippet}
          </Tooltip.Tip>
        {/if}
      </div>
    </header>

    {#if view.status === 'ready' && shell}
      <div class={['body', !contentsOpen && 'folded']}>
        <nav
          id="site-contents"
          class="site-nav"
          aria-label={m.site_contents()}
          hidden={!contentsVisible}
          data-print-hide
        >
          <SiteContents
            tree={view.tree}
            {current}
            {hrefOf}
            sections={view.sections}
            covers={drawerCovers}
            onopen={openPage}
            onclose={() => {
              drawerOpen = false;
            }}
          />
        </nav>
        <main class="main" inert={drawerCovers}>
          <LazyView chunk={articleChunk}>
            {#snippet children(SiteArticle)}
              <SiteArticle {view} {slug} {shell} {entries} {current} {hrefOf} onopen={openPage} />
            {/snippet}
          </LazyView>
        </main>
      </div>
    {:else}
      <main class="state" aria-live="polite">
        {#if view.status === 'loading'}
          <div class="site-skeleton" data-testid="site-skeleton">
            <span class="sr-only">{m.site_loading()}</span>
            <div class="site-skel-bar site-skel-title" aria-hidden="true"></div>
            <div class="site-skel-bar" aria-hidden="true"></div>
            <div class="site-skel-bar site-skel-short" aria-hidden="true"></div>
          </div>
        {:else if view.status === 'missing'}
          <h1 class="state-title">{m.site_missing_title()}</h1>
          <p>{m.site_missing_body()}</p>
        {:else}
          <p role="alert">{m.site_failed()}</p>
          <Button variant="outline" onclick={() => void view.open(slug)}>{m.site_retry()}</Button>
        {/if}
      </main>
    {/if}
  </div>

  {#if shell?.allowSearch}
    <SiteSearchDialog bind:open={searchOpen} {view} {slug} {hrefOf} onpick={openPage} />
  {/if}
  {#if shell?.allowTemplateClone}
    <SiteCloneDialog
      bind:open={cloneOpen}
      {view}
      {slug}
      siteTitle={title}
      {copyHref}
      onsignin={signIn}
    />
  {/if}
</Tooltip.Provider>

<style>
  .site {
    min-block-size: calc(100dvh - var(--safe-top));
    padding-block-end: var(--safe-bottom);
    background: var(--background);
    color: var(--foreground);
    word-break: keep-all;
    overflow-wrap: anywhere;
  }
  .bar {
    position: sticky;
    inset-block-start: 0;
    z-index: 20;
    display: flex;
    align-items: center;
    gap: 0.25rem;
    block-size: 3.5rem;
    padding-inline: 0.5rem 0.75rem;
    border-block-end: 1px solid var(--border);
    background: var(--background);
  }
  .site-title {
    display: flex;
    flex: 1;
    min-inline-size: 0;
    align-items: center;
    gap: 0.5rem;
    padding-inline: 0.25rem;
    font-weight: 600;
    text-decoration: none;
  }
  .site-title span:last-child {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .tools {
    display: flex;
    align-items: center;
    gap: 0.25rem;
  }
  .tools kbd {
    padding: 0 0.25rem;
    border: 1px solid var(--border);
    border-radius: 3px;
    color: var(--muted-foreground);
    font-size: 0.75rem;
  }
  .body {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
  }
  .site-nav {
    position: fixed;
    inset: 3.5rem 0 auto;
    z-index: 15;
    max-block-size: 70dvh;
    overflow-y: auto;
    border-block-end: 1px solid var(--border);
    background: var(--background);
  }
  .state {
    display: grid;
    gap: 0.75rem;
    justify-items: start;
    max-inline-size: 40rem;
    margin-inline: auto;
    padding: 4rem 1.5rem;
    color: var(--muted-foreground);
  }
  .state-title {
    color: var(--foreground);
    font-size: 1.5rem;
    font-weight: 600;
  }
  .site-skeleton {
    display: grid;
    inline-size: 100%;
    gap: 0.75rem;
  }
  .site-skel-bar {
    block-size: 1rem;
    inline-size: 100%;
    border-radius: 6px;
    background: var(--muted);
  }
  .site-skel-title {
    block-size: 1.75rem;
    inline-size: 55%;
  }
  .site-skel-short {
    inline-size: 72%;
  }
  .search-label,
  .clone-label {
    display: none;
  }
  .site :global(.bar-button) {
    min-block-size: 44px;
    min-inline-size: 44px;
  }
  @media (min-width: 1024px) {
    .body {
      grid-template-columns: 16rem minmax(0, 1fr);
    }
    .body.folded {
      grid-template-columns: minmax(0, 1fr);
    }
    .site-nav {
      position: sticky;
      inset: 3.5rem auto auto;
      block-size: calc(100dvh - 3.5rem);
      max-block-size: none;
      border-block-end: 0;
      border-inline-end: 1px solid var(--border);
    }
    .search-label,
    .clone-label {
      display: inline;
    }
    .site :global(.bar-button) {
      min-block-size: 2.25rem;
      min-inline-size: 2.25rem;
    }
  }
  @media (min-width: 90rem) {
    .body {
      grid-template-columns: 18rem minmax(0, 1fr);
    }
  }
  @media (min-width: 120rem) {
    .body {
      grid-template-columns: 19rem minmax(0, 1fr);
    }
  }
  /* The page alone, as wide as the paper: the bar and the contents are not on it. */
  @media print {
    .site {
      min-block-size: 0;
      padding-block-end: 0;
    }
    .body {
      display: block;
    }
  }
</style>
