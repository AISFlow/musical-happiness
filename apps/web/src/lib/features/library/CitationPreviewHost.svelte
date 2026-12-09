<!--
  The previews of the inline citations (`[@key]`) of the bodies on screen,
  fetched the first time the reader means one (editor/citation-intent.ts):
  a pointer that rests on a citation, or the caret in one, opens the preview
  (CitationPreviewPopover.svelte) of what its keys name for the reader
  (`resolveCitekeys`, which names no paper the reader does not see). The
  pointer may go onto the preview to open a paper in the library; leaving
  both, Escape, a press elsewhere and a scroll close it. Escape closes the
  preview alone: it is taken before the card or the page under it hears it
  (the dialog's own listener is on the document too, and older). What was read
  is kept a little while for the workspace it was read in.
-->
<script lang="ts">
  import { onMount, untrack } from 'svelte';

  import { citationAt, type CitationGroup } from '$lib/editor/citations.ts';
  import {
    caretText,
    textAtPoint,
    type PointAt,
    type TextPoint,
  } from '$lib/editor/citation-intent.ts';
  import { INTENT_MS } from '$lib/editor/reference-preview.ts';
  import type { LibraryApi, LibraryItemView } from '$lib/state/library-types.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';

  import CitationPreviewPopover, { type CitedKey } from './CitationPreviewPopover.svelte';
  import { requestPaper } from './requested.ts';

  interface Props {
    workspace: Workspace;
    loadApi: () => Promise<LibraryApi>;
    /** Where the pointer rested when the reader first meant a citation; none for the caret. */
    initial?: PointAt | undefined;
    /** Opens the library of the workspace, which opens the paper asked for. */
    onOpenLibrary: () => void;
  }

  let { workspace, loadApi, initial, onOpenLibrary }: Props = $props();

  const POPOVER_ID = 'citation-preview';
  /** How long what was read is shown again without reading it, in milliseconds. */
  const KEPT_MS = 30_000;
  /** How long the pointer may be off both the citation and the preview before it closes. */
  const GRACE_MS = 200;

  interface Shown {
    readonly rect: DOMRect;
    readonly from: 'pointer' | 'caret';
    readonly text: Text;
    readonly group: CitationGroup;
    readonly status: 'loading' | 'ready' | 'failed';
    readonly cited: readonly CitedKey[];
  }

  let shown = $state.raw<Shown | undefined>(undefined);
  /** Each show and hide takes a turn: an answer of an earlier turn is dropped. */
  let turn = 0;
  let asking: AbortController | undefined;
  let waiting: ReturnType<typeof setTimeout> | undefined;
  let leaving: ReturnType<typeof setTimeout> | undefined;
  let overPopover = false;
  // eslint-disable-next-line svelte/prefer-svelte-reactivity -- a cache of answers, never drawn
  const kept = new Map<string, { items: (LibraryItemView | null)[]; at: number }>();

  /** The preview shown now: what a wait may have changed. */
  const current = (): Shown | undefined => shown;

  const workspaceId = (): string | undefined =>
    workspace.entered === 'ready' ? workspace.info?.id : undefined;

  /** The citation group at `point`, and where it is on screen. */
  function groupAt(point: TextPoint): { group: CitationGroup; range: Range } | undefined {
    const text = point.node.data;
    const group = citationAt(text, point.offset) ?? citationAt(text, point.offset - 1);
    if (!group) return undefined;
    const range = point.node.ownerDocument.createRange();
    range.setStart(point.node, group.start);
    range.setEnd(point.node, group.end);
    return { group, range };
  }

  function within(box: DOMRect, at: PointAt): boolean {
    return at.x >= box.left && at.x <= box.right && at.y >= box.top && at.y <= box.bottom;
  }

  function contains(range: Range, at: PointAt): boolean {
    return Array.from(range.getClientRects()).some((box) => within(box, at));
  }

  function hide(): void {
    turn += 1;
    asking?.abort();
    asking = undefined;
    clearTimeout(leaving);
    overPopover = false;
    shown = undefined;
  }

  async function show(point: TextPoint, from: Shown['from'], at?: PointAt): Promise<void> {
    const found = groupAt(point);
    if (!found || (at && !contains(found.range, at))) {
      if (shown?.from === from) hide();
      return;
    }
    const { group, range } = found;
    if (shown?.text === point.node && shown.group.start === group.start) return;
    const space = workspaceId();
    if (!space) return;
    hide();
    const mine = turn;
    const keys = group.items.map((item) => item.key);
    const cacheKey = `${space}/${keys.join(',').toLowerCase()}`;
    const citedOf = (items: (LibraryItemView | null)[]): CitedKey[] =>
      group.items.map((item, index) => ({ ...item, item: items[index] ?? null }));
    const hit = kept.get(cacheKey);
    const fresh = hit && Date.now() - hit.at < KEPT_MS;
    shown = {
      rect: range.getBoundingClientRect(),
      from,
      text: point.node,
      group,
      status: fresh ? 'ready' : 'loading',
      cited: fresh ? citedOf(hit.items) : citedOf([]),
    };
    if (fresh) return;
    const stop = new AbortController();
    asking = stop;
    try {
      const api = await loadApi();
      const answer = await api.resolveCitekeys(space, keys, stop.signal);
      const now = current();
      if (mine !== turn || stop.signal.aborted || workspaceId() !== space || !now) return;
      const byFold = new Map(answer.citations.map((each) => [each.key.toLowerCase(), each.item]));
      const items = keys.map((key) => byFold.get(key.toLowerCase()) ?? null);
      kept.set(cacheKey, { items, at: Date.now() });
      shown = { ...now, cited: citedOf(items), status: 'ready' };
    } catch {
      const now = current();
      if (mine === turn && !stop.signal.aborted && now) shown = { ...now, status: 'failed' };
    }
  }

  function rested(at: PointAt): void {
    const point = textAtPoint(document, at);
    if (point) {
      void show(point, 'pointer', at);
    } else if (shown?.from === 'pointer' && !overPopover) {
      hide();
    }
  }

  function moved(event: PointerEvent): void {
    if (event.pointerType === 'touch' || overPopover) return;
    const at = { x: event.clientX, y: event.clientY };
    // Back on the citation from its preview: it stays.
    if (shown && within(shown.rect, at)) clearTimeout(leaving);
    clearTimeout(waiting);
    waiting = setTimeout(() => {
      rested(at);
    }, INTENT_MS);
  }

  function selected(): void {
    clearTimeout(waiting);
    waiting = setTimeout(() => {
      const point = caretText(document);
      if (point) void show(point, 'caret');
      else if (shown?.from === 'caret') hide();
    }, INTENT_MS);
  }

  function pressed(event: PointerEvent): void {
    if (event.target instanceof Element && event.target.closest(`#${POPOVER_ID}`)) return;
    hide();
  }

  function keyed(event: KeyboardEvent): void {
    if (event.key !== 'Escape' || !shown) return;
    event.preventDefault();
    event.stopPropagation();
    hide();
  }

  function scrolled(event: Event): void {
    if (event.target instanceof Element && event.target.closest(`#${POPOVER_ID}`)) return;
    if (shown) hide();
  }

  function open(item: LibraryItemView): void {
    const space = workspaceId();
    if (!space) return;
    requestPaper(space, {
      ownerId: item.ownerId,
      libraryId: item.libraryId,
      itemKey: item.itemKey,
    });
    hide();
    onOpenLibrary();
  }

  // What was read is of the workspace it was read in: another one, or none, forgets it.
  $effect(() => {
    void workspaceId();
    untrack(() => {
      kept.clear();
      hide();
    });
  });

  onMount(() => {
    // The point or the caret that woke the previews is read at once.
    if (initial) rested(initial);
    else selected();
    return () => {
      clearTimeout(waiting);
      kept.clear();
      hide();
    };
  });
</script>

<svelte:document
  onpointermove={moved}
  onselectionchange={selected}
  onpointerdowncapture={pressed}
  onkeydowncapture={keyed}
  onscrollcapture={scrolled}
/>

{#if shown}
  <CitationPreviewPopover
    id={POPOVER_ID}
    rect={shown.rect}
    status={shown.status}
    cited={shown.cited}
    onOpen={open}
    onEnter={() => {
      overPopover = true;
      clearTimeout(leaving);
      clearTimeout(waiting);
    }}
    onLeave={() => {
      overPopover = false;
      clearTimeout(leaving);
      leaving = setTimeout(() => {
        if (shown?.from === 'pointer' && !overPopover) hide();
      }, GRACE_MS);
    }}
  />
{/if}
