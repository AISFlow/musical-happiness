<!--
  The preview of a reference (reference-preview.ts opens and closes it; the
  app's ReferencePreviewHost.svelte reads what it shows): where what it names
  is, its title, the outline of its headings and the beginning of its words.
  It holds nothing to press: it describes the reference it is over, which
  keeps the focus, and goes when the pointer or the focus leaves it.

  It stands below the reference, or above it where there is no room below,
  within the window.
-->
<script lang="ts">
  import type { BodyHeading } from '$lib/editor/transclusion-parts.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';

  interface Props {
    /** Where the reference is on screen. */
    rect: DOMRect;
    title: string;
    icon: string;
    /** Where what is named is: its container, then what it is. */
    path: readonly string[];
    headings: readonly BodyHeading[];
    /** The beginning of its words. */
    text: string;
    id: string;
  }

  let { rect, title, icon, path, headings, text, id }: Props = $props();

  /** How many headings the outline shows. */
  const HEADINGS_SHOWN = 8;
  const WIDTH = 352;
  const GAP = 6;
  const MARGIN = 8;

  let height = $state(0);

  const place = $derived.by(() => {
    const width = Math.min(WIDTH, window.innerWidth - 2 * MARGIN);
    const left = Math.min(Math.max(MARGIN, rect.left), window.innerWidth - width - MARGIN);
    const below = rect.bottom + GAP;
    const above = rect.top - GAP - height;
    const top = below + height > window.innerHeight - MARGIN && above > MARGIN ? above : below;
    return { left, top, width };
  });
</script>

<div
  class="preview"
  role="tooltip"
  {id}
  data-testid="reference-preview"
  style:left="{place.left}px"
  style:top="{place.top}px"
  style:width="{place.width}px"
  bind:clientHeight={height}
>
  <p class="path">{path.join(' › ')}</p>
  <p class="title">
    {#if icon}<span aria-hidden="true">{icon}</span>{/if}
    {title}
  </p>
  {#if headings.length > 0}
    <ol class="outline" aria-label={m.editor_preview_outline()}>
      {#each headings.slice(0, HEADINGS_SHOWN) as heading, index (index)}
        <li style:padding-inline-start="{(Math.min(heading.level, 3) - 1) * 0.75}rem">
          {heading.text}
        </li>
      {/each}
    </ol>
  {/if}
  <p class={['text', text === '' && 'empty']}>{text || m.editor_transclusion_empty()}</p>
</div>

<style>
  .preview {
    position: fixed;
    z-index: 60;
    max-height: min(24rem, calc(100dvh - 1rem));
    overflow: hidden;
    border: 1px solid var(--border);
    border-radius: var(--radius-lg);
    background: var(--popover);
    color: var(--popover-foreground);
    padding: 0.75rem 1rem;
    pointer-events: none;
  }
  .path {
    margin: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: 0.75rem;
    color: var(--muted-foreground);
  }
  .title {
    margin: 0.125rem 0 0.5rem;
    font-weight: 600;
    overflow-wrap: anywhere;
  }
  .outline {
    margin: 0 0 0.5rem;
    padding: 0;
    list-style: none;
    font-size: 0.8125rem;
    color: var(--muted-foreground);
  }
  .outline li {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .text {
    margin: 0;
    display: -webkit-box;
    -webkit-line-clamp: 8;
    line-clamp: 8;
    -webkit-box-orient: vertical;
    overflow: hidden;
    white-space: pre-line;
    font-size: 0.875rem;
    overflow-wrap: anywhere;
  }
  .empty {
    color: var(--muted-foreground);
  }
</style>
