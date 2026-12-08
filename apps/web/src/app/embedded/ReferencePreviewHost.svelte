<!--
  The previews of the references in the bodies on screen (reference-preview.ts
  opens and closes them): what a reference names, read for the reader as a
  transclusion of it is (`Transcluded`), drawn by ReferencePreviewPopover.svelte,
  fetched when the first one opens. What the reader may not see (a reference
  that names nothing, one in the trash, of a container not theirs, a diary's
  entry, a view) opens none, and says nothing of why. What was read is kept a
  little while, so that going over a reference again shows it at once.
  Set while the workspace's pane is shown.
-->
<script lang="ts" module>
  import { LazyChunk } from '$lib/chunk-reload.svelte.ts';

  const popoverChunk = new LazyChunk(
    () => import('$lib/components/reference-preview/ReferencePreviewPopover.svelte'),
  );
</script>

<script lang="ts">
  import { onMount } from 'svelte';

  import { watchPreviewIntent } from '$lib/editor/reference-preview.ts';
  import { headingsOf, previewText, type BodyHeading } from '$lib/editor/transclusion-parts.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { LinkedBlock } from '$lib/state/references.ts';
  import { Transcluded } from '$lib/state/transcluded.svelte.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';

  let { workspace }: { workspace: Workspace } = $props();

  /** How long what was read of a reference is shown again without reading it, in milliseconds. */
  const KEPT_MS = 30_000;
  const POPOVER_ID = 'reference-preview';

  interface Read {
    title: string;
    icon: string;
    path: string[];
    headings: BodyHeading[];
    text: string;
  }

  let shown = $state.raw<(Read & { rect: DOMRect }) | undefined>(undefined);
  /** The reading asked last: an answer to another is dropped. */
  let asking: Transcluded | undefined;
  // eslint-disable-next-line svelte/prefer-svelte-reactivity -- a cache of answers, never drawn
  const kept = new Map<string, { read: Read; at: number }>();
  let described: HTMLElement | undefined;

  function kindOf(block: LinkedBlock): string {
    if (block.kind === 'page') return m.editor_reference_page();
    if (block.kind === 'unit') return m.editor_reference_unit();
    return m.editor_preview_card();
  }

  async function readOf(id: string): Promise<Read | undefined> {
    const hit = kept.get(id);
    if (hit && Date.now() - hit.at < KEPT_MS) return hit.read;
    const reading = new Transcluded(workspace, id);
    asking?.stop();
    asking = reading;
    await reading.read();
    reading.stop();
    if (asking !== reading) return undefined;
    const state = reading.state;
    if (state.status !== 'shown') return undefined;
    const where = workspace.containers.find((each) => each.id === state.block.containerId);
    const read: Read = {
      title: state.block.title || m.editor_reference_untitled(),
      icon: state.block.icon,
      path: [where?.title ?? '', kindOf(state.block)].filter((part) => part !== ''),
      headings: headingsOf(state.body),
      text: previewText(state.body),
    };
    kept.set(id, { read, at: Date.now() });
    return read;
  }

  async function show(anchor: HTMLElement, id: string): Promise<void> {
    popoverChunk.load();
    const read = await readOf(id);
    if (!read || !anchor.isConnected) return;
    hide();
    shown = { ...read, rect: anchor.getBoundingClientRect() };
    // The reference is what it describes, for whoever reads the screen aloud.
    const link = anchor.querySelector('a') ?? anchor;
    link.setAttribute('aria-describedby', POPOVER_ID);
    described = link;
  }

  function hide(): void {
    asking?.stop();
    asking = undefined;
    shown = undefined;
    described?.removeAttribute('aria-describedby');
    described = undefined;
  }

  onMount(() =>
    watchPreviewIntent(document.body, {
      show: (anchor, id) => void show(anchor, id),
      hide,
    }),
  );
</script>

{#if shown && popoverChunk.value}
  {@const Popover = popoverChunk.value}
  <Popover {...shown} id={POPOVER_ID} />
{/if}
