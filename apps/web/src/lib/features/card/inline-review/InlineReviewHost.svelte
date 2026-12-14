<!--
  Strictly lazy host component coordinating inline comment threads, Suggest Edits
  mode (`편집 | 제안`), editor highlight state sync, the responsive margin rail,
  and the anchored suggestion popover.
-->
<script lang="ts">
  import MessageSquareIcon from '@lucide/svelte/icons/message-square';
  import PenLineIcon from '@lucide/svelte/icons/pen-line';
  import PencilIcon from '@lucide/svelte/icons/pencil';
  import type { Transaction } from '@tiptap/pm/state';
  import { tick, untrack, type Snippet } from 'svelte';
  import { MediaQuery } from 'svelte/reactivity';

  import { anchorThread, findInlineCommentRange } from '$lib/editor/inline-comment-mark.ts';
  import { encodeRange } from '$lib/editor/shared-place.ts';
  import { focusRevealed } from '$lib/focus.ts';
  import {
    acceptAllSuggestions,
    acceptSuggestion,
    listSuggestions,
    rejectAllSuggestions,
    rejectSuggestion,
    type DocumentSuggestion,
  } from '$lib/editor/suggestion-actions.ts';
  import type { InlineReviewBridge, ReviewHostProps } from '../inline-review-bridge.svelte.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { overlayPresentation } from '$lib/layout/presentation.ts';
  import { page } from '$lib/layout/room.svelte.ts';

  import InlineCommentsRail from './InlineCommentsRail.svelte';
  import SuggestionPopover from './SuggestionPopover.svelte';
  import {
    InlineCommentsStore,
    type ReviewRailPresentation,
    type ReviewRailTab,
  } from './store.svelte.ts';
  import './inline-review.css';

  interface Props extends ReviewHostProps {
    bridge: InlineReviewBridge;
    /** Optional editor mode controls placed beside the comments toggle on the same row. */
    footerControls?: Snippet | undefined;
  }

  let {
    workspaceId,
    blockId,
    loadApi,
    editor,
    bridge,
    footerControls,
    of,
    canEdit,
    canComment,
    canAdmin,
    currentUserId,
    resolveUser,
    watch,
  }: Props = $props();

  const wideDesktop = new MediaQuery('(min-width: 1440px)', false);

  let store = $state.raw<InlineCommentsStore | undefined>(undefined);
  let tab = $state<ReviewRailTab>('open');
  /** Opened or closed by the reader; until then the docked rail is out while there is something in it. */
  let railOpen = $state<boolean | undefined>(undefined);
  let activeThreadId = $state<string | undefined>(undefined);
  let popoverSuggestion = $state<
    { id: string; rect: DOMRect | undefined; fromRail?: boolean } | undefined
  >(undefined);
  let toggleBtn = $state<HTMLButtonElement>();

  $effect(() => {
    const ws = workspaceId;
    const blk = blockId;
    const loader = loadApi;
    const created = new InlineCommentsStore(ws, blk, loader);
    store = created;
    activeThreadId = undefined;
    popoverSuggestion = undefined;
    void created.load();
    return () => {
      created.dispose();
    };
  });

  // Re-read per-message server grants when commenting or moderation rights change (promotion or demotion).
  let permSeen: { store: InlineCommentsStore; canComment: boolean; canAdmin: boolean } | undefined;
  $effect(() => {
    const current = store;
    const comment = canComment;
    const admin = canAdmin;
    if (!current) return;
    if (
      permSeen?.store === current &&
      (permSeen.canComment !== comment || permSeen.canAdmin !== admin)
    ) {
      void current.load();
    }
    permSeen = { store: current, canComment: comment, canAdmin: admin };
  });

  // Read again when the block's threads change elsewhere (another's thread, reply or
  // resolution: `inlineThreadsChanged`), and when changes may have been missed.
  $effect(() => {
    const current = store;
    if (!current || !watch) return;
    return watch((change) => {
      if (
        (change.kind === 'inlineThreads' && change.blockId === blockId) ||
        change.kind === 'resync'
      ) {
        void current.load();
      }
    });
  });

  // What was chosen for a comment follows the document while the comment is written.
  $effect(() => {
    const current = editor;
    if (!current || current.isDestroyed) return;
    const follow = ({ transaction }: { transaction: Transaction }): void => {
      if (transaction.docChanged) bridge.follow(transaction.mapping);
    };
    current.on('transaction', follow);
    return () => {
      current.off('transaction', follow);
    };
  });

  // Reset Suggest mode if write permission is revoked.
  $effect(() => {
    if (!canEdit && bridge.mode === 'suggest') {
      bridge.mode = 'edit';
    }
  });

  const openThreads = $derived(store?.openThreads ?? []);
  const resolvedThreads = $derived(store?.resolvedThreads ?? []);
  const suggestions = $derived.by<DocumentSuggestion[]>(() => {
    if (bridge.editorTick < 0 || !editor || editor.isDestroyed) return [];
    return listSuggestions(editor.state.doc);
  });

  const presentation = $derived.by<ReviewRailPresentation>(() => {
    if (overlayPresentation(page.stage) === 'sheet') return 'sheet';
    if (wideDesktop.current && of === 'page') return 'docked';
    return 'drawer';
  });

  const badgeCount = $derived(openThreads.length + suggestions.length);
  const dockedVisible = $derived(
    presentation === 'docked' &&
      ((railOpen ?? badgeCount > 0) || bridge.pendingSelection !== undefined),
  );
  const effectiveOpen = $derived(presentation === 'docked' ? dockedVisible : railOpen === true);

  $effect(() => {
    bridge.layout = {
      docked: dockedVisible,
      overlayOpen:
        (presentation !== 'docked' &&
          (railOpen === true || bridge.pendingSelection !== undefined)) ||
        (activePopoverSuggestion !== undefined && overlayPresentation(page.stage) === 'sheet'),
    };
  });

  // Open rail automatically when user clicks "코멘트" in SelectionBubbleBar.
  $effect(() => {
    if (!bridge.pendingSelection) return;
    tab = 'open';
    railOpen = true;
  });

  // Focus matching thread when user clicks an inline comment mark in the editor.
  let lastThreadSeq = 0;
  $effect(() => {
    const clicked = bridge.clickedThread;
    if (!clicked || clicked.seq === lastThreadSeq) return;
    lastThreadSeq = clicked.seq;
    untrack(() => {
      if (store?.answered && !store.threads.some((t) => t.id === clicked.id)) return;
      activeThreadId = clicked.id;
      const isResolved = resolvedThreads.some((t) => t.id === clicked.id);
      tab = isResolved ? 'resolved' : 'open';
      railOpen = true;
    });
  });

  // Open anchored popover when user clicks a suggestion mark in the editor.
  let lastSugSeq = 0;
  $effect(() => {
    const clicked = bridge.clickedSuggestion;
    if (!clicked || clicked.seq === lastSugSeq) return;
    lastSugSeq = clicked.seq;
    popoverSuggestion = { id: clicked.id, rect: clicked.rect };
  });

  // Keep DOM mark highlights in sync with resolved/active state.
  $effect(() => {
    if (bridge.editorTick < 0) return;
    const current = editor;
    if (!current || current.isDestroyed) return;
    const resolvedIds = new Set(resolvedThreads.map((t) => t.id));
    // A mark whose thread is gone (deleted by one who may not write the body, who cannot
    // take the mark away) opens nothing: once the threads are read, it shows as plain text.
    const known = store?.answered ? new Set(store.threads.map((t) => t.id)) : undefined;
    const active = activeThreadId;
    for (const el of current.view.dom.querySelectorAll<HTMLElement>(
      '[data-inline-comment-thread]',
    )) {
      const id = el.dataset.inlineCommentThread ?? '';
      if (resolvedIds.has(id)) el.setAttribute('data-resolved', '');
      else el.removeAttribute('data-resolved');
      if (known && !known.has(id)) el.setAttribute('data-orphan', '');
      else el.removeAttribute('data-orphan');
      if (active && id === active) el.setAttribute('data-active', '');
      else el.removeAttribute('data-active');
    }
    const activeSug = popoverSuggestion?.id;
    for (const el of current.view.dom.querySelectorAll<HTMLElement>('[data-suggestion-id]')) {
      const id = el.dataset.suggestionId ?? '';
      if (activeSug && id === activeSug) el.setAttribute('data-active', '');
      else el.removeAttribute('data-active');
    }
  });

  const activePopoverSuggestion = $derived(
    popoverSuggestion ? suggestions.find((s) => s.id === popoverSuggestion?.id) : undefined,
  );

  function closeOverlay(): void {
    railOpen = false;
    bridge.clearPending();
    void tick().then(() => {
      focusRevealed(toggleBtn);
    });
  }

  async function submitNewThread(body: string): Promise<boolean> {
    const currentStore = store;
    const picked = bridge.pendingSelection;
    if (!currentStore || !picked) return false;
    // Who may not write has the server mark the text, where it is held in the shared document.
    const writer = editor && !editor.isDestroyed && canEdit ? editor : undefined;
    const anchor = !writer && picked.held ? encodeRange(picked.held) : undefined;
    const created = await currentStore.createThread({
      anchorQuote: picked.quote,
      body,
      ...(anchor ? { anchor } : {}),
    });
    if (!created) return false;
    // Where the quote is now: the document may have changed while the comment was written.
    const now = bridge.pendingSelection ?? picked;
    const anchored = writer ? anchorThread(writer, created.id, now) : created.anchored === true;
    if (!anchored) currentStore.error = 'unanchored';
    activeThreadId = created.id;
    bridge.clearPending();
    return true;
  }

  function jumpToThread(threadId: string): void {
    activeThreadId = threadId;
    if (!editor || editor.isDestroyed) return;
    const found = findInlineCommentRange(editor.state.doc, threadId);
    if (found) {
      const dom = editor.view.dom.querySelector<HTMLElement>(
        `[data-inline-comment-thread="${CSS.escape(threadId)}"]`,
      );
      dom?.scrollIntoView({ block: 'center', behavior: 'smooth' });
    }
  }

  function jumpToSuggestion(suggestionId: string): void {
    const dom = editor?.view.dom.querySelector<HTMLElement>(
      `[data-suggestion-id="${CSS.escape(suggestionId)}"]`,
    );
    dom?.scrollIntoView({ block: 'center', behavior: 'smooth' });
    popoverSuggestion = { id: suggestionId, rect: dom?.getBoundingClientRect(), fromRail: true };
  }

  function runAccept(id: string): void {
    if (!editor || editor.isDestroyed || !canEdit) return;
    const tr = editor.state.tr;
    if (acceptSuggestion(tr, id)) editor.view.dispatch(tr);
    if (popoverSuggestion?.id === id) popoverSuggestion = undefined;
  }

  function runReject(id: string): void {
    if (!editor || editor.isDestroyed || !canEdit) return;
    const tr = editor.state.tr;
    if (rejectSuggestion(tr, id)) editor.view.dispatch(tr);
    if (popoverSuggestion?.id === id) popoverSuggestion = undefined;
  }

  function runAcceptAll(): void {
    if (!editor || editor.isDestroyed || !canEdit) return;
    const tr = editor.state.tr;
    if (acceptAllSuggestions(tr)) editor.view.dispatch(tr);
    popoverSuggestion = undefined;
  }

  function runRejectAll(): void {
    if (!editor || editor.isDestroyed || !canEdit) return;
    const tr = editor.state.tr;
    if (rejectAllSuggestions(tr)) editor.view.dispatch(tr);
    popoverSuggestion = undefined;
  }

  async function handleDeleteMessage(threadId: string, messageId: string): Promise<boolean> {
    if (!store) return false;
    const removed = await store.deleteMessage(threadId, messageId);
    if (!removed) return false;
    const stillExists = store.threads.some((t) => t.id === threadId);
    if (!stillExists && editor && !editor.isDestroyed && canEdit) {
      editor.commands.unsetInlineComment(threadId);
    }
    return true;
  }
</script>

<div
  class="ir-bar"
  style:grid-column="1 / -1"
  style:grid-row="2"
  inert={(presentation !== 'docked' && effectiveOpen) || undefined}
  data-testid="inline-review-bar"
>
  <div class="ir-bar-controls">
    <div class="ir-bar-left">
      {#if canEdit}
        <div class="ir-segmented" role="group" aria-label={m.inline_review_mode_label()}>
          <button
            type="button"
            class="ir-seg-btn"
            aria-pressed={bridge.mode === 'edit'}
            data-testid="review-mode-edit"
            onclick={() => {
              bridge.mode = 'edit';
            }}
          >
            <PencilIcon class="size-3.5" aria-hidden="true" />
            {m.inline_review_mode_edit()}
          </button>
          <button
            type="button"
            class="ir-seg-btn"
            aria-pressed={bridge.mode === 'suggest'}
            data-testid="review-mode-suggest"
            onclick={() => {
              bridge.mode = 'suggest';
            }}
          >
            <PenLineIcon class="size-3.5" aria-hidden="true" />
            {m.inline_review_mode_suggest()}
          </button>
        </div>
      {/if}
    </div>

    <div class="ir-bar-right">
      {@render footerControls?.()}
      <button
        bind:this={toggleBtn}
        type="button"
        class="ir-pill-btn"
        aria-expanded={effectiveOpen}
        data-testid="inline-review-toggle"
        onclick={() => {
          railOpen = !effectiveOpen;
          if (!railOpen) bridge.clearPending();
        }}
      >
        <MessageSquareIcon class="size-3.5" aria-hidden="true" />
        {badgeCount > 0
          ? m.inline_review_rail_toggle({ count: badgeCount })
          : m.inline_review_rail_open_button()}
      </button>
    </div>
  </div>
  {#if canEdit && bridge.mode === 'suggest'}
    <p class="ir-mode-hint" role="status" data-testid="review-mode-suggest-hint">
      {m.inline_review_mode_suggest_hint()}
    </p>
  {/if}
</div>

<div
  style:grid-column={dockedVisible ? '2' : undefined}
  style:grid-row={dockedVisible ? '1' : undefined}
>
  <InlineCommentsRail
    {presentation}
    open={effectiveOpen}
    {tab}
    {openThreads}
    {resolvedThreads}
    {suggestions}
    {activeThreadId}
    activeSuggestionId={popoverSuggestion?.id}
    pendingSelection={bridge.pendingSelection}
    loading={store?.loading ?? false}
    failed={store?.failed ?? false}
    busy={store?.busy ?? false}
    error={store?.error}
    {canComment}
    {canEdit}
    {canAdmin}
    {currentUserId}
    {resolveUser}
    onTabChange={(next: ReviewRailTab) => {
      tab = next;
    }}
    onClose={closeOverlay}
    onRetry={() => void store?.load()}
    onSubmitNewThread={submitNewThread}
    onCancelNewThread={() => {
      bridge.clearPending();
    }}
    onSelectThread={jumpToThread}
    onReplyThread={async (id: string, body: string) => Boolean(await store?.addReply(id, body))}
    onEditMessage={async (tid: string, mid: string, body: string) =>
      Boolean(await store?.editMessage(tid, mid, body))}
    onDeleteMessage={handleDeleteMessage}
    onResolveThread={async (id: string) => {
      await store?.resolve(id);
    }}
    onReopenThread={async (id: string) => {
      await store?.reopen(id);
    }}
    onSelectSuggestion={jumpToSuggestion}
    onAcceptSuggestion={runAccept}
    onRejectSuggestion={runReject}
    onAcceptAllSuggestions={runAcceptAll}
    onRejectAllSuggestions={runRejectAll}
  />
</div>

{#if activePopoverSuggestion}
  <SuggestionPopover
    suggestion={activePopoverSuggestion}
    anchorRect={popoverSuggestion?.rect}
    takesFocus={popoverSuggestion?.fromRail === true}
    {canEdit}
    {resolveUser}
    onAccept={runAccept}
    onReject={runReject}
    onClose={() => {
      popoverSuggestion = undefined;
    }}
  />
{/if}
