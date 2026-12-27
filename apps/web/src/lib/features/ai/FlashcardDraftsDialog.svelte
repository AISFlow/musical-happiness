<!--
  Flashcards the assistant drafted of a document, gone over and put in the reader's own
  deck in one go, each with the document as its source. They are the reader's alone:
  whoever reads the document may make them. A deck is one container's cards, or the
  reader's cards of no container; a diary is never one of them.
-->
<script lang="ts">
  import { onDestroy, onMount, untrack } from 'svelte';

  import { FSRS } from '$lib/api/contract-bounds.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { clozeIndicesOf, hasClozeSyntax } from '$lib/logic/fsrs-cloze.ts';
  import type { AiFlashcardDraft, AiTarget, Assistant } from '$lib/state/assistant.ts';
  import type { FsrsSourceAnchor } from '$lib/state/fsrs-types.ts';
  import { Textarea } from '$lib/ui/textarea/index.js';

  import {
    DraftRows,
    type AiDraftAsk,
    type AiDraftPlaces,
    type DraftRow,
  } from './draft-rows.svelte.ts';
  import DraftsDialog from './DraftsDialog.svelte';

  interface Props {
    open: boolean;
    assistant: Assistant;
    workspaceId: string;
    ask: AiDraftAsk;
    places: AiDraftPlaces;
  }

  let { open = $bindable(), assistant, workspaceId, ask, places }: Props = $props();

  const KINDS = ['cloze', 'qa'] as const;

  const uid = $props.id();
  const drafts = untrack(() => new DraftRows<AiFlashcardDraft>(places.workspace, workspaceId));
  const source = $derived(sourceOf(ask.target));
  const decks = $derived(
    places.workspace.containers.filter(
      ({ kind, isTemplate }) =>
        !isTemplate && (kind === 'board' || kind === 'wiki' || kind === 'course'),
    ),
  );
  /** The deck of the document's own container until another is chosen; empty for no container. */
  let chosen = $state<string>();
  const deckId = $derived.by(() => {
    const id = chosen ?? source?.containerId ?? '';
    return decks.some((deck) => deck.id === id) ? id : '';
  });
  let made = $state(false);
  const ready = $derived(drafts.picked.every((row) => wrongOf(row.value) === undefined));

  function sourceOf(target: AiTarget): FsrsSourceAnchor | null {
    switch (target.kind) {
      case 'card':
        return { kind: 'card', containerId: target.boardId, targetId: target.cardId };
      case 'page':
        return { kind: 'wiki', containerId: target.wikiId, targetId: target.pageId };
      case 'unit':
        return { kind: 'unit', containerId: target.courseId, targetId: target.unitId };
      case 'journal_entry':
        return null;
    }
  }

  /** What keeps a card from being made as it stands. */
  function wrongOf({ kind, front, back }: AiFlashcardDraft): string | undefined {
    if (front.trim() === '') return m.fsrs_create_error_front();
    if (kind === 'cloze' && !hasClozeSyntax(front)) {
      return m.fsrs_create_error_cloze({ syntax: '{{c1::…}}' });
    }
    return kind === 'qa' && back.trim() === '' ? m.fsrs_create_error_back() : undefined;
  }

  function draw(): void {
    void drafts.ask(async (signal) => {
      const request = { ...ask, action: 'draft_flashcards' } as const;
      const answer = await assistant.suggest(workspaceId, request, () => undefined, signal);
      const items = answer.drafts?.kind === 'flashcards' ? answer.drafts.items : [];
      return { items, truncated: answer.truncated };
    });
  }

  async function make(): Promise<void> {
    if (!ready) return;
    const deckContainerId = deckId || null;
    made = true;
    await drafts.make(async ({ kind, front, back }) => {
      const api = await places.workspace.backend.fsrs?.();
      if (!api) throw new Error('a workspace without flashcards');
      await api.createCard(workspaceId, {
        cardKind: kind,
        // The deletion asked for: the first the front has, as `c1` need not be one of them.
        ...(kind === 'cloze' ? { clozeIndex: clozeIndicesOf(front)[0] ?? 1 } : {}),
        front: front.trim(),
        back: back.trim(),
        deckContainerId,
        source,
      });
    });
  }

  onMount(() => {
    // Closed while its code was loading: nothing is asked for nobody.
    if (open) draw();
  });
  onDestroy(() => {
    drafts.dispose();
  });
</script>

<DraftsDialog
  bind:open
  testId="ai-flashcards-dialog"
  title={m.ai_cards_title()}
  {drafts}
  empty={m.ai_cards_empty()}
  excerpt={ask.excerpt !== undefined}
  {ready}
  makeLabel={(count: number) => m.ai_cards_make({ count })}
  onAsk={draw}
  onMake={() => void make()}
  destination={made ? 'review' : undefined}
  destinationLabel={m.ai_cards_open_review()}
  {places}
>
  {#snippet row(draft: DraftRow<AiFlashcardDraft>)}
    {@const locked = drafts.making !== undefined}
    {@const wrong = draft.checked ? wrongOf(draft.value) : undefined}
    <div class="flex items-center gap-1.5" role="group" aria-label={m.ai_cards_kind()}>
      {#each KINDS as kind (kind)}
        <button
          type="button"
          aria-pressed={draft.value.kind === kind}
          disabled={locked}
          data-testid="ai-card-kind-{kind}"
          class={[
            'min-h-8 rounded-md border px-3 text-xs font-medium transition-colors roomy:min-h-touch',
            draft.value.kind === kind
              ? 'border-foreground bg-foreground text-background'
              : 'border-border bg-background text-muted-foreground hover:bg-muted',
          ]}
          onclick={() => {
            draft.value.kind = kind;
          }}
        >
          {kind === 'cloze' ? m.fsrs_kind_cloze() : m.fsrs_kind_qa()}
        </button>
      {/each}
    </div>
    <Textarea
      bind:value={draft.value.front}
      rows={2}
      maxlength={FSRS.cardTextMaxChars}
      disabled={locked}
      aria-label={m.fsrs_create_front()}
      aria-invalid={wrong !== undefined}
      class="min-h-12"
      data-testid="ai-card-front"
    />
    <Textarea
      bind:value={draft.value.back}
      rows={1}
      maxlength={FSRS.cardTextMaxChars}
      disabled={locked}
      placeholder={m.fsrs_create_back_placeholder()}
      aria-label={m.fsrs_create_back()}
      class="min-h-12"
      data-testid="ai-card-back"
    />
    {#if wrong}<p class="text-xs text-destructive">{wrong}</p>{/if}
  {/snippet}
  {#snippet place()}
    <label class="grid min-w-0 gap-1 text-sm" for="{uid}-deck">{m.ai_cards_deck()}</label>
    <select
      id="{uid}-deck"
      class="min-h-touch w-full min-w-0 rounded-lg border border-input-border bg-transparent px-2.5 text-base fine:md:text-sm"
      value={deckId}
      disabled={drafts.making !== undefined}
      data-testid="ai-cards-deck"
      onchange={(event) => {
        chosen = event.currentTarget.value;
      }}
    >
      <option value="">{m.ai_cards_deck_default()}</option>
      {#each decks as deck (deck.id)}
        <option value={deck.id}>{deck.title.trim() || m.ai_cards_deck_untitled()}</option>
      {/each}
    </select>
  {/snippet}
</DraftsDialog>
