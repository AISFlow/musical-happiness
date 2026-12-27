<!--
  One slide, as large as there is room for: a stage of 16 by 9 whose letters
  grow with it, or, on a phone and in a low window, all the room with letters
  of a page. What does not fit is drawn smaller, down to the size of a page's
  letters, and scrolls past that. A finger drawn across turns the slide.
-->
<script lang="ts">
  import BodyView from '$lib/editor/BodyView.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { WikiSlide } from '$lib/logic/wiki-slides.ts';

  import type { SlideDrawing } from './slide-drawing.ts';
  import { swiped } from './swipe.ts';

  interface Props {
    slide: WikiSlide;
    /** Says which slide of how many it is. */
    label: string;
    /** What the mentions, references and embedded blocks of its body are drawn from. */
    drawing: SlideDrawing;
    onTurn: (by: 1 | -1) => void;
  }

  let { slide, label, drawing, onTurn }: Props = $props();

  /** How small what does not fit is drawn at most, beside its full size, and by what steps. */
  const SMALLEST = 0.5;
  const STEP = 0.1;

  /** Draws the slide as large as it fits: again when its room changes, or a formula or image comes. */
  function fitted(element: HTMLElement): () => void {
    let asked: number | undefined;
    const fit = (): void => {
      asked = undefined;
      for (let size = 1; size >= SMALLEST; size -= STEP) {
        element.style.setProperty('--fit', size.toFixed(1));
        if (element.scrollHeight <= element.clientHeight) return;
      }
    };
    fit();
    const watch = new ResizeObserver(() => {
      asked ??= requestAnimationFrame(fit);
    });
    watch.observe(element);
    for (const part of element.children) watch.observe(part);
    return () => {
      watch.disconnect();
      if (asked !== undefined) cancelAnimationFrame(asked);
    };
  }
</script>

<div class="room" {@attach swiped(onTurn)}>
  {#key slide}
    <div
      class={['slide', slide.cover && 'opening']}
      role="group"
      aria-label={label}
      data-testid="wiki-slide"
      {@attach fitted}
    >
      <div class="sheet">
        {#if slide.cover}<h1 class="cover">{slide.cover}</h1>{/if}
        {#if slide.body}
          <BodyView doc={slide.body} zoomImages={false} {...drawing}>
            {#snippet invalid()}<p role="alert">{m.wiki_slides_invalid()}</p>{/snippet}
          </BodyView>
        {/if}
      </div>
    </div>
  {/key}
</div>

<style>
  .room {
    container-type: size;
    display: grid;
    min-width: 0;
    min-height: 0;
    flex: 1 1 0;
    place-items: center;
  }
  .slide {
    --width: min(100cqw, 100cqh * 16 / 9);
    /* A body's letters, headings and code are sized from these: here by the slide's own. */
    --text-xs: 0.75em;
    --text-sm: 0.85em;
    --text-base: 1em;
    --text-lg: 1.2em;
    --text-xl: 1.45em;
    --text-2xl: 1.8em;
    display: flex;
    width: var(--width);
    height: calc(var(--width) * 9 / 16);
    flex-direction: column;
    overflow: hidden auto;
    border: 1px solid var(--border);
    border-radius: var(--radius-lg);
    padding: calc(var(--width) * 0.045) calc(var(--width) * 0.06);
    background: var(--card);
    color: var(--card-foreground);
    font-size: max(1rem, var(--width) * 0.021 * var(--fit, 1));
  }
  .sheet {
    width: 100%;
    flex: none;
  }
  .opening > .sheet {
    margin-block: auto;
  }
  .cover {
    margin-block-end: 0.5em;
    font-size: 2.6em;
    font-weight: 700;
    line-height: 1.2;
    overflow-wrap: anywhere;
  }
  .slide :global(.doc-body img) {
    max-height: 60cqh;
    width: auto;
    margin-inline: auto;
  }
  @container (width < 48rem) or (height < 30rem) {
    .slide {
      --width: 100cqw;
      height: 100%;
      border: 0;
      border-radius: 0;
      padding: 1.25rem;
      font-size: max(1rem, min(1.125rem, 1.0625rem * var(--fit, 1)));
    }
    .cover {
      font-size: 2em;
    }
  }
</style>
