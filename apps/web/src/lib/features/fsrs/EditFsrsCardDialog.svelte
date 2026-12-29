<!--
  Rewording a flashcard in place: its front, its back and its tags, sent as what was changed
  alone. Its schedule, its lapses and its source stay as they are.
-->
<script lang="ts">
  import { untrack } from 'svelte';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { FsrsStore } from '$lib/state/fsrs.svelte.ts';
  import type { FsrsCardView, PatchFsrsCardRequest } from '$lib/state/fsrs-types.ts';
  import { Button } from '$lib/ui/button/index.js';
  import * as Dialog from '$lib/ui/dialog/index.js';

  import { draftProblem, readTags } from './card-draft.ts';
  import FsrsCardFields from './FsrsCardFields.svelte';

  interface Props {
    open?: boolean;
    workspaceId: string;
    store: FsrsStore;
    /** The card edited. It is read as the dialog opens: what is typed is not lost to a reload. */
    card: FsrsCardView | undefined;
  }

  let { open = $bindable(false), workspaceId, store, card }: Props = $props();

  /** The card as it was when the dialog opened, and its tags as they were written out. */
  let before = $state.raw<{ card: FsrsCardView; tags: string }>();
  let front = $state('');
  let back = $state('');
  let tags = $state('');
  let showPreview = $state(false);
  let saving = $state(false);
  let problem = $state('');

  $effect(() => {
    if (!open) return;
    untrack(() => {
      if (!card) return;
      before = { card, tags: card.tags.join(', ') };
      ({ front, back } = card);
      tags = before.tags;
      showPreview = false;
      problem = '';
    });
  });

  /** What was changed of the card, or why it cannot be saved so. */
  function changes(from: { card: FsrsCardView; tags: string }): PatchFsrsCardRequest | string {
    const { cardKind, clozeIndex } = from.card;
    // What was not touched is the card's own: an imported text may end in a space, and a tag
    // may hold a comma, where typed ones are trimmed and parted.
    const draft = {
      cardKind,
      clozeIndex,
      front: front === from.card.front ? front : front.trim(),
      back: back === from.card.back ? back : back.trim(),
      tags: tags === from.tags ? from.card.tags : readTags(tags),
    };
    const refused = draftProblem(draft);
    if (refused !== undefined) return refused;
    return {
      ...(draft.front !== from.card.front && { front: draft.front }),
      ...(draft.back !== from.card.back && { back: draft.back }),
      ...(tags !== from.tags && { tags: draft.tags }),
    };
  }

  async function submit(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    const from = before;
    if (!from || saving) return;
    const patch = changes(from);
    problem = typeof patch === 'string' ? patch : '';
    if (typeof patch === 'string') return;
    if (Object.keys(patch).length === 0) {
      open = false;
      return;
    }
    saving = true;
    const saved = await store.patch(workspaceId, from.card.id, patch);
    saving = false;
    // Opened anew meanwhile: the answer is not that of what is shown now.
    if (before !== from) return;
    if (saved) open = false;
    else problem = store.planBlocked ? m.fsrs_plan_readonly() : m.fsrs_edit_failed();
  }
</script>

<Dialog.Root bind:open>
  <Dialog.Content class="max-w-xl" data-testid="fsrs-edit-dialog">
    <Dialog.Header>
      <Dialog.Title>{m.fsrs_edit_card()}</Dialog.Title>
    </Dialog.Header>

    {#if before}
      <form class="flex flex-col gap-3" onsubmit={(event) => void submit(event)}>
        <div class="flex justify-end">
          <button
            type="button"
            aria-pressed={showPreview}
            data-testid="fsrs-preview-toggle"
            class="min-h-8 rounded-md border border-border px-2.5 text-xs font-medium text-muted-foreground hover:bg-muted roomy:min-h-touch"
            onclick={() => {
              showPreview = !showPreview;
            }}
          >
            {m.fsrs_create_preview()}
          </button>
        </div>

        <FsrsCardFields
          bind:front
          bind:back
          bind:tags
          cardKind={before.card.cardKind}
          clozeIndex={before.card.clozeIndex}
          {showPreview}
          onEdited={() => {
            problem = '';
          }}
        />

        {#if problem}
          <p class="text-xs text-destructive" role="alert" data-testid="fsrs-edit-error">
            {problem}
          </p>
        {/if}

        <Dialog.Footer>
          <Button
            type="button"
            variant="ghost"
            size="sm"
            class="roomy:min-h-touch"
            onclick={() => {
              open = false;
            }}
          >
            {m.shared_cancel()}
          </Button>
          <Button
            type="submit"
            size="sm"
            disabled={saving || !store.canUseFsrs}
            class="roomy:min-h-touch"
            data-testid="fsrs-edit-submit"
          >
            {m.fsrs_edit_submit()}
          </Button>
        </Dialog.Footer>
      </form>
    {/if}
  </Dialog.Content>
</Dialog.Root>
