<!-- What a search of the library found: the paper, the page, and the words around what was sought. -->
<script lang="ts">
  import type { PaperSearchHit } from '$lib/state/library-types.ts';

  import { pieceLabel, searchHitKey, sliceHighlightedSnippet } from './snippet.ts';

  interface Props {
    hits: readonly PaperSearchHit[];
    onOpen: (hit: PaperSearchHit, row: EventTarget | null) => void;
  }

  let { hits, onOpen }: Props = $props();
</script>

<ul class="flex flex-col gap-2" data-testid="library-search-hits">
  {#each hits as hit, idx (searchHitKey(hit, idx))}
    <li>
      <button
        type="button"
        data-testid="library-search-hit"
        class="flex w-full flex-col gap-1 rounded-lg border bg-card p-3 text-left transition-colors hover:bg-muted roomy:min-h-touch"
        onclick={(event: MouseEvent) => {
          onOpen(hit, event.currentTarget);
        }}
      >
        <div class="flex items-center justify-between gap-2">
          <span class="truncate text-sm font-medium text-foreground">{hit.title}</span>
          {#if hit.pageNumber}
            <span
              class="shrink-0 rounded bg-muted px-1.5 py-0.5 text-xs text-muted-foreground"
              data-testid="library-hit-page"
            >
              {pieceLabel(hit.pieceKind, hit.pageNumber)}
            </span>
          {/if}
        </div>
        <p class="text-xs text-muted-foreground" data-testid="library-hit-snippet">
          {#each sliceHighlightedSnippet(hit.snippet, hit.highlights) as part (part.id)}
            {#if part.highlighted}
              <mark class="rounded bg-primary/15 px-0.5 text-foreground">
                {part.text}
              </mark>
            {:else}
              {part.text}
            {/if}
          {/each}
        </p>
      </button>
    </li>
  {/each}
</ul>
