<!--
  The view of a board that BoardPage shows, by its type: each of the board views
  (`kanban`, `table`, `gallery`, `gantt`, `canvas`, `map`, `calendar`) is loaded on demand
  via `LazyChunk`.
-->
<script lang="ts" module>
  import { LazyChunk } from '$lib/chunk-reload.svelte.ts';

  const kanbanChunk = new LazyChunk(() => import('$lib/features/views/kanban/Kanban.svelte'));
  const tableChunk = new LazyChunk(() => import('$lib/features/views/table/Table.svelte'));
  const galleryChunk = new LazyChunk(() => import('$lib/features/views/gallery/Gallery.svelte'));
  const ganttChunk = new LazyChunk(() => import('$lib/features/views/gantt/Gantt.svelte'));
  const canvasChunk = new LazyChunk(() => import('$lib/features/canvas/CanvasView.svelte'));
  const mapChunk = new LazyChunk(() => import('$lib/features/views/map/BoardMapView.svelte'));
  const calendarChunk = new LazyChunk(() => import('$lib/features/views/calendar/Calendar.svelte'));
</script>

<script lang="ts">
  import type { ViewProps } from '$lib/features/views/props.ts';

  import LazyView from './LazyView.svelte';

  let { board, view, cards, cardHref, onOpenCard }: ViewProps = $props();
</script>

<div class="min-h-0 flex-1">
  {#if view.fields.viewType === 'board'}
    <LazyView chunk={kanbanChunk}>
      {#snippet children(Kanban)}
        <Kanban {board} {view} {cards} {cardHref} {onOpenCard} />
      {/snippet}
    </LazyView>
  {:else if view.fields.viewType === 'table'}
    <LazyView chunk={tableChunk}>
      {#snippet children(Table)}
        <Table {board} {view} {cards} {cardHref} {onOpenCard} />
      {/snippet}
    </LazyView>
  {:else if view.fields.viewType === 'gallery'}
    <LazyView chunk={galleryChunk}>
      {#snippet children(Gallery)}
        <Gallery {board} {view} {cards} {cardHref} {onOpenCard} />
      {/snippet}
    </LazyView>
  {:else if view.fields.viewType === 'gantt'}
    <!-- Another Gantt view starts with today in sight: where it is scrolled to is not this one's. -->
    <LazyView chunk={ganttChunk}>
      {#snippet children(Gantt)}
        {#key view.id}
          <Gantt {board} {view} {cards} {cardHref} {onOpenCard} />
        {/key}
      {/snippet}
    </LazyView>
  {:else if view.fields.viewType === 'canvas'}
    <!-- Another canvas starts where it was last looked at; what this one moved is flushed first. -->
    <LazyView chunk={canvasChunk}>
      {#snippet children(Canvas)}
        {#key view.id}
          <Canvas {board} {view} {cards} {onOpenCard} />
        {/key}
      {/snippet}
    </LazyView>
  {:else if view.fields.viewType === 'map'}
    <LazyView chunk={mapChunk}>
      {#snippet children(BoardMapView)}
        {#key view.id}
          <BoardMapView {board} {view} {cards} {cardHref} {onOpenCard} />
        {/key}
      {/snippet}
    </LazyView>
  {:else}
    <!-- Another calendar view starts at today: its month and day are not this one's. -->
    <LazyView chunk={calendarChunk}>
      {#snippet children(Calendar)}
        {#key view.id}
          <Calendar {board} {view} {cards} {cardHref} {onOpenCard} />
        {/key}
      {/snippet}
    </LazyView>
  {/if}
</div>
