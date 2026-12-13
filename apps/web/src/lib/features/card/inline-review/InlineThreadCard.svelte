<!--
  One anchored inline text-range comment thread card inside `InlineCommentsRail`:
  quoted anchor jump, ordered messages, author edit/delete, Resolve/Reopen, and reply form.
-->
<script lang="ts">
  import CheckIcon from '@lucide/svelte/icons/check';
  import PencilIcon from '@lucide/svelte/icons/pencil';
  import RotateCcwIcon from '@lucide/svelte/icons/rotate-ccw';
  import Trash2Icon from '@lucide/svelte/icons/trash-2';

  import { INLINE_COMMENTS } from '$lib/api/contract-bounds.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { InlineCommentThread } from '$lib/state/inline-comments-types.ts';

  interface Props {
    thread: InlineCommentThread;
    active: boolean;
    canComment: boolean;
    canEdit: boolean;
    canAdmin: boolean;
    currentUserId: string | undefined;
    busy: boolean;
    resolveUser: (userId: string) => string;
    onSelect: (threadId: string) => void;
    onReply: (threadId: string, body: string) => Promise<boolean>;
    onEdit: (threadId: string, messageId: string, body: string) => Promise<boolean>;
    onDelete: (threadId: string, messageId: string) => Promise<boolean>;
    onResolve: (threadId: string) => Promise<void>;
    onReopen: (threadId: string) => Promise<void>;
  }

  let {
    thread,
    active,
    canComment,
    canEdit,
    canAdmin,
    currentUserId,
    busy,
    resolveUser,
    onSelect,
    onReply,
    onEdit,
    onDelete,
    onResolve,
    onReopen,
  }: Props = $props();

  let replyDraft = $state('');
  let editingId = $state<string | undefined>(undefined);
  let editDraft = $state('');

  const canToggleStatus = $derived(
    canEdit ||
      canAdmin ||
      (canComment && currentUserId !== undefined && thread.createdBy === currentUserId),
  );

  function displayAuthor(userId: string | null | undefined): string {
    if (!userId) return m['centerPanel.unknown-user']();
    return resolveUser(userId);
  }

  function formatMillis(ms: number): string {
    return new Date(ms).toLocaleString();
  }

  async function submitReply(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    const trimmed = replyDraft.trim();
    if (!trimmed || busy) return;
    if (await onReply(thread.id, trimmed)) {
      replyDraft = '';
    }
  }

  async function submitEdit(event: SubmitEvent, messageId: string): Promise<void> {
    event.preventDefault();
    const trimmed = editDraft.trim();
    if (!trimmed || busy) return;
    if (await onEdit(thread.id, messageId, trimmed)) {
      editingId = undefined;
      editDraft = '';
    }
  }
</script>

<article
  class="ir-card"
  data-active={active ? '' : undefined}
  data-thread-id={thread.id}
  data-thread-status={thread.status}
  data-testid="inline-thread-card"
>
  {#if thread.anchorQuote}
    <button
      type="button"
      class="ir-quote-btn"
      title={m.inline_review_jump_to_quote()}
      data-testid="inline-thread-quote"
      onclick={() => {
        onSelect(thread.id);
      }}
    >
      “{thread.anchorQuote}”
    </button>
  {/if}

  {#if thread.status === 'resolved'}
    <div class="ir-meta-row">
      <span>{m.inline_review_resolved_by({ name: displayAuthor(thread.resolvedBy) })}</span>
      {#if canToggleStatus}
        <button
          type="button"
          class="ir-btn"
          disabled={busy}
          data-testid="inline-thread-reopen"
          onclick={() => void onReopen(thread.id)}
        >
          <RotateCcwIcon class="size-3.5" aria-hidden="true" />
          {m.inline_review_reopen()}
        </button>
      {/if}
    </div>
  {:else if canToggleStatus}
    <div class="ir-meta-row">
      <span></span>
      <button
        type="button"
        class="ir-btn"
        disabled={busy}
        data-testid="inline-thread-resolve"
        onclick={() => void onResolve(thread.id)}
      >
        <CheckIcon class="size-3.5" aria-hidden="true" />
        {m.inline_review_resolve()}
      </button>
    </div>
  {/if}

  <div>
    {#each thread.messages as msg (msg.id)}
      {@const canEditMsg = msg.canEdit && canComment}
      {@const canDeleteMsg = msg.canDelete && (canComment || canAdmin)}
      <div class="ir-msg-item" data-testid="inline-thread-message">
        <div class="ir-meta-row">
          <span class="ir-author">{displayAuthor(msg.authorId)}</span>
          <span>
            {formatMillis(msg.createdAt)}
            {#if msg.editedAt}
              · {m.inline_review_edited()}
            {/if}
          </span>
        </div>
        {#if editingId === msg.id && canEditMsg}
          <form onsubmit={(event) => void submitEdit(event, msg.id)}>
            <textarea
              class="ir-textarea"
              bind:value={editDraft}
              aria-label={m.inline_review_edit()}
              data-testid="inline-message-edit-input"
              maxlength={INLINE_COMMENTS.bodyMaxChars}></textarea>
            <div class="ir-actions">
              <button
                type="submit"
                class="ir-btn ir-btn-primary"
                disabled={busy || editDraft.trim() === ''}
                data-testid="inline-message-edit-save"
              >
                {m.inline_review_save()}
              </button>
              <button
                type="button"
                class="ir-btn ir-btn-ghost"
                onclick={() => {
                  editingId = undefined;
                }}
              >
                {m.inline_review_composer_cancel()}
              </button>
            </div>
          </form>
        {:else}
          <p class="ir-msg-body">{msg.body}</p>
          {#if canEditMsg || canDeleteMsg}
            <div class="ir-actions">
              {#if canEditMsg}
                <button
                  type="button"
                  class="ir-btn ir-btn-ghost"
                  disabled={busy}
                  data-testid="inline-message-edit"
                  onclick={() => {
                    editingId = msg.id;
                    editDraft = msg.body;
                  }}
                >
                  <PencilIcon class="size-3" aria-hidden="true" />
                  {m.inline_review_edit()}
                </button>
              {/if}
              {#if canDeleteMsg}
                <button
                  type="button"
                  class="ir-btn ir-btn-ghost ir-btn-danger"
                  disabled={busy}
                  data-testid="inline-message-delete"
                  onclick={() => void onDelete(thread.id, msg.id)}
                >
                  <Trash2Icon class="size-3" aria-hidden="true" />
                  {m.inline_review_delete()}
                </button>
              {/if}
            </div>
          {/if}
        {/if}
      </div>
    {/each}
  </div>

  {#if canComment && thread.status === 'open'}
    <form onsubmit={(event) => void submitReply(event)}>
      <textarea
        class="ir-textarea"
        bind:value={replyDraft}
        placeholder={m.inline_review_reply_placeholder()}
        aria-label={m.inline_review_reply_placeholder()}
        data-testid="inline-thread-reply-input"
        maxlength={INLINE_COMMENTS.bodyMaxChars}></textarea>
      {#if replyDraft.trim() !== ''}
        <div class="ir-actions">
          <button
            type="submit"
            class="ir-btn ir-btn-primary"
            disabled={busy}
            data-testid="inline-thread-reply-submit"
          >
            {m.inline_review_reply_submit()}
          </button>
        </div>
      {/if}
    </form>
  {/if}
</article>
