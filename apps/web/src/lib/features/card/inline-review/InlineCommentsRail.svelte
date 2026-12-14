<!--
  Collaborative review rail for anchored inline text-range comment threads and
  tracked Suggest Edits (`열림 / 해결됨 / 제안 N건`).

  Adapts across viewports:
  - `'docked'` (1920x1080 / 2560x1440 wide desktop): persistent right-margin rail
  - `'drawer'` (1280x800 or inside card dialogs): toggleable right drawer
  - `'sheet'` (390x844 compact iPhone via overlayPresentation): bottom sheet with 44px tap targets
-->
<script lang="ts">
  import CheckIcon from '@lucide/svelte/icons/check';
  import XIcon from '@lucide/svelte/icons/x';
  import { tick } from 'svelte';
  import { on } from 'svelte/events';

  import { INLINE_COMMENTS } from '$lib/api/contract-bounds.ts';
  import type { InlineCommentSelection } from '$lib/editor/body-editor.ts';
  import type { DocumentSuggestion } from '$lib/editor/suggestion-actions.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { fingerPointer } from '$lib/layout/room.svelte.ts';
  import { coverPane } from '$lib/layout/over-pane.svelte.ts';
  import type { InlineCommentThread } from '$lib/state/inline-comments-types.ts';

  import InlineThreadCard from './InlineThreadCard.svelte';
  import type { ReviewRailPresentation, ReviewRailTab } from './store.svelte.ts';

  interface Props {
    presentation: ReviewRailPresentation;
    open: boolean;
    tab: ReviewRailTab;
    openThreads: readonly InlineCommentThread[];
    resolvedThreads: readonly InlineCommentThread[];
    suggestions: readonly DocumentSuggestion[];
    activeThreadId: string | undefined;
    activeSuggestionId: string | undefined;
    pendingSelection: InlineCommentSelection | undefined;
    loading: boolean;
    failed: boolean;
    busy: boolean;
    error: string | undefined;
    canComment: boolean;
    canEdit: boolean;
    canAdmin: boolean;
    currentUserId: string | undefined;
    resolveUser: (userId: string) => string;
    onTabChange: (tab: ReviewRailTab) => void;
    onClose: () => void;
    onRetry: () => void;
    onSubmitNewThread: (body: string) => Promise<boolean>;
    onCancelNewThread: () => void;
    onSelectThread: (threadId: string) => void;
    onReplyThread: (threadId: string, body: string) => Promise<boolean>;
    onEditMessage: (threadId: string, messageId: string, body: string) => Promise<boolean>;
    onDeleteMessage: (threadId: string, messageId: string) => Promise<boolean>;
    onResolveThread: (threadId: string) => Promise<void>;
    onReopenThread: (threadId: string) => Promise<void>;
    onSelectSuggestion: (suggestionId: string) => void;
    onAcceptSuggestion: (suggestionId: string) => void;
    onRejectSuggestion: (suggestionId: string) => void;
    onAcceptAllSuggestions: () => void;
    onRejectAllSuggestions: () => void;
  }

  let {
    presentation,
    open,
    tab,
    openThreads,
    resolvedThreads,
    suggestions,
    activeThreadId,
    activeSuggestionId,
    pendingSelection,
    loading,
    failed,
    busy,
    error,
    canComment,
    canEdit,
    canAdmin,
    currentUserId,
    resolveUser,
    onTabChange,
    onClose,
    onRetry,
    onSubmitNewThread,
    onCancelNewThread,
    onSelectThread,
    onReplyThread,
    onEditMessage,
    onDeleteMessage,
    onResolveThread,
    onReopenThread,
    onSelectSuggestion,
    onAcceptSuggestion,
    onRejectSuggestion,
    onAcceptAllSuggestions,
    onRejectAllSuggestions,
  }: Props = $props();

  const uid = $props.id();
  let draft = $state('');
  let composerInput = $state<HTMLTextAreaElement>();
  let panelEl = $state<HTMLElement>();

  const isOverlay = $derived(presentation !== 'docked');
  const shown = $derived(open || pendingSelection !== undefined);
  const shownThreads = $derived(tab === 'resolved' ? resolvedThreads : openThreads);

  coverPane(() => isOverlay && shown);

  $effect(() => {
    if (!pendingSelection || fingerPointer.current) return;
    void tick().then(() => {
      composerInput?.focus();
    });
  });

  $effect(() => {
    if (!isOverlay || !shown || pendingSelection || fingerPointer.current) return;
    void tick().then(() => {
      panelEl?.focus();
    });
  });

  function trapAndEscape(node: HTMLElement): () => void {
    const off = on(node, 'keydown', (event) => {
      if (event.key === 'Escape' && isOverlay) {
        event.preventDefault();
        event.stopPropagation();
        onClose();
        return;
      }
      if (event.key !== 'Tab' || !isOverlay) return;
      const focusables = [
        ...node.querySelectorAll<HTMLElement>(
          'button:not([disabled]), textarea:not([disabled]), input:not([disabled]), [tabindex="0"]',
        ),
      ];
      if (focusables.length === 0) return;
      const first = focusables[0];
      const last = focusables.at(-1);
      if (event.shiftKey && document.activeElement === first) {
        event.preventDefault();
        last?.focus();
      } else if (!event.shiftKey && document.activeElement === last) {
        event.preventDefault();
        first?.focus();
      }
    });
    return off;
  }

  async function submitNew(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    const trimmed = draft.trim();
    if (!trimmed || busy) return;
    if (await onSubmitNewThread(trimmed)) {
      draft = '';
    }
  }

  function moveTab(event: KeyboardEvent): void {
    if (event.key !== 'ArrowLeft' && event.key !== 'ArrowRight') return;
    event.preventDefault();
    const order: ReviewRailTab[] = ['open', 'resolved', 'suggestions'];
    const idx = order.indexOf(tab);
    const next = order[(idx + (event.key === 'ArrowRight' ? 1 : order.length - 1)) % order.length];
    if (next) {
      onTabChange(next);
      void tick().then(() => document.getElementById(`${uid}-tab-${next}`)?.focus());
    }
  }

  function suggestionAuthor(authorId: string): string {
    return authorId ? resolveUser(authorId) : m['centerPanel.unknown-user']();
  }

  function formatTime(iso: string): string {
    const ms = Date.parse(iso);
    return Number.isNaN(ms) ? iso : new Date(ms).toLocaleString();
  }
</script>

{#if shown}
  {#if isOverlay}
    <div
      class="ir-backdrop"
      role="presentation"
      data-testid="inline-review-backdrop"
      onclick={onClose}
    ></div>
  {/if}
  <aside
    bind:this={panelEl}
    class={[
      'ir-rail',
      presentation === 'docked' && 'ir-rail-docked',
      presentation === 'drawer' && 'ir-rail-drawer',
      presentation === 'sheet' && 'ir-rail-sheet',
    ]}
    role={isOverlay ? 'dialog' : 'complementary'}
    aria-modal={isOverlay ? 'true' : undefined}
    aria-label={m.inline_review_rail_title()}
    tabindex="-1"
    data-testid="inline-comments-rail"
    data-presentation={presentation}
    {@attach trapAndEscape}
  >
    {#if presentation === 'sheet'}
      <div class="ir-sheet-handle" aria-hidden="true"></div>
    {/if}

    <div class="ir-rail-head">
      <h2 class="ir-rail-title">{m.inline_review_rail_title()}</h2>
      {#if isOverlay}
        <button
          type="button"
          class="ir-btn ir-btn-ghost"
          aria-label={m.ui_close()}
          data-testid="inline-review-close"
          onclick={onClose}
        >
          <XIcon class="size-4" aria-hidden="true" />
        </button>
      {/if}
    </div>

    <div class="ir-tabs" role="tablist" tabindex="-1" onkeydown={moveTab}>
      <button
        type="button"
        role="tab"
        id="{uid}-tab-open"
        class="ir-tab"
        aria-selected={tab === 'open'}
        tabindex={tab === 'open' ? 0 : -1}
        data-testid="inline-review-tab-open"
        onclick={() => {
          onTabChange('open');
        }}
      >
        {m.inline_review_tab_open({ count: openThreads.length })}
      </button>
      <button
        type="button"
        role="tab"
        id="{uid}-tab-resolved"
        class="ir-tab"
        aria-selected={tab === 'resolved'}
        tabindex={tab === 'resolved' ? 0 : -1}
        data-testid="inline-review-tab-resolved"
        onclick={() => {
          onTabChange('resolved');
        }}
      >
        {m.inline_review_tab_resolved({ count: resolvedThreads.length })}
      </button>
      <button
        type="button"
        role="tab"
        id="{uid}-tab-suggestions"
        class="ir-tab"
        aria-selected={tab === 'suggestions'}
        tabindex={tab === 'suggestions' ? 0 : -1}
        data-testid="inline-review-tab-suggestions"
        onclick={() => {
          onTabChange('suggestions');
        }}
      >
        {m.inline_review_tab_suggestions({ count: suggestions.length })}
      </button>
    </div>

    {#if pendingSelection && canComment}
      <form
        class="ir-card"
        data-testid="inline-comment-composer"
        onsubmit={(event) => void submitNew(event)}
      >
        <div class="ir-meta-row">
          <span class="ir-author">{m.inline_review_composer_quote()}</span>
        </div>
        <div class="ir-quote-btn" aria-label={m.inline_review_composer_quote()}>
          “{pendingSelection.quote}”
        </div>
        <textarea
          bind:this={composerInput}
          bind:value={draft}
          class="ir-textarea"
          placeholder={m.inline_review_composer_placeholder()}
          aria-label={m.inline_review_composer_placeholder()}
          data-testid="inline-comment-composer-input"
          maxlength={INLINE_COMMENTS.bodyMaxChars}></textarea>
        <div class="ir-actions">
          <button
            type="submit"
            class="ir-btn ir-btn-primary"
            disabled={busy || draft.trim() === ''}
            data-testid="inline-comment-composer-submit"
          >
            {m.inline_review_composer_submit()}
          </button>
          <button
            type="button"
            class="ir-btn ir-btn-ghost"
            data-testid="inline-comment-composer-cancel"
            onclick={() => {
              draft = '';
              onCancelNewThread();
            }}
          >
            {m.inline_review_composer_cancel()}
          </button>
        </div>
      </form>
    {/if}

    {#if error}
      <p class="ir-empty" role="alert" data-testid="inline-review-error">
        {error === 'unanchored' ? m.inline_review_unanchored() : m.inline_review_error_action()}
      </p>
    {/if}

    {#if tab === 'suggestions'}
      {#if canEdit && suggestions.length > 0}
        <div class="ir-actions" data-testid="suggestions-bulk-actions">
          <button
            type="button"
            class="ir-btn ir-btn-primary"
            data-testid="suggestions-accept-all"
            onclick={onAcceptAllSuggestions}
          >
            <CheckIcon class="size-3.5" aria-hidden="true" />
            {m.inline_review_suggestion_accept_all()}
          </button>
          <button
            type="button"
            class="ir-btn"
            data-testid="suggestions-reject-all"
            onclick={onRejectAllSuggestions}
          >
            <XIcon class="size-3.5" aria-hidden="true" />
            {m.inline_review_suggestion_reject_all()}
          </button>
        </div>
      {/if}
      {#if suggestions.length === 0}
        <p class="ir-empty" data-testid="inline-review-empty-suggestions">
          {m.inline_review_empty_suggestions()}
        </p>
      {:else}
        {#each suggestions as sug (sug.id)}
          <article
            class="ir-card"
            data-active={activeSuggestionId === sug.id ? '' : undefined}
            data-suggestion-card={sug.id}
            data-testid="suggestion-rail-card"
          >
            <div class="ir-meta-row">
              <span class="ir-author">{suggestionAuthor(sug.authorId)}</span>
              <time datetime={sug.createdAt}>{formatTime(sug.createdAt)}</time>
            </div>
            <button
              type="button"
              class="ir-diff-preview"
              onclick={() => {
                onSelectSuggestion(sug.id);
              }}
            >
              {#if sug.deletedText}
                <span class="ir-diff-del">{sug.deletedText}</span>
              {/if}
              {#if sug.insertedText}
                <span class="ir-diff-ins">{sug.insertedText}</span>
              {/if}
            </button>
            {#if canEdit}
              <div class="ir-actions">
                <button
                  type="button"
                  class="ir-btn ir-btn-primary"
                  data-testid="suggestion-rail-accept"
                  onclick={() => {
                    onAcceptSuggestion(sug.id);
                  }}
                >
                  <CheckIcon class="size-3.5" aria-hidden="true" />
                  {m.inline_review_suggestion_accept()}
                </button>
                <button
                  type="button"
                  class="ir-btn"
                  data-testid="suggestion-rail-reject"
                  onclick={() => {
                    onRejectSuggestion(sug.id);
                  }}
                >
                  <XIcon class="size-3.5" aria-hidden="true" />
                  {m.inline_review_suggestion_reject()}
                </button>
              </div>
            {/if}
          </article>
        {/each}
      {/if}
    {:else if failed}
      <div class="ir-card" role="alert">
        <p class="ir-empty">{m.inline_review_error_load()}</p>
        <button type="button" class="ir-btn" onclick={onRetry}>{m.app_retry()}</button>
      </div>
    {:else if loading && openThreads.length === 0 && resolvedThreads.length === 0}
      <p class="ir-empty" role="status">{m.app_loading()}</p>
    {:else if shownThreads.length === 0}
      <p class="ir-empty" data-testid="inline-review-empty">
        {tab === 'resolved' ? m.inline_review_empty_resolved() : m.inline_review_empty_open()}
      </p>
    {:else}
      {#each shownThreads as thread (thread.id)}
        <InlineThreadCard
          {thread}
          active={activeThreadId === thread.id}
          {canComment}
          {canEdit}
          {canAdmin}
          {currentUserId}
          {busy}
          {resolveUser}
          onSelect={onSelectThread}
          onReply={onReplyThread}
          onEdit={onEditMessage}
          onDelete={onDeleteMessage}
          onResolve={onResolveThread}
          onReopen={onReopenThread}
        />
      {/each}
    {/if}
  </aside>
{/if}
