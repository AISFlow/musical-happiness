<!--
  A thin bar over the article that fills as its text is read, from the top of the pane that
  scrolls to the end of the text (`body`), not of the highlights under it on a phone. Not
  shown where the whole text fits. For the eye alone: a screen reader tells the place itself,
  and would sound every step of a progress bar.
-->
<script lang="ts">
  import { readingProgress } from './reader-outline.ts';

  let { body }: { body: HTMLElement | null } = $props();

  let progress = $state<number | undefined>(undefined);

  function follow(node: HTMLElement): (() => void) | undefined {
    const pane = node.closest<HTMLElement>('.reader-pane');
    const article = node.closest<HTMLElement>('.reader-article');
    const text = body;
    if (!pane || !article || !text) return undefined;
    const measure = (): void => {
      const end =
        text.getBoundingClientRect().bottom - pane.getBoundingClientRect().top + pane.scrollTop;
      progress = readingProgress(pane.scrollTop, pane.clientHeight, end);
    };
    // The end of the text moves without a scroll: with its size and typeface, the pane's width,
    // and what stands over it, as the list of headings does when it is unfolded.
    const resized = new ResizeObserver(measure);
    resized.observe(article);
    resized.observe(text);
    resized.observe(pane);
    pane.addEventListener('scroll', measure, { passive: true });
    measure();
    return () => {
      resized.disconnect();
      pane.removeEventListener('scroll', measure);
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
