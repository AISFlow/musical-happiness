<!--
  Rewording a flashcard in place: its front, its back and its tags, sent as what was changed
  alone. Its schedule, its lapses and its source stay as they are.
-->
<script lang="ts">
  import { tick, untrack } from 'svelte';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { FsrsStore } from '$lib/state/fsrs.svelte.ts';
  import type { FsrsCardView } from '$lib/state/fsrs-types.ts';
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

  /** The card as it was when the dialog opened. */
  let before = $state.raw<FsrsCardView>();
  let front = $state('');
  let back = $state('');
  /** The tags of the card not taken off, and those typed to add to them. */
  let kept = $state.raw<readonly string[]>([]);
  let added = $state('');
  let showPreview = $state(false);
  let saving = $state(false);
  let problem = $state('');

  const distinct = (tags: readonly string[]): string[] => [...new Set(tags)];

  $effect(() => {
    if (!open) return;
    untrack(() => {
      if (!card) return;
      before = card;
      ({ front, back } = card);
      kept = distinct(card.tags);
      added = '';
      showPreview = false;
      // A save under way is of the card open before this one.
      saving = false;
      problem = '';
    });
  });

  /**
   * What was changed of `from`. What was not touched is the card's own and is not sent: an
   * imported text may end in a space, where a typed one is trimmed.
   */
  function changes(from: FsrsCardView): { front?: string; back?: string; tags?: string[] } {
    const tags = distinct([...kept, ...readTags(added)]);
    const had = distinct(from.tags);
    const sameTags = tags.length === had.length && tags.every((tag) => had.includes(tag));
    return {
      ...(front !== from.front && front.trim() !== from.front && { front: front.trim() }),
      ...(back !== from.back && back.trim() !== from.back && { back: back.trim() }),
      ...(!sameTags && { tags }),
    };
  }

  async function submit(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    const from = before;
    if (!from || saving) return;
    const { cardKind, clozeIndex } = from;
    const patch = changes(from);
    problem = draftProblem({ cardKind, clozeIndex, ...patch }) ?? '';
    if (problem !== '') return;
    if (Object.keys(patch).length === 0) {
      open = false;
      return;
    }
    const focused = document.activeElement;
    saving = true;
    const saved = await store.patch(workspaceId, from.id, patch);
    // Opened anew meanwhile: neither the answer nor the end of the save is of what is shown.
    if (before !== from) return;
    saving = false;
    if (saved) {
      open = false;
      return;
    }
    problem = store.planBlocked ? m.fsrs_plan_readonly() : m.fsrs_edit_failed();
    // What has the focus loses it while it is disabled.
    await tick();
    if (open && focused instanceof HTMLElement) focused.focus();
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
          bind:tags={added}
          bind:kept
          disabled={saving}
          cardKind={before.cardKind}
          clozeIndex={before.clozeIndex}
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
