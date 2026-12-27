<!--
  A page of a wiki shown as slides (SlideShow.svelte), fetched when it is
  first asked for: the app gives it to the page's head (`wiki-slides-chunk.ts`), and
  nothing else imports it.

  The slides are of the body as its room holds it when the talk begins, with
  what was typed a moment ago and is not stored yet; without a room, of the
  body as it was read. They are put at the end of the document, out of every
  box of the page that would hold them in, and the focus goes back to what
  opened them.
-->
<script lang="ts">
  import { tick, untrack } from 'svelte';

  import { loadModule } from '$lib/chunk-reload.svelte.ts';
  import type { DocNode } from '$lib/editor/schema.ts';
  import { provideDialogFocus } from '$lib/layout/dialog-focus.svelte.ts';
  import type { PageStore } from '$lib/state/page.svelte.ts';
  import type { WikiPage } from '$lib/state/wiki-types.ts';
  import * as Dialog from '$lib/ui/dialog/index.js';

  import { slideDrawing } from './slide-drawing.ts';
  import SlideShow from './SlideShow.svelte';

  interface Props {
    open: boolean;
    store: PageStore;
    page: WikiPage;
  }

  let { open = $bindable(), store, page }: Props = $props();

  const focus = provideDialogFocus(() => open);
  $effect(() => {
    if (!open) return;
    return () => {
      // Once the page can be reached again.
      void tick().then(() => {
        focus.restore(new Event('close', { cancelable: true }));
      });
    };
  });

  async function bodyNow(): Promise<DocNode | null> {
    // Markdown being written as text goes into the document first; the server is not waited for.
    void store.settleBody();
    const { body, room } = store;
    if (!room?.doc) return body;
    const read = await loadModule(() => import('$lib/editor/room-body.ts'));
    const held = read?.bodyOfDoc(room.doc);
    return held === undefined ? body : held;
  }

  const drawing = $derived(slideDrawing(store));
</script>

{#if open}
  {#await untrack(bodyNow) then body}
    <Dialog.Portal>
      <SlideShow title={page.title} {body} {drawing} onEnd={() => (open = false)} />
    </Dialog.Portal>
  {/await}
{/if}
