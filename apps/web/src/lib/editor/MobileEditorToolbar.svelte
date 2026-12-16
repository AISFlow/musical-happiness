<!--
  The bar over a phone's keyboard while a body is written in: one row that
  scrolls sideways, of what is done to the line (format-actions.ts: three
  headings, a to-do list, two lists, a quote, a table, a file) and to the
  chosen text (the marks, a link, a formula, a comment where comments are
  taken), with undo and redo at its end,
  always in reach. Each button is as tall and as wide as a finger needs
  (44px). "Link" asks for the address in the bar itself (LinkField.svelte).

  It is fixed to the bottom of the frame the body is in (the window, or a
  card's dialog, which is moved and so holds what is fixed in it), lifted
  to the bottom of what can be seen of the box that scrolls the body: above
  the keyboard (measured, since a card's frame is already shrunk by
  `--keyboard` and a page is not), and above what is pinned under that box
  (a card's comment field). Fixed, it takes
  no room: the page does not move when it comes or goes, so a press below
  the body that takes the focus away lands where it was aimed. The editor
  keeps the caret clear of it (EditorTools.svelte). A press on it but on the
  address keeps the focus, and so the keyboard, in the editor; a press of a
  button that cannot be pressed now too.
-->
<script lang="ts">
  import LinkIcon from '@lucide/svelte/icons/link';
  import MessageSquarePlusIcon from '@lucide/svelte/icons/message-square-plus';
  import type { Editor } from '@tiptap/core';
  import { on } from 'svelte/events';

  import { m } from '$lib/i18n/paraglide/messages.js';

  import { focusedFormat, keepEditorFocus, moveAlongBar, tabStop } from './bar-keys.ts';
  import { scrollingBox } from './bubble-place.ts';
  import {
    FORMULA_ACTION,
    HISTORY_ACTIONS,
    MARK_ACTIONS,
    lineActions,
    type FormatAction,
  } from './format-actions.ts';
  import type { InlineCommentSelection } from './body-editor.ts';
  import { commentSelectionOf } from './inline-comment-mark.ts';
  import { canLink } from './link-address.ts';
  import LinkField from './LinkField.svelte';

  interface Props {
    editor: Editor;
    /** Goes up with every change of the document or the selection. */
    changes: number;
    /** The body takes files. */
    uploads: boolean;
    /** The focus is in the bar. Bindable. */
    within?: boolean;
    /** Starts a new anchored inline comment thread on the chosen text. */
    onComment?: ((selection: InlineCommentSelection) => void) | undefined;
  }

  let { editor, changes, uploads, within = $bindable(false), onComment }: Props = $props();

  /** The address of a link is being written, in place of the buttons. */
  let linking = $state(false);
  const LINK_ACTION: FormatAction = {
    id: 'link',
    label: m.editor_format_link,
    icon: LinkIcon,
    active: (chosen) => chosen.isActive('link'),
    can: canLink,
    run: () => {
      linking = true;
    },
  };

  /** A comment on the chosen text, where comments are taken. */
  function commentAction(comment: (selection: InlineCommentSelection) => void): FormatAction {
    return {
      id: 'inline-comment',
      label: m.inline_review_comment_add_label,
      icon: MessageSquarePlusIcon,
      can: (chosen) => commentSelectionOf(chosen) !== undefined,
      run: (chosen) => {
        const picked = commentSelectionOf(chosen);
        if (picked) comment(picked);
      },
    };
  }

  const line = $derived([
    ...lineActions(uploads),
    ...MARK_ACTIONS,
    LINK_ACTION,
    FORMULA_ACTION,
    ...(onComment ? [commentAction(onComment)] : []),
  ]);

  /** Each button's state where the selection is now; asked again on each change. */
  function statesNow(..._changed: unknown[]) {
    const of = (action: FormatAction) => ({
      action,
      can: action.can(editor),
      on: action.active?.(editor) ?? false,
    });
    return { line: line.map(of), history: HISTORY_ACTIONS.map(of) };
  }
  const states = $derived(statesNow(changes, line));

  /** The button focused last; Tab comes back to it, the arrows go to the rest. */
  let last = $state<string>();
  const stop = $derived(
    tabStop(
      [...states.line, ...states.history].map((state) => ({ id: state.action.id, can: state.can })),
      last,
    ),
  );

  /** Zoomed in, the part of the page seen is smaller for another reason than a keyboard. */
  const ZOOMED = 1.01;

  /** Lifts the bar to the bottom of what can be seen of its scrolling box. */
  function lifted(bar: HTMLElement): (() => void) | undefined {
    const viewport = bar.ownerDocument.defaultView?.visualViewport;
    if (!viewport) return undefined;
    const box = scrollingBox(bar);
    let appliedBottom = 0;
    let frameId: number | undefined;
    const lift = (): void => {
      // Read both rects before writing `bottom` so Safari/WebKit never hits a write-then-read
      // forced synchronous layout. Because `.doc-keyboard-bar` is `position: fixed; bottom: <px>`,
      // adding the currently applied bottom recovers the frame's resting bottom without resetting.
      const barRect = bar.getBoundingClientRect();
      const boxRect = box?.getBoundingClientRect();
      const frame = barRect.bottom + appliedBottom;
      const seen = viewport.scale > ZOOMED ? frame : viewport.offsetTop + viewport.height;
      const floor = Math.min(boxRect?.bottom ?? frame, seen);
      const nextBottom = Math.max(0, Math.round(frame - floor));
      if (nextBottom !== appliedBottom) {
        appliedBottom = nextBottom;
        bar.style.bottom = `${String(nextBottom)}px`;
      }
    };
    const scheduleLift = (): void => {
      if (typeof requestAnimationFrame === 'undefined') {
        lift();
        return;
      }
      if (frameId !== undefined) return;
      frameId = requestAnimationFrame(() => {
        frameId = undefined;
        lift();
      });
    };
    bar.style.bottom = '0px';
    lift();
    const resized = on(viewport, 'resize', scheduleLift);
    const scrolled = on(viewport, 'scroll', scheduleLift);
    // What is pinned under the box (a comment being written) may grow.
    const sized =
      typeof ResizeObserver === 'undefined' ? undefined : new ResizeObserver(scheduleLift);
    if (box) sized?.observe(box);
    return () => {
      if (frameId !== undefined) cancelAnimationFrame(frameId);
      frameId = undefined;
      resized();
      scrolled();
      sized?.disconnect();
    };
  }
</script>

{#snippet button(state: { action: FormatAction; can: boolean; on: boolean })}
  <button
    type="button"
    data-format={state.action.id}
    aria-label={state.action.label()}
    aria-pressed={state.action.active ? state.on : undefined}
    disabled={!state.can}
    tabindex={state.action.id === stop ? 0 : -1}
    onclick={() => {
      state.action.run(editor);
    }}
  >
    <state.action.icon class="doc-keyboard-bar-icon" aria-hidden={true} />
  </button>
{/snippet}

<div
  class="doc-keyboard-bar"
  role="toolbar"
  tabindex="-1"
  aria-label={m.editor_format_bar()}
  data-testid="mobile-editor-toolbar"
  data-editor-tool="bar"
  data-print-hide
  {@attach lifted}
  onmousedown={keepEditorFocus}
  onfocusin={(event) => {
    within = true;
    last = focusedFormat(event) ?? last;
  }}
  onfocusout={(event) => {
    const next = event.relatedTarget;
    if (next instanceof Node && event.currentTarget.contains(next)) return;
    within = false;
    linking = false;
  }}
  onkeydown={(event) => {
    if (!linking) moveAlongBar(event, event.currentTarget);
  }}
>
  {#if linking}
    <div class="doc-keyboard-bar-link">
      <LinkField {editor} ondone={() => (linking = false)} />
    </div>
  {:else}
    <div class="doc-keyboard-bar-line">
      {#each states.line as state (state.action.id)}
        {@render button(state)}
      {/each}
    </div>
    <div class="doc-keyboard-bar-history">
      {#each states.history as state (state.action.id)}
        {@render button(state)}
      {/each}
    </div>
  {/if}
</div>

<style>
  .doc-keyboard-bar {
    position: fixed;
    right: 0;
    bottom: 0;
    left: 0;
    z-index: 40;
    display: flex;
    align-items: stretch;
    padding-right: var(--safe-right, 0px);
    padding-left: var(--safe-left, 0px);
    border-top: 1px solid var(--border);
    background: var(--doc-surface, var(--background));
    color: var(--foreground);
  }
  .doc-keyboard-bar:focus {
    outline: none;
  }
  .doc-keyboard-bar-line {
    display: flex;
    flex: 1 1 auto;
    min-width: 0;
    overflow-x: auto;
    overscroll-behavior-x: contain;
    scrollbar-width: none;
    /* Its end fades: there is more to scroll to. Only the alpha of the mask counts. */
    mask-image: linear-gradient(to right, black calc(100% - 1.5rem), transparent);
  }
  .doc-keyboard-bar-line::-webkit-scrollbar {
    display: none;
  }
  /* Room after the last button, so that it scrolls clear of the fade. */
  .doc-keyboard-bar-line::after {
    flex: none;
    width: 1.5rem;
    content: '';
  }
  .doc-keyboard-bar-history {
    display: flex;
    flex: none;
    border-left: 1px solid var(--border);
  }
  .doc-keyboard-bar button {
    display: grid;
    flex: none;
    place-items: center;
    width: 2.75rem;
    height: 2.75rem;
    border: 0;
    background: transparent;
    color: inherit;
    touch-action: manipulation;
  }
  .doc-keyboard-bar button[aria-pressed='true'] {
    background: color-mix(in oklab, var(--ring) 18%, transparent);
  }
  .doc-keyboard-bar button:disabled {
    opacity: 0.35;
    /* A press goes through to the bar, which keeps the focus in the editor. */
    pointer-events: none;
  }
  .doc-keyboard-bar-link {
    display: flex;
    flex: 1 1 auto;
    flex-wrap: wrap;
    align-items: center;
    padding: 0.375rem 0.5rem;
  }
  .doc-keyboard-bar-link :global(.doc-link-field) {
    flex: 1 1 auto;
    width: auto;
    height: 2.75rem;
  }
  .doc-keyboard-bar button:focus-visible {
    outline: 2px solid var(--ring);
    outline-offset: -2px;
  }
  .doc-keyboard-bar :global(.doc-keyboard-bar-icon) {
    width: 1.25rem;
    height: 1.25rem;
  }
</style>
