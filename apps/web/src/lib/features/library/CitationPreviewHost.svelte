<!--
  The previews of the inline citations (`[@key]`) of the bodies on screen,
  fetched the first time the reader means one (app/CitationPreviews.svelte):
  a pointer that rests on a citation, the caret in one, or Enter, Space or
  ArrowDown on one drawn as a button where the body is only read, or a click on it
  (editor/citation-keys.ts), opens the preview (CitationPreviewPopover.svelte)
  of what its keys name for the reader (`resolveCitekeys`, which names no paper
  the reader does not see). The keyboard moves into it from the button, or by
  Alt+ArrowDown from the caret, and Escape gives the focus back where it was.
  The pointer may go onto the preview to open a paper in the library; leaving
  both, Escape, a press elsewhere, a scroll, a resize and the focus leaving it
  close it. Escape closes the preview alone: it is taken before the card or the
  page under it hears it. The preview is drawn in the dialog its citation is
  in, if any, so that the dialog's hold on the focus keeps it. What was read is
  kept a little while for the workspace it was read in.
-->
<script lang="ts">
  import { onMount, tick, untrack } from 'svelte';

  import { CITATION_ATTRIBUTE, citationAt, type CitationGroup } from '$lib/editor/citations.ts';
  import {
    caretText,
    clickedCitation,
    INTENT_MS,
    openedCitation,
    textAtPoint,
    type PointAt,
    type TextPoint,
  } from '$lib/editor/citation-intent.ts';
  import type { CitekeyResolution, LibraryApi, LibraryItemView } from '$lib/state/library-types.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';

  import CitationPreviewPopover, { type CitedKey } from './CitationPreviewPopover.svelte';
  import { requestPaper } from './requested.ts';

  interface Props {
    workspace: Workspace;
    loadApi: () => Promise<LibraryApi>;
    /** Where the pointer rested when the reader first meant a citation; none for the caret. */
    initial?: PointAt | undefined;
    /** The citation an opening key was pressed on before the previews were fetched. */
    initialCitation?: HTMLElement | undefined;
    /** Opens the library of the workspace, which opens the paper asked for. */
    onOpenLibrary: () => void;
  }

  let { workspace, loadApi, initial, initialCitation, onOpenLibrary }: Props = $props();

  const POPOVER_ID = 'citation-preview';
  /** How long what was read is shown again without reading it, in milliseconds. */
  const KEPT_MS = 30_000;
  /** The most answers kept. */
  const KEPT_MAX = 64;
  /** How long the pointer may be off both the citation and the preview before it closes. */
  const GRACE_MS = 200;

  interface Shown {
    readonly rect: DOMRect;
    readonly from: 'pointer' | 'caret' | 'keyboard';
    readonly text: Text;
    readonly group: CitationGroup;
    /** The group as written: a group edited in place is another. */
    readonly written: string;
    /** Where the preview is drawn: the dialog of the citation, or the page's body. */
    readonly within: HTMLElement;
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
  /** Where the focus was before it moved into the preview, and the selection there. */
  let back: { element: HTMLElement; range: Range | undefined } | undefined;
  /** The citation drawn as a button whose preview is open, as assistive technology is told. */
  let expanded: HTMLElement | undefined;
  /** The group whose preview Escape closed at the caret: not opened again while the caret stays. */
  let dismissed: { text: Text; written: string } | undefined;
  // eslint-disable-next-line svelte/prefer-svelte-reactivity -- a cache of answers, never drawn
  const kept = new Map<string, { answers: (CitekeyResolution | undefined)[]; at: number }>();

  /** The preview shown now: what a wait may have changed. */
  const current = (): Shown | undefined => shown;

  const workspaceId = (): string | undefined =>
    workspace.entered === 'ready' ? workspace.info?.id : undefined;

  /** The citation group at `point`, as written, and where it is on screen. */
  function groupAt(
    point: TextPoint,
  ): { group: CitationGroup; written: string; range: Range } | undefined {
    const text = point.node.data;
    const group = citationAt(text, point.offset) ?? citationAt(text, point.offset - 1);
    if (!group) return undefined;
    const range = point.node.ownerDocument.createRange();
    range.setStart(point.node, group.start);
    range.setEnd(point.node, group.end);
    return { group, written: text.slice(group.start, group.end), range };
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
    expand(undefined);
  }

  /** Tells assistive technology that the preview of `citation` is open, and no other. */
  function expand(citation: HTMLElement | undefined): void {
    if (expanded === citation) return;
    expanded?.setAttribute('aria-expanded', 'false');
    expanded?.removeAttribute('aria-controls');
    expanded = citation;
    citation?.setAttribute('aria-expanded', 'true');
    citation?.setAttribute('aria-controls', POPOVER_ID);
  }

  /** Closes the preview; the focus goes back where it was if it was in the preview. */
  function close(): void {
    const inside = document.activeElement?.closest(`#${POPOVER_ID}`);
    const to = back;
    back = undefined;
    hide();
    if (!inside || !to?.element.isConnected) return;
    to.element.focus({ preventScroll: true });
    const selection = document.getSelection();
    if (to.range && selection) {
      selection.removeAllRanges();
      selection.addRange(to.range);
    }
  }

  function keep(key: string, answers: (CitekeyResolution | undefined)[]): void {
    const now = Date.now();
    for (const [old, each] of kept) if (now - each.at >= KEPT_MS) kept.delete(old);
    const oldest = kept.keys().next();
    if (kept.size >= KEPT_MAX && !oldest.done) kept.delete(oldest.value);
    kept.set(key, { answers, at: now });
  }

  async function show(point: TextPoint, from: Shown['from'], at?: PointAt): Promise<void> {
    const found = groupAt(point);
    if (!found || (at && !contains(found.range, at))) {
      if (shown?.from === from) hide();
      return;
    }
    const { group, written, range } = found;
    if (
      shown?.text === point.node &&
      shown.group.start === group.start &&
      shown.written === written
    ) {
      return;
    }
    const space = workspaceId();
    if (!space) return;
    hide();
    const mine = turn;
    const keys = group.items.map((item) => item.key);
    const cacheKey = `${space}/${keys.join(',').toLowerCase()}`;
    const citedOf = (answers: (CitekeyResolution | undefined)[]): CitedKey[] =>
      group.items.map((item, index) => ({
        ...item,
        item: answers[index]?.item ?? null,
        shadowedOwn: answers[index]?.shadowedOwn ?? null,
      }));
    const hit = kept.get(cacheKey);
    const fresh = hit && Date.now() - hit.at < KEPT_MS;
    shown = {
      rect: range.getBoundingClientRect(),
      from,
      text: point.node,
      group,
      written,
      within: point.node.parentElement?.closest<HTMLElement>('[role="dialog"]') ?? document.body,
      status: fresh ? 'ready' : 'loading',
      cited: fresh ? citedOf(hit.answers) : citedOf([]),
    };
    expand(point.node.parentElement?.closest<HTMLElement>(`[${CITATION_ATTRIBUTE}]`) ?? undefined);
    if (fresh) return;
    const stop = new AbortController();
    asking = stop;
    try {
      const api = await loadApi();
      const answer = await api.resolveCitekeys(space, keys, stop.signal);
      const now = current();
      if (mine !== turn || stop.signal.aborted || workspaceId() !== space || !now) return;
      const byFold = new Map(answer.citations.map((each) => [each.key.toLowerCase(), each]));
      const answers = keys.map((key) => byFold.get(key.toLowerCase()));
      keep(cacheKey, answers);
      shown = { ...now, cited: citedOf(answers), status: 'ready' };
      // Moved in while it loaded: onto its first button now that it has one.
      if (document.activeElement?.id === POPOVER_ID) void focusInside();
    } catch {
      const now = current();
      if (mine === turn && !stop.signal.aborted && now) shown = { ...now, status: 'failed' };
    }
  }

  /** Focuses the preview's first button, or the preview while it loads. */
  async function focusInside(): Promise<void> {
    await tick();
    const node = document.getElementById(POPOVER_ID);
    (node?.querySelector<HTMLElement>('button') ?? node)?.focus();
  }

  /** Moves the focus into the preview, and keeps where it was to give it back. */
  async function enter(): Promise<void> {
    const active = document.activeElement;
    const selection = document.getSelection();
    if (active instanceof HTMLElement && !active.closest(`#${POPOVER_ID}`)) {
      const range = selection?.rangeCount ? selection.getRangeAt(0).cloneRange() : undefined;
      back = { element: active, range };
    }
    await focusInside();
  }

  /** Opens the preview of a citation drawn as a button, and moves the focus into it. */
  function openFrom(button: Element): boolean {
    const text = textOf(button);
    if (!text) return false;
    void show({ node: text, offset: 0 }, 'keyboard');
    void enter();
    return true;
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
      const found = point && groupAt(point);
      if (dismissed && (dismissed.text !== point?.node || dismissed.written !== found?.written)) {
        dismissed = undefined;
      }
      if (point && !dismissed) void show(point, 'caret');
      else if (shown?.from === 'caret' && !point) hide();
    }, INTENT_MS);
  }

  function pressed(event: PointerEvent): void {
    if (event.target instanceof Element && event.target.closest(`#${POPOVER_ID}`)) return;
    hide();
  }

  /** The first text of a citation drawn as a button. */
  function textOf(button: Element): Text | undefined {
    const walker = document.createTreeWalker(button, NodeFilter.SHOW_TEXT);
    const first = walker.nextNode();
    return first instanceof Text ? first : undefined;
  }

  function keyed(event: KeyboardEvent): void {
    if (event.isComposing) return;
    const target = event.target instanceof Element ? event.target : undefined;
    if (event.key === 'Escape' && shown) {
      event.preventDefault();
      event.stopPropagation();
      if (shown.from === 'caret') dismissed = { text: shown.text, written: shown.written };
      close();
      return;
    }
    const button = openedCitation(event);
    if (button && !target?.closest(`#${POPOVER_ID}`) && openFrom(button)) {
      event.preventDefault();
      event.stopPropagation();
      return;
    }
    const alone = event.altKey && !event.ctrlKey && !event.metaKey && !event.shiftKey;
    if (alone && event.key === 'ArrowDown' && shown?.from === 'caret') {
      event.preventDefault();
      event.stopPropagation();
      void enter();
    }
  }

  function clicked(event: MouseEvent): void {
    const button = clickedCitation(event);
    if (button && openFrom(button)) event.preventDefault();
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
    back = undefined;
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
    // The key, the point or the caret that woke the previews is read at once.
    if (initialCitation?.isConnected) openFrom(initialCitation);
    else if (initial) rested(initial);
    else selected();
    return () => {
      clearTimeout(waiting);
      kept.clear();
      hide();
    };
  });
</script>

<svelte:window
  onresize={() => {
    if (shown) hide();
  }}
/>

<svelte:document
  onpointermove={moved}
  onselectionchange={selected}
  onpointerdowncapture={pressed}
  onkeydowncapture={keyed}
  onclick={clicked}
  onscrollcapture={scrolled}
/>

{#if shown}
  <CitationPreviewPopover
    id={POPOVER_ID}
    rect={shown.rect}
    within={shown.within}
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
    onFocusOut={() => {
      back = undefined;
      hide();
    }}
  />
{/if}
