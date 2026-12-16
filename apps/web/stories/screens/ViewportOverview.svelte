<!--
  Side-by-side 6-viewport gallery framing the selected FVOCI screen story at
  each exact native resolution (`390×844` through `1920×1080`) using CSS scale
  transforms inside tight labeled preview boxes.
-->
<script lang="ts">
  import { readStoryGlobals } from '../../.storybook/story-globals.ts';
  import { STORY_VIEWPORTS, type StoryViewport } from './viewports.ts';

  interface Props {
    storyId: string;
  }

  let { storyId }: Props = $props();

  const globals = readStoryGlobals();

  let containerWidth = $state(1280);

  const currentFrameStoryId =
    typeof location === 'undefined' ? null : new URLSearchParams(location.search).get('id');

  const trimmedStoryId = $derived(storyId.trim());
  const blockedRecursion = $derived(
    trimmedStoryId === '' ||
      trimmedStoryId.startsWith('screens-00-overview') ||
      (currentFrameStoryId !== null && trimmedStoryId === currentFrameStoryId),
  );

  const globalsParam = $derived(
    `locale:${globals.locale};theme:${globals.theme};density:${globals.density};textSize:${globals.textSize}`,
  );

  function frameUrl(targetId: string): string {
    return `iframe.html?id=${encodeURIComponent(targetId)}&viewMode=story&globals=${globalsParam}`;
  }

  function scaleFor(viewport: StoryViewport, availableWidth: number): number {
    // Keep narrow containers (such as 390px smoke checks) overflow-free while
    // presenting a spacious multi-column gallery on desktop screens.
    const maxCardWidth = Math.max(240, Math.min(540, availableWidth - 48));
    const maxCardHeight = 360;
    const widthScale = maxCardWidth / viewport.width;
    const heightScale = maxCardHeight / viewport.height;
    return Math.min(0.65, widthScale, heightScale);
  }

  function observeWidth(element: HTMLElement): () => void {
    const sync = (): void => {
      if (element.clientWidth > 0) containerWidth = element.clientWidth;
    };
    sync();
    const observer = new ResizeObserver(sync);
    observer.observe(element);
    return () => {
      observer.disconnect();
    };
  }
</script>

<div
  {@attach observeWidth}
  class="min-h-dvh w-full bg-background p-4 text-foreground sm:p-6"
  data-testid="viewport-overview"
>
  <header class="mb-5 flex flex-wrap items-baseline justify-between gap-2 border-b pb-3">
    <div class="min-w-0">
      <h1 class="text-lg font-semibold tracking-tight">FVOCI 6-Viewport Overview</h1>
      <p class="text-xs text-muted-foreground">
        Story: <code class="rounded bg-muted px-1.5 py-0.5">{trimmedStoryId || 'none'}</code> ·
        {globals.locale} · {globals.theme} · {globals.density} · {globals.textSize}%
      </p>
    </div>
    <p class="text-xs text-muted-foreground">
      {STORY_VIEWPORTS.length} viewports · same-origin scaled frames
    </p>
  </header>

  {#if blockedRecursion}
    <div
      class="rounded-lg border border-dashed p-6 text-center text-sm text-muted-foreground"
      data-testid="overview-recursion-guard"
    >
      Select a non-overview screen story to preview across all 6 FVOCI viewports.
    </div>
  {:else}
    <div class="flex flex-wrap items-start gap-5">
      {#each STORY_VIEWPORTS as viewport (viewport.id)}
        {@const scale = scaleFor(viewport, containerWidth)}
        {@const boxWidth = Math.max(1, Math.round(viewport.width * scale))}
        {@const boxHeight = Math.max(1, Math.round(viewport.height * scale))}
        <figure
          class="flex max-w-full flex-col gap-2 rounded-lg border bg-card p-3 shadow-xs"
          data-testid="overview-card-{viewport.id}"
        >
          <figcaption
            class="flex flex-wrap items-baseline justify-between gap-x-3 gap-y-0.5 text-xs"
          >
            <span class="font-semibold tabular-nums">
              {viewport.width}×{viewport.height}
            </span>
            <span class="text-muted-foreground">{viewport.boundary}</span>
          </figcaption>
          <div
            class="relative overflow-hidden rounded-md border bg-background"
            style:width="{boxWidth}px"
            style:height="{boxHeight}px"
          >
            <iframe
              src={frameUrl(trimmedStoryId)}
              title="{viewport.name} — {trimmedStoryId}"
              data-overview-viewport={viewport.id}
              data-testid="overview-frame-{viewport.id}"
              width={viewport.width}
              height={viewport.height}
              class="block border-0"
              style:width="{viewport.width}px"
              style:height="{viewport.height}px"
              style:transform="scale({scale})"
              style:transform-origin="top left"
            ></iframe>
          </div>
        </figure>
      {/each}
    </div>
  {/if}
</div>
