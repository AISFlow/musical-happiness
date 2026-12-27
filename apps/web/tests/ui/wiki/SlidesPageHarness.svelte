<!-- A page's head as a wiki's screen draws it: given what shows slides, with the page's menu in it. -->
<script lang="ts">
  import { wikiSlidesChunk } from '../../../src/app/wiki-slides-chunk.ts';
  import { provideSlidesChunk } from '$lib/features/wiki/dialog-chunks.ts';
  import PageMenu from '$lib/features/wiki/PageMenu.svelte';
  import PageView from '$lib/features/wiki/PageView.svelte';
  import type { PageStore } from '$lib/state/page.svelte.ts';
  import type { WikiPage } from '$lib/state/wiki-types.ts';
  import type { WikiStore } from '$lib/state/wiki.svelte.ts';

  interface Props {
    wiki: WikiStore;
    store: PageStore;
    page: WikiPage;
  }

  let { wiki, store, page }: Props = $props();

  provideSlidesChunk(wikiSlidesChunk);
</script>

<PageView {wiki} {store} {page}>
  {#snippet actions()}
    <PageMenu workspace={wiki.workspace} {page} href="/page" onVersions={() => undefined} />
  {/snippet}
  {#snippet body()}<p>The page</p>{/snippet}
</PageView>
