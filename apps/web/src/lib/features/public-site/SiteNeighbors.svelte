<!--
  The steps at the foot of a page of a published site: to the page read before it and to
  the one after, each a card with that page's title, and by the keys `[` and `]`. The keys
  go on working while the next page is read, when the cards are not drawn: under a page
  that is still coming they would move from under the pointer.
-->
<script lang="ts">
  import ArrowLeftIcon from '@lucide/svelte/icons/arrow-left';
  import ArrowRightIcon from '@lucide/svelte/icons/arrow-right';

  import { followedHere } from '$lib/components/menu/actions.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { inField, isComposing } from '$lib/keys.ts';
  import type { SiteStep } from '$lib/logic/public-site-nav.ts';

  import type { SiteEntry } from './site-view.svelte.ts';

  interface Props {
    steps: Partial<Record<SiteStep, SiteEntry>>;
    /** Whether the page they are at the foot of is there. */
    drawn: boolean;
    hrefOf: (id: string) => string;
    onstep: (id: string) => void;
  }

  let { steps, drawn, hrefOf, onstep }: Props = $props();

  /** The key of each step; Alt and an arrow, which other sites take, are the browser's own. */
  const STEP_KEYS: Readonly<Record<SiteStep, string>> = { previous: '[', next: ']' };

  /** The step a key press asks for: a bracket alone, pressed once, and not while typing. */
  function stepOf(event: KeyboardEvent): SiteStep | undefined {
    if (event.defaultPrevented || event.repeat || isComposing(event)) return undefined;
    if (event.ctrlKey || event.metaKey || event.altKey || inField(event.target)) return undefined;
    if (event.key === STEP_KEYS.previous) return 'previous';
    return event.key === STEP_KEYS.next ? 'next' : undefined;
  }

  /**
   * Whether something open over the page has the reader's keys: a dialog, the browser's own
   * too (an image shown larger), or a phone's contents.
   */
  function covered(): boolean {
    return (
      document.querySelector('[role="dialog"], [role="alertdialog"], dialog[open]') !== null ||
      document.querySelector('main')?.inert === true
    );
  }

  function onKeydown(event: KeyboardEvent): void {
    const step = stepOf(event);
    const entry = step && steps[step];
    if (!entry || covered()) return;
    event.preventDefault();
    onstep(entry.id);
  }
</script>

<svelte:window onkeydown={onKeydown} />

{#snippet card(which: SiteStep, entry: SiteEntry)}
  <a
    class={['step', which]}
    href={hrefOf(entry.id)}
    rel={which === 'previous' ? 'prev' : 'next'}
    aria-keyshortcuts={STEP_KEYS[which]}
    data-testid="site-{which}"
    onclick={(event: MouseEvent) => {
      if (!followedHere(event)) return;
      event.preventDefault();
      onstep(entry.id);
    }}
  >
    <span class="way">
      {#if which === 'previous'}
        <ArrowLeftIcon class="size-4" aria-hidden="true" />
        {m.public_site_previous()}
      {:else}
        {m.public_site_next()}
        <ArrowRightIcon class="size-4" aria-hidden="true" />
      {/if}
      <kbd aria-hidden="true">{STEP_KEYS[which]}</kbd>
    </span>
    <span class="title">
      {#if entry.icon}<span aria-hidden="true">{entry.icon}</span>{/if}
      {entry.title || m.site_untitled()}
    </span>
  </a>
{/snippet}

{#if drawn && (steps.previous ?? steps.next)}
  <nav
    class="neighbors"
    aria-label={m.public_site_neighbors()}
    data-testid="site-neighbors"
    data-print-hide
  >
    {#if steps.previous}{@render card('previous', steps.previous)}{/if}
    {#if steps.next}{@render card('next', steps.next)}{/if}
  </nav>
{/if}

<style>
  .neighbors {
    display: grid;
    gap: 0.75rem;
    margin-block-start: 3rem;
    padding-block-start: 1.5rem;
    border-block-start: 1px solid var(--border);
  }
  .step {
    display: grid;
    align-content: start;
    gap: 0.25rem;
    min-inline-size: 0;
    min-block-size: 44px;
    padding: 0.75rem 1rem;
    border: 1px solid var(--border);
    border-radius: 12px;
    text-decoration: none;
  }
  .step:hover {
    border-color: var(--muted-foreground);
  }
  .step:focus-visible {
    outline: 2px solid var(--ring);
    outline-offset: 2px;
  }
  .way {
    display: flex;
    align-items: center;
    gap: 0.375rem;
    color: var(--muted-foreground);
    font-size: 0.8125rem;
  }
  .title {
    font-weight: 500;
  }
  .next {
    justify-items: end;
    text-align: end;
  }
  kbd {
    display: none;
    padding: 0 0.25rem;
    border: 1px solid var(--border);
    border-radius: 3px;
    font-size: 0.75rem;
  }
  @media (min-width: 640px) {
    .neighbors {
      grid-template-columns: repeat(2, minmax(0, 1fr));
    }
    .next {
      grid-column: 2;
    }
  }
  /* The keys are shown where there is a keyboard to press them on. */
  @media (hover: hover) and (pointer: fine) {
    kbd {
      display: inline;
    }
  }
</style>
