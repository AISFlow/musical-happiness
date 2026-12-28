<!--
  A thin bar over the article that fills as its text is read, from the top of the pane that
  scrolls to the end of the text (`body`), not of the highlights under it on a phone. Not
  shown where the whole text fits. For the eye alone: a screen reader tells the place itself,
  and would sound every step of a progress bar.

  It also takes the reader back to where they were (`resume`), and tells how far they are
  once they stop scrolling (`onRead`).
-->
<script lang="ts">
  import { untrack } from 'svelte';

  import { readingProgress } from './reader-outline.ts';

  interface Props {
    body: HTMLElement | null;
    /** How far the article was read before, 0 to 1. */
    resume?: (() => Promise<number | undefined>) | undefined;
    onRead?: ((progress: number) => void) | undefined;
  }

  let { body, resume, onRead }: Props = $props();

  /** How long the pane stands still before its place is told, in milliseconds. */
  const STILL = 1000;
  /** Read this far, an article is read: opened again, it begins at its top. */
  const READ = 0.98;

  let progress = $state<number | undefined>(undefined);

  function follow(node: HTMLElement): (() => void) | undefined {
    const pane = node.closest<HTMLElement>('.reader-pane');
    const article = node.closest<HTMLElement>('.reader-article');
    const text = body;
    if (!pane || !article || !text) return undefined;
    const endOf = (): number =>
      text.getBoundingClientRect().bottom - pane.getBoundingClientRect().top + pane.scrollTop;
    const measure = (): void => {
      progress = readingProgress(pane.scrollTop, pane.clientHeight, endOf());
    };
    let still: ReturnType<typeof setTimeout> | undefined;
    const tell = (): void => {
      still = undefined;
      if (progress !== undefined) onRead?.(progress);
    };
    const scrolled = (): void => {
      measure();
      clearTimeout(still);
      still = setTimeout(tell, STILL);
    };
    let left = false;
    void untrack(() => resume?.())?.then((at) => {
      // Whoever has begun to read, or came for a highlight, stays where they are.
      if (left || at === undefined || at >= READ || pane.scrollTop > 0) return;
      pane.scrollTop = at * (endOf() - pane.clientHeight);
    });
    // The end of the text moves without a scroll: with its size and typeface, the pane's width,
    // and what stands over it, as the list of headings does when it is unfolded.
    const resized = new ResizeObserver(measure);
    resized.observe(article);
    resized.observe(text);
    resized.observe(pane);
    pane.addEventListener('scroll', scrolled, { passive: true });
    measure();
    return () => {
      left = true;
      resized.disconnect();
      pane.removeEventListener('scroll', scrolled);
      if (still === undefined) return;
      clearTimeout(still);
      tell();
    };
  }
</script>

<div class="read" aria-hidden="true" data-testid="reader-progress" {@attach follow}>
  {#if progress !== undefined}
    <span class="read-part" style:transform="scaleX({progress})"></span>
  {/if}
</div>

<style>
  /* Over the padding of the article, whose content keeps its place under it. */
  .read {
    position: sticky;
    top: 0;
    z-index: 5;
    flex: none;
    height: 3px;
    margin: -0.75rem -1rem calc(0.75rem - 3px);
    pointer-events: none;
  }

  .read-part {
    display: block;
    height: 100%;
    background: var(--primary);
    transform-origin: 0 50%;
  }
</style>
