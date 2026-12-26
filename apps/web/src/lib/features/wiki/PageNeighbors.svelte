<!--
  Where the page shown is in its wiki, at its head: the pages above it, each a
  link, and among the pages beside it its place, with the one before, the one
  after, and all of them in a menu. A page alone in its wiki has none of it.
  While the pages are being read its row is kept, for the page not to move.
-->
<script lang="ts">
  import ChevronDownIcon from '@lucide/svelte/icons/chevron-down';
  import ChevronLeftIcon from '@lucide/svelte/icons/chevron-left';
  import ChevronRightIcon from '@lucide/svelte/icons/chevron-right';

  import ActionMenu from '$lib/components/menu/ActionMenu.svelte';
  import { followedHere, type MenuAction } from '$lib/components/menu/actions.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { neighborsOf } from '$lib/logic/wiki-neighbors.ts';
  import type { WikiPage } from '$lib/state/wiki-types.ts';
  import type { WikiStore } from '$lib/state/wiki.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';

  interface Props {
    wiki: Pick<WikiStore, 'tree' | 'pagesReady'>;
    pageId: string;
    pageHref: (pageId: string) => string;
    onOpenPage: (pageId: string) => void;
  }

  let { wiki, pageId, pageHref, onOpenPage }: Props = $props();

  /** How many of the pages above are named; those further up are in the tree. */
  const NAMED_ABOVE = 2;

  const place = $derived(neighborsOf(wiki.tree, pageId));
  const above = $derived(place?.above.slice(-NAMED_ABOVE) ?? []);
  const siblings = $derived(place?.siblings ?? []);
  const at = $derived(place?.at ?? 0);
  const titleOf = (page: WikiPage): string => page.title || m.wiki_page_untitled();

  const choices = $derived(
    siblings.map((page): MenuAction => ({
      id: page.id,
      label: `${page.icon} ${titleOf(page)}`.trim(),
      href: pageHref(page.id),
      checked: page.id === pageId,
      run: () => {
        onOpenPage(page.id);
      },
    })),
  );

  function follow(event: MouseEvent, page: WikiPage): void {
    if (!followedHere(event)) return;
    event.preventDefault();
    onOpenPage(page.id);
  }
</script>

{#snippet step(page: WikiPage | undefined, which: 'previous' | 'next')}
  {@const Icon = which === 'previous' ? ChevronLeftIcon : ChevronRightIcon}
  {#if page}
    {@const title = titleOf(page)}
    {@const label =
      which === 'previous' ? m.wiki_page_previous({ title }) : m.wiki_page_next({ title })}
    <a
      href={pageHref(page.id)}
      class="step"
      aria-label={label}
      title={label}
      data-testid="page-{which}"
      onclick={(event: MouseEvent) => {
        follow(event, page);
      }}
    >
      <Icon />
    </a>
  {:else}
    <span class="step none" aria-hidden="true"><Icon /></span>
  {/if}
{/snippet}

{#if !wiki.pagesReady}
  <div class="neighbors" aria-hidden="true"></div>
{:else if above.length > 0 || siblings.length > 1}
  <nav
    class="neighbors"
    aria-label={m.wiki_neighbors()}
    data-testid="page-neighbors"
    data-print-hide
  >
    <ol class="above">
      {#if (place?.above.length ?? 0) > above.length}<li aria-hidden="true">… /</li>{/if}
      {#each above as page (page.id)}
        <li>
          <a
            href={pageHref(page.id)}
            data-testid="page-above"
            onclick={(event: MouseEvent) => {
              follow(event, page);
            }}
          >
            {titleOf(page)}
          </a>
          <span aria-hidden="true">/</span>
        </li>
      {/each}
    </ol>
    {#if siblings.length > 1}
      <div class="beside">
        {@render step(siblings[at - 1], 'previous')}
        <ActionMenu title={m.wiki_siblings()} actions={choices}>
          {#snippet trigger(props: Record<string, unknown>)}
            <Button
              {...props}
              variant="ghost"
              size="sm"
              class="text-muted-foreground"
              data-testid="page-siblings"
              aria-label={m.wiki_siblings_at({ position: at + 1, count: siblings.length })}
            >
              {at + 1} / {siblings.length}
              <ChevronDownIcon aria-hidden="true" />
            </Button>
          {/snippet}
        </ActionMenu>
        {@render step(siblings[at + 1], 'next')}
      </div>
    {/if}
  </nav>
{/if}

<style>
  /* Its own rules, not the utilities': the boot's style sheet stays as it is. */
  .neighbors {
    display: flex;
    min-width: 0;
    min-height: 1.75rem;
    align-items: center;
    gap: 0.5rem;
    margin-block-end: -0.5rem;
    font-size: 0.8125rem;
    color: var(--muted-foreground);
  }
  .above {
    display: flex;
    min-width: 0;
    flex: 1 1 auto;
    align-items: center;
    gap: 0.375rem;
    margin: 0;
    padding: 0;
    list-style: none;
  }
  .above li {
    display: flex;
    min-width: 0;
    align-items: center;
    gap: 0.375rem;
  }
  .above a {
    display: block;
    min-width: 0;
    overflow: hidden;
    line-height: 1.75rem;
    white-space: nowrap;
    text-overflow: ellipsis;
  }
  .above a:hover,
  .step:hover {
    color: var(--foreground);
  }
  .above a:hover {
    text-decoration: underline;
    text-underline-offset: 2px;
  }
  .beside {
    display: flex;
    flex: none;
    align-items: center;
  }
  .step {
    display: grid;
    width: 1.75rem;
    height: 1.75rem;
    place-items: center;
    border-radius: var(--radius-md);
  }
  a.step:hover {
    background: var(--muted);
  }
  .step.none {
    opacity: 0.4;
  }
  .step :global(svg) {
    width: 1rem;
    height: 1rem;
  }
  .above a:focus-visible,
  .step:focus-visible {
    border-radius: var(--radius-sm);
    outline: 2px solid var(--ring);
    outline-offset: 1px;
  }
  /* A finger's room, for a finger and for the reader who chose it. */
  :global([data-density='comfortable']) .neighbors {
    min-height: 2.75rem;
  }
  :global([data-density='comfortable']) .above a {
    line-height: 2.75rem;
  }
  :global([data-density='comfortable']) .step {
    width: 2.75rem;
    height: 2.75rem;
  }
  @media (pointer: coarse) {
    .neighbors {
      min-height: 2.75rem;
    }
    .above a {
      min-width: 2.75rem;
      line-height: 2.75rem;
    }
    .step {
      width: 2.75rem;
      height: 2.75rem;
    }
    .beside :global(button) {
      min-height: 2.75rem;
      min-width: 2.75rem;
    }
  }
</style>
