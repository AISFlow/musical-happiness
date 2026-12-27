<!--
  Every slide at a glance, over the one shown, to go to any of them: each by
  its number, its name and how it begins. The arrows go from one to the next,
  and by rows; Enter shows it. At its end the focus is back where it was.
-->
<script lang="ts">
  import XIcon from '@lucide/svelte/icons/x';
  import { tick } from 'svelte';

  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import { focusAdrift, focusRevealed } from '$lib/focus.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { WikiSlide } from '$lib/logic/wiki-slides.ts';

  interface Props {
    slides: readonly WikiSlide[];
    /** The slide shown. */
    at: number;
    onChoose: (at: number) => void;
    onClose: () => void;
  }

  let { slides, at, onChoose, onClose }: Props = $props();

  let grid: HTMLElement | undefined;

  /**
   * The focus on the slide shown, and back at the end; to the talk itself where what had it is
   * gone, as a link of a slide is once another slide is chosen.
   */
  function opened(element: HTMLElement): () => void {
    grid = element;
    const before = document.activeElement;
    const show = element.closest<HTMLElement>('[data-testid="wiki-slides"]');
    element.querySelector<HTMLElement>('[aria-current="true"]')?.focus();
    return () => {
      void tick().then(() => {
        if (before instanceof HTMLElement) focusRevealed(before, { preventScroll: true });
        if (focusAdrift(show)) focusRevealed(show, { preventScroll: true });
      });
    };
  }

  function onkeydown(event: KeyboardEvent): void {
    if (!grid || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
    const stops = [...grid.querySelectorAll<HTMLElement>('button')];
    const from = stops.findIndex((stop) => stop === event.target);
    if (from < 0) return;
    const row = getComputedStyle(grid).gridTemplateColumns.split(' ').length;
    const to = {
      ArrowRight: from + 1,
      ArrowLeft: from - 1,
      ArrowDown: from + row,
      ArrowUp: from - row,
      Home: 0,
      End: stops.length - 1,
    }[event.key];
    if (to === undefined) return;
    event.preventDefault();
    stops[to]?.focus();
  }
</script>

<div
  class="over"
  role="dialog"
  aria-modal="true"
  aria-label={m.wiki_slides_grid()}
  tabindex="-1"
  data-testid="wiki-slides-grid"
  {onkeydown}
>
  <header>
    <h2>{m.wiki_slides_grid()}</h2>
    <IconButton label={m.wiki_slides_grid_close()} onclick={onClose}><XIcon /></IconButton>
  </header>
  <ol {@attach opened}>
    <!-- A slide has no name of its own: its place is what it is told by. -->
    {#each slides.entries() as [index, { name, excerpt }] (index)}
      <li>
        <button
          type="button"
          aria-current={index === at ? 'true' : undefined}
          onclick={() => {
            onChoose(index);
          }}
        >
          <span class="number">{index + 1}</span>
          <span class="name">{name || m.wiki_slides_untitled({ number: index + 1 })}</span>
          {#if excerpt !== name}<span class="excerpt">{excerpt}</span>{/if}
        </button>
      </li>
    {/each}
  </ol>
</div>

<style>
  .over {
    position: absolute;
    inset: 0;
    display: flex;
    flex-direction: column;
    background: var(--background);
    outline: none;
  }
  header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 0.75rem 1rem;
  }
  h2 {
    font-weight: 600;
  }
  ol {
    display: grid;
    min-height: 0;
    grid-template-columns: repeat(auto-fill, minmax(min(100%, 9.5rem), 1fr));
    align-content: start;
    gap: 0.75rem;
    overflow-y: auto;
    padding: 0.25rem 1rem calc(1rem + var(--safe-bottom));
  }
  button {
    display: flex;
    width: 100%;
    aspect-ratio: 16 / 9;
    flex-direction: column;
    gap: 0.25rem;
    overflow: hidden;
    border: 1px solid var(--border);
    border-radius: var(--radius-md);
    padding: 0.5rem 0.625rem;
    background: var(--card);
    text-align: start;
  }
  button:hover {
    background: var(--muted);
  }
  button:focus-visible,
  button[aria-current] {
    outline: 2px solid var(--ring);
    outline-offset: 1px;
  }
  .number,
  .excerpt {
    font-size: 0.75rem;
    color: var(--muted-foreground);
  }
  .name {
    display: -webkit-box;
    overflow: hidden;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    font-size: 0.875rem;
    font-weight: 600;
    line-height: 1.3;
    overflow-wrap: anywhere;
  }
  .excerpt {
    min-height: 0;
    flex: 1 1 0;
    overflow: hidden;
    overflow-wrap: anywhere;
  }
  @media (width >= 64rem) {
    ol {
      grid-template-columns: repeat(auto-fill, minmax(15rem, 1fr));
    }
  }
</style>
