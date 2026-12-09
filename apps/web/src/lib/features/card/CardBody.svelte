<!--
  Collaborative body host for cards (`of="card"`), wiki pages (`of="page"`),
  course units (`of="unit"`), and diary entries (`of="entry"`).
  Lazily loads `BodyEditor.svelte` (`editorChunk`) and, for non-diary bodies,
  `InlineReviewHost.svelte` (`inlineReviewChunk`).
-->
<script lang="ts">
  import type { Editor as TiptapEditor } from '@tiptap/core';
  import { tick, untrack, type Snippet } from 'svelte';
  import { on } from 'svelte/events';

  import { avatarColor } from '$lib/components/avatar/avatar.ts';
  import BodyView from '$lib/editor/BodyView.svelte';
  import type { InlineCommentSelection } from '$lib/editor/body-editor.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { isSaveKey } from '$lib/keys.ts';
  import { searchedNames } from '$lib/logic/person-names.ts';
  import type { BodyReferences } from '$lib/editor/body-editor.ts';
  import type { BoardViewHost } from '$lib/editor/board-view-read.ts';
  import type { TransclusionHost } from '$lib/editor/transclusion-read.ts';
  import type { BoardStore } from '$lib/state/board.svelte.ts';
  import type { CardStore } from '$lib/state/card.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';

  import {
    CARD_WORDS,
    ENTRY_WORDS,
    FORMULA_DROPPED,
    FILE_DROPPED,
    IMAGE_DROPPED,
    KEPT_SAID,
    LATE_NOTE,
    lostNote,
    PAGE_WORDS,
    roomNote,
    UNIT_WORDS,
    type BodyWords,
  } from './body-notes.ts';
  import type { KeepOutcome } from './body-versions.svelte.ts';
  import { keepCaret } from './caret-keeper.ts';
  import { editorChunk } from './editor-chunk.svelte.ts';
  import { InlineReviewBridge, inlineReviewChunk } from './inline-review-bridge.svelte.ts';
  import MarkdownSourceEditor from './MarkdownSourceEditor.svelte';

  interface Props {
    /**
     * The board, or the wiki: who may write, and who can be mentioned. One the reader is to
     * join by writing (`writeJoined`) is joined as the caret is put in its body, which lets them
     * write.
     */
    container: Pick<BoardStore, 'workspace' | 'canEdit' | 'orderedMembers'> & {
      canComment?: boolean;
      canManageOthersComments?: boolean;
      writeJoined?: <T>(write: () => Promise<T>) => Promise<T>;
    };
    /** Identifier of the card, wiki page, or course unit for inline comment threads (never diary). */
    blockId?: string | undefined;
    /** The card, or the wiki's page: the body and its room. */
    card: Pick<
      CardStore,
      | 'room'
      | 'body'
      | 'lost'
      | 'openBody'
      | 'closeBody'
      | 'retryBody'
      | 'sayLost'
      | 'dismissLost'
      | 'uploadFile'
    > &
      Partial<Pick<CardStore, 'beforeBodyCloses'>>;
    /** Whose body it is, for the words it says: a card's, a wiki's page's, a diary's entry's, or a course's unit's. */
    of?: 'card' | 'page' | 'entry' | 'unit';
    /** Shown in place of the body as it was read, until the room's editor is there. */
    waiting?: Snippet<[onSave: () => void]> | undefined;
    /** The room's editor waits while this is true: `waiting` stays. */
    holding?: boolean;
    /** The room's editor was made (for each document). */
    onEditor?: ((editor: TiptapEditor) => void) | undefined;
    /** What its references are drawn from and put with (`bodyReferences`); without it, none is shown. */
    references?: BodyReferences | undefined;
    /** What draws and puts in its board views: a card's, a page's or a unit's body; never an entry's. */
    boardViews?: BoardViewHost | undefined;
    /** What draws and offers its transclusions: a card's, a page's or a unit's body; never an entry's. */
    transclusions?: TransclusionHost | undefined;
    /** Keeps a version of the body now (`keepVersion`); without it, the keys keep none. */
    keep?: (() => Promise<KeepOutcome>) | undefined;
    /** Opens the academic studio for the body's editor; without it, `/` does not offer it. */
    academic?: ((editor: TiptapEditor) => void) | undefined;
    /** Opens the filing comparison studio for the body's editor; without it, `/` does not offer it. */
    filing?: ((editor: TiptapEditor) => void) | undefined;
    testId?: string;
  }

  let {
    container,
    blockId,
    card,
    of = 'card',
    testId = 'card-body',
    references,
    boardViews,
    transclusions,
    keep,
    academic,
    filing,
    waiting,
    holding = false,
    onEditor,
  }: Props = $props();

  /** How long what came of the keys is shown: long enough to read, gone before it is old news. */
  const KEPT_SHOWN = 6000;

  const words = $derived(
    { card: CARD_WORDS, page: PAGE_WORDS, entry: ENTRY_WORDS, unit: UNIT_WORDS }[
      of
    ] satisfies BodyWords,
  );

  const workspace = $derived(container.workspace);
  const room = $derived(card.room);
  const doc = $derived(room?.doc);
  /** The carets of the room's document, each in the colour its person's picture has. */
  const carets = $derived(
    room?.carets && {
      awareness: room.carets,
      colorOf: (userId: string) => `var(--option-${avatarColor(userId)})`,
    },
  );
  const Editor = $derived(room ? editorChunk.component : undefined);
  /** The reader may write: the board lets them, and the room does now. */
  const writable = $derived(container.canEdit && (room?.writable ?? false));
  const note = $derived(room ? roomNote(room, container.canEdit, words) : undefined);
  /** The room is being joined, or its document sent again: what is shown is about to change. */
  const settling = $derived(room?.status === 'joining' || room?.status === 'receiving');

  // Somebody not known (gone, or a mention that names nobody, as an anonymous reader gets them).
  const resolveUser = (userId: string): string =>
    workspace.userName(userId) ?? m['centerPanel.unknown-user']();
  /** Who can be mentioned: the members of the board, found by any of their names. */
  const people = $derived(
    container.orderedMembers.map((member) => {
      const user = workspace.user(member.userId);
      return {
        id: member.userId,
        name: workspace.userName(member.userId) ?? m['centerPanel.unknown-user'](),
        also: user ? [user.username, ...(user.name ? searchedNames(user.name) : [])] : [],
      };
    }),
  );

  const workspaceId = $derived(workspace.info?.id);
  const inlineCommentsApi = $derived(workspace.backend.inlineComments);
  const reviewEnabled = $derived(
    of !== 'entry' &&
      blockId !== undefined &&
      workspaceId !== undefined &&
      inlineCommentsApi !== undefined,
  );
  const canComment = $derived(container.canComment ?? container.canEdit);
  const canAdminComments = $derived(container.canManageOthersComments ?? false);
  const review = new InlineReviewBridge();

  $effect(() => {
    review.syncEnabled(reviewEnabled);
  });

  // The room is the card's while this is shown; going away leaves it. Only
  // another card (or the workspace becoming known) opens another room:
  // nothing the opening reads does.
  $effect(() => {
    const store = card;
    if (workspaceId === undefined) return;
    untrack(() => {
      store.openBody();
    });
    return () => {
      store.closeBody();
    };
  });

  $effect(() => {
    if (room) editorChunk.load();
  });

  const caret = keepCaret();
  let currentEditor = $state.raw<TiptapEditor | undefined>(undefined);
  /** How many times the editor was made anew for the same document. */
  let made = $state(0);

  // Read where the caret was while the editor's view is still in the page: Svelte
  // removes the old block's nodes before running its component teardown.
  $effect.pre(() => {
    if (!Editor || !doc || holding || made < 0) return;
    return () => {
      const leaving = untrack(() => currentEditor);
      if (leaving) caret.leave(leaving);
    };
  });

  $effect(() => {
    const editor = currentEditor;
    if (!editor || !writable) return;
    if (editor.isEditable) {
      caret.ready(editor, true);
      return;
    }
    let active = true;
    void tick().then(() => {
      if (active && editor.isEditable) caret.ready(editor, true);
    });
    return () => {
      active = false;
    };
  });

  /** Joining and receiving are usually over at once: their line is put in only when they last. */
  let lateShown = $state(false);
  const late = $derived(note?.late ?? false);
  /** The line said under the body: none while the editor's code failed (that says so itself). */
  const shownNote = $derived(
    !(room && editorChunk.failed) && note && (!note.late || lateShown) ? note : undefined,
  );
  /** What came of the keys that keep a version, said aloud and shown for a while. */
  let keptSaid = $state('');
  let keptTimer: ReturnType<typeof setTimeout> | undefined;
  /** A version is being kept: the keys held or pressed again meanwhile ask nothing more. */
  let keeping = false;
  /** The body went away (the card was closed): what comes of a keeping after it is said nowhere. */
  let gone = false;

  async function keepNow(): Promise<void> {
    if (!keep || !container.canEdit || keeping) return;
    keeping = true;
    try {
      say(KEPT_SAID[await keep()]());
    } finally {
      keeping = false;
    }
  }

  /** Words said again are said again: the line is emptied first. */
  function say(text: string): void {
    clearTimeout(keptTimer);
    keptSaid = '';
    void tick().then(() => {
      if (gone) return;
      keptSaid = text;
      keptTimer = setTimeout(() => {
        keptSaid = '';
      }, KEPT_SHOWN);
    });
  }
  $effect(() => () => {
    gone = true;
    clearTimeout(keptTimer);
  });

  /** Keys pressed in the body outside the editor (`⌘S` / `Ctrl+S` keeps a version). */
  const keysOutside = (body: HTMLElement): (() => void) =>
    on(document, 'keydown', (event) => {
      const target = event.target;
      if (event.defaultPrevented || !isSaveKey(event) || !(target instanceof Node)) return;
      const selected = document.getSelection()?.focusNode ?? null;
      const inBody =
        body.contains(target) ||
        (target.contains(body) && selected !== null && body.contains(selected));
      if (!inBody) return;
      event.preventDefault();
      if (!event.repeat) void keepNow();
    });

  /** Click inside a read-mode editor joins write access when permitted. */
  const joinOnPress = (body: HTMLElement): (() => void) =>
    on(body, 'click', (event) => {
      const target = event.target;
      if (!(target instanceof Element) || !target.closest('[data-body-editor]')) return;
      if (target.closest('a[href], button, input, select, textarea, [role="button"]')) return;
      if (document.getSelection()?.isCollapsed === false) return;
      if (container.canEdit && room?.status === 'joined' && room.mode === 'read') {
        void container.writeJoined?.(() => Promise.resolve());
      }
    });

  $effect(() => {
    if (!late) return;
    const timer = setTimeout(() => {
      lateShown = true;
    }, LATE_NOTE);
    return () => {
      clearTimeout(timer);
      lateShown = false;
    };
  });
</script>

<section
  {@attach keysOutside}
  {@attach joinOnPress}
  aria-label={words.label()}
  class="flex flex-col gap-3 border-t pt-5"
  data-testid={testId}
  data-editor={Editor && doc && !holding
    ? writable
      ? 'ready'
      : 'reading'
    : room
      ? 'loading'
      : 'none'}
  data-room={room?.status ?? 'none'}
  data-settling={settling ? '' : undefined}
  data-pending={room?.pending ? '' : undefined}
>
  {#if card.lost.length > 0}
    <div
      class="flex flex-wrap items-center gap-2 rounded-lg border border-destructive/40 bg-destructive/10 p-3"
      role="alert"
      data-testid="body-lost"
    >
      <div class="min-w-0 flex-1">
        {#each card.lost as why (why)}
          <p>{lostNote(why, words)}</p>
        {/each}
      </div>
      <Button
        variant="outline"
        size="sm"
        class="roomy:min-h-touch"
        onclick={() => {
          card.dismissLost();
        }}
      >
        {m.ui_close()}
      </Button>
    </div>
  {/if}
  <div
    class={review.layout.docked ? 'grid items-start gap-5' : 'flex flex-col gap-3'}
    style:grid-template-columns={review.layout.docked ? 'minmax(0, 1fr) 19rem' : undefined}
  >
    <div
      class="min-w-0"
      style:grid-column={review.layout.docked ? '1' : undefined}
      style:grid-row={review.layout.docked ? '1' : undefined}
      inert={review.layout.overlayOpen || undefined}
    >
      {#if Editor && doc && !holding}
        <MarkdownSourceEditor
          editor={currentEditor}
          {references}
          enabled={writable && of !== 'entry'}
          leaving={(flush: () => void, hasDraft?: () => boolean) =>
            card.beforeBodyCloses?.(flush, hasDraft)}
        >
          {#key made}
            {#key doc}
              <Editor
                doc={card.body}
                collab={doc}
                {carets}
                onComposing={room?.composing}
                readsFirst={room?.readsFirst}
                editable={writable}
                canWrite={container.canEdit && room?.mode === 'write'}
                reviewMode={reviewEnabled ? review.mode : 'edit'}
                authorId={workspace.me?.id}
                onRequestInlineComment={reviewEnabled && canComment
                  ? (picked: InlineCommentSelection) => {
                      review.requestComment(picked);
                    }
                  : undefined}
                onClickInlineThread={reviewEnabled
                  ? (id: string) => {
                      review.openThread(id);
                    }
                  : undefined}
                onClickSuggestion={reviewEnabled
                  ? (id: string, anchor: HTMLElement) => {
                      review.openSuggestion(id, anchor);
                    }
                  : undefined}
                onEditorDocChange={() => {
                  review.bumpEditor();
                }}
                onFitsAgain={() => {
                  made += 1;
                }}
                onUploadDropped={(kind) => {
                  card.sayLost(kind === 'file' ? FILE_DROPPED : IMAGE_DROPPED);
                }}
                onDraftDropped={() => {
                  card.sayLost(FORMULA_DROPPED);
                }}
                onSave={() => void keepNow()}
                users={people}
                {resolveUser}
                {references}
                boardViews={of === 'entry' ? undefined : boardViews}
                transclusions={of === 'entry' ? undefined : transclusions}
                {academic}
                {filing}
                label={words.label()}
                placeholder={words.placeholder()}
                readPlaceholder={words.readEmpty?.() ?? ''}
                class="min-h-24 text-base outline-none"
                uploadFile={(file: File) => card.uploadFile(file)}
                onEditor={(editor: TiptapEditor) => {
                  currentEditor = editor;
                  review.bumpEditor();
                  caret.take(editor, writable);
                  onEditor?.(editor);
                }}
              />
            {/key}
          {/key}
        </MarkdownSourceEditor>
      {:else if waiting}
        {@render waiting(() => void keepNow())}
      {:else}
        <div {@attach caret.watch}>
          <BodyView
            doc={card.body}
            {resolveUser}
            {references}
            boardViews={of === 'entry' ? undefined : boardViews}
            transclusions={of === 'entry' ? undefined : transclusions}
            class="text-base"
          >
            {#snippet empty()}
              <p class="text-base text-muted-foreground">
                {container.canEdit ? words.placeholder() : words.empty()}
              </p>
            {/snippet}
            {#snippet invalid()}
              <p class="text-muted-foreground" role="alert">{words.invalid()}</p>
            {/snippet}
          </BodyView>
        </div>
      {/if}
    </div>
    <!-- Under the body, which it does not push down: the caret and the scroll stay where they were. -->
    {#if reviewEnabled && inlineReviewChunk.value && blockId && workspaceId && inlineCommentsApi && of !== 'entry'}
      {@const InlineReviewHost = inlineReviewChunk.value}
      <InlineReviewHost
        {workspaceId}
        {blockId}
        loadApi={inlineCommentsApi}
        editor={currentEditor}
        bridge={review}
        {of}
        canEdit={writable}
        {canComment}
        canAdmin={canAdminComments}
        currentUserId={workspace.me?.id}
        {resolveUser}
      />
    {/if}
  </div>
  {#if room && editorChunk.failed}
    <p class="flex flex-wrap items-center gap-2 text-muted-foreground" role="alert">
      {m.card_body_editor_failed()}
      <Button
        variant="outline"
        size="sm"
        class="roomy:min-h-touch"
        onclick={() => {
          editorChunk.load();
        }}
      >
        {m.card_body_editor_retry()}
      </Button>
    </p>
  {/if}
  <!-- The line is in a live region that is always there, so that it is said aloud; its button is not. -->
  <div class="flex flex-wrap items-center gap-2 text-sm text-muted-foreground">
    <p role="status">
      {#if shownNote}
        <span data-testid="body-room-note" data-reason={room?.reason}>{shownNote.text}</span>
      {/if}
    </p>
    <p role="status" data-testid="body-kept">{keptSaid}</p>
    {#if shownNote?.retry}
      <Button
        variant="outline"
        size="sm"
        class="roomy:min-h-touch"
        onclick={() => {
          card.retryBody();
        }}
      >
        {m.card_body_editor_retry()}
      </Button>
    {/if}
  </div>
</section>
