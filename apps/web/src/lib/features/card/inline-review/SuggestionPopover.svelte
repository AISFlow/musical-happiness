<!--
  Anchored popover (or bottom sheet on compact 390px viewports) for inspecting
  one tracked suggestion mark (`suggestionInsert` / `suggestionDelete`) with
  author, timestamp, and 1-click Accept / Reject actions. The sheet, and a
  popover opened from the rail (`takesFocus`), take the focus and give it back
  when they close; one opened by a press in the text leaves the caret where it
  is, so what is typed goes on into the text. The sheet keeps Tab inside and
  the shell's parts inert (`coverPane`), as the rail does. Escape closes it
  first, wherever the focus is.
-->
<script lang="ts">
  import CheckIcon from '@lucide/svelte/icons/check';
  import XIcon from '@lucide/svelte/icons/x';
  import { tick, untrack } from 'svelte';
  import { on } from 'svelte/events';

  import type { DocumentSuggestion } from '$lib/editor/suggestion-actions.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { coverPane } from '$lib/layout/over-pane.svelte.ts';
  import { overlayPresentation } from '$lib/layout/presentation.ts';
  import { page } from '$lib/layout/room.svelte.ts';

  interface Props {
    suggestion: DocumentSuggestion;
    anchorRect: DOMRect | undefined;
    /** Opened from somewhere other than the text (the rail): the focus goes into it. */
    takesFocus?: boolean;
    canEdit: boolean;
    resolveUser: (userId: string) => string;
    onAccept: (id: string) => void;
    onReject: (id: string) => void;
    onClose: () => void;
  }

  let {
    suggestion,
    anchorRect,
    takesFocus = false,
    canEdit,
    resolveUser,
    onAccept,
    onReject,
    onClose,
  }: Props = $props();

  const asSheet = $derived(overlayPresentation(page.stage) === 'sheet');
  const kindLabel = $derived(
    suggestion.kind === 'insert'
      ? m.inline_review_suggestion_insert()
      : suggestion.kind === 'delete'
        ? m.inline_review_suggestion_delete()
        : m.inline_review_suggestion_replace(),
  );
  const authorName = $derived(
    suggestion.authorId ? resolveUser(suggestion.authorId) : m['centerPanel.unknown-user'](),
  );
  const formattedTime = $derived.by(() => {
    const parsed = Date.parse(suggestion.createdAt);
    if (Number.isNaN(parsed)) return suggestion.createdAt;
    return new Date(parsed).toLocaleString();
  });

  const style = $derived.by(() => {
    if (asSheet || !anchorRect) return undefined;
    const vw = typeof window === 'undefined' ? 1280 : window.innerWidth;
    const vh = typeof window === 'undefined' ? 800 : window.innerHeight;
    const width = 304;
    const left = Math.max(12, Math.min(anchorRect.left, vw - width - 12));
    const below = anchorRect.bottom + 8;
    const top = below + 180 > vh ? Math.max(12, anchorRect.top - 170) : below;
    return `left:${left}px;top:${top}px;`;
  });

  coverPane(() => asSheet);

  // Heard first (capture), so that a dialog the popover is over does not close too.
  const escapeWatcher = (): (() => void) =>
    on(
      window,
      'keydown',
      (event) => {
        if (event.key === 'Escape') {
          event.preventDefault();
          event.stopPropagation();
          onClose();
        }
      },
      { capture: true },
    );

  /** Takes the focus in where it should, keeps Tab inside the sheet, and gives the focus back. */
  function holdFocus(node: HTMLElement): () => void {
    const before = untrack(() => (asSheet || takesFocus ? document.activeElement : null));
    if (before) {
      void tick().then(() => {
        node.querySelector<HTMLElement>('[data-first-focus]')?.focus();
      });
    }
    const off = on(node, 'keydown', (event) => {
      if (event.key !== 'Tab' || !asSheet) return;
      const focusables = [...node.querySelectorAll<HTMLElement>('button:not([disabled])')];
      const [first, last] = [focusables[0], focusables.at(-1)];
      if (event.shiftKey && document.activeElement === first) {
        event.preventDefault();
        last?.focus();
      } else if (!event.shiftKey && document.activeElement === last) {
        event.preventDefault();
        first?.focus();
      }
    });
    return () => {
      off();
      if (before instanceof HTMLElement && before.isConnected) before.focus();
    };
  }
</script>

{#if asSheet}
  <div class="ir-backdrop" role="presentation" onclick={onClose}></div>
{/if}
<div
  class={['ir-popover', asSheet && 'ir-popover-sheet']}
  {style}
  role="dialog"
  aria-modal={asSheet || undefined}
  aria-label={m.inline_review_suggestion_popover_label()}
  data-testid="suggestion-popover"
  {@attach escapeWatcher}
  {@attach holdFocus}
>
  {#if asSheet}
    <div class="ir-sheet-handle" aria-hidden="true"></div>
  {/if}
  <div class="ir-meta-row">
    <span class="ir-author">{authorName}</span>
    <span>{kindLabel}</span>
    <button
      type="button"
      class="ir-btn ir-btn-ghost"
      aria-label={m.ui_close()}
      data-first-focus={canEdit ? undefined : ''}
      onclick={onClose}
    >
      <XIcon class="size-3.5" aria-hidden="true" />
    </button>
  </div>
  <div class="ir-meta-row">
    <time datetime={suggestion.createdAt}>{formattedTime}</time>
  </div>
  <div class="ir-diff-preview">
    {#if suggestion.deletedText}
      <div class="ir-diff-del" data-testid="suggestion-popover-deleted">
        {suggestion.deletedText}
      </div>
    {/if}
    {#if suggestion.insertedText}
      <div class="ir-diff-ins" data-testid="suggestion-popover-inserted">
        {suggestion.insertedText}
      </div>
    {/if}
  </div>
  {#if canEdit}
    <div class="ir-actions">
      <button
        type="button"
        class="ir-btn ir-btn-primary"
        data-first-focus
        data-testid="suggestion-accept-btn"
        onclick={() => {
          onAccept(suggestion.id);
        }}
      >
        <CheckIcon class="size-3.5" aria-hidden="true" />
        {m.inline_review_suggestion_accept()}
      </button>
      <button
        type="button"
        class="ir-btn"
        data-testid="suggestion-reject-btn"
        onclick={() => {
          onReject(suggestion.id);
        }}
      >
        <XIcon class="size-3.5" aria-hidden="true" />
        {m.inline_review_suggestion_reject()}
      </button>
    </div>
  {/if}
</div>
