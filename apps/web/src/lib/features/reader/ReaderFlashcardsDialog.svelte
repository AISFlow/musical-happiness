<!--
  Flashcards drafted of the highlights of an article, one of each, gone over and put in the
  reader's own deck in one go: a question the passage answers, or the passage with words of
  it hidden. They are the reader's alone, so whoever reads the article may make them. A deck
  is one container's cards, or the reader's of no container; a diary is never one of them.
-->
<script lang="ts">
  import { onDestroy, onMount, untrack } from 'svelte';

  import { FSRS } from '$lib/api/contract-bounds.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import {
    cardSource,
    clozeCard,
    hideWords,
    qaCard,
    type Section,
  } from '$lib/logic/reader-flashcards.ts';
  import type { ContainerKind } from '$lib/logic/wire.ts';
  import { problemLine } from '$lib/state/problem-line.ts';
  import type { ReaderHighlight, ReaderItem } from '$lib/state/reader-types.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';
  import { Checkbox } from '$lib/ui/checkbox/index.js';
  import { Textarea } from '$lib/ui/textarea/index.js';

  import ReaderDialog from './ReaderDialog.svelte';
  import {
    CARD_KINDS,
    CardDrafts,
    wrongOf,
    type CardDraft,
    type CardKind,
  } from './reader-cards.svelte.ts';
  import { answerLost, readerProblem } from './reader-problem.ts';
  import type { ReaderStore } from './reader-store.svelte.ts';

  interface Props {
    open: boolean;
    workspace: Workspace;
    store: ReaderStore;
    item: ReaderItem;
    /** The highlights shown as this was opened, in the order of the text. */
    highlights: readonly ReaderHighlight[];
    /** The headings of the article: what a passage without a note is asked by. */
    sections: readonly Section[];
  }

  let { open = $bindable(), workspace, store, item, highlights, sections }: Props = $props();

  const DECKS: readonly ContainerKind[] = ['course', 'board', 'wiki'];
  const WRONG = {
    front: m.fsrs_create_error_front,
    cloze: () => m.fsrs_create_error_cloze({ syntax: '{{c1::…}}' }),
    back: m.fsrs_create_error_back,
    long: () => m.reader_cards_long({ max: FSRS.cardTextMaxChars }),
  };

  const uid = $props.id();
  let gone = false;
  const drafts = untrack(
    () =>
      new CardDrafts(workspace, store.workspaceId, highlights.map(draftOf), () => gone || !open),
  );
  const decks = $derived(
    workspace.containers.filter(
      ({ kind, isTemplate, workspaceId }) =>
        DECKS.includes(kind) && !isTemplate && workspaceId === store.workspaceId,
    ),
  );
  let chosen = $state('');
  const deckId = $derived(decks.some(({ id }) => id === chosen) ? chosen : '');
  /** Whether the plan of the workspace has flashcards; not known until it says. */
  let allowed = $state<boolean>();
  let problem = $state('');
  /** The fields the words to hide are chosen in; never shown. */
  const fronts: Record<string, HTMLTextAreaElement | null> = {};
  const all = $derived(drafts.fresh.length > 0 && drafts.fresh.every(({ checked }) => checked));

  function draftOf(highlight: ReaderHighlight): CardDraft {
    return {
      id: highlight.id,
      texts: { qa: qaCard(item, highlight, sections), cloze: clozeCard(item, highlight) },
      source: cardSource(item.id, highlight),
      had: highlight.fsrsCardId !== null,
    };
  }

  async function askPlan(): Promise<void> {
    problem = '';
    try {
      const api = await workspace.backend.fsrs?.();
      allowed = (await api?.listCards(store.workspaceId, { limit: 1 }))?.canUseFsrs ?? false;
    } catch (error) {
      if (!workspace.ends(error)) problem = readerProblem(error);
    }
  }

  function hide({ id, texts }: CardDraft): void {
    const field = fronts[id];
    if (field) {
      texts.cloze.front = hideWords(texts.cloze.front, field.selectionStart, field.selectionEnd);
    }
  }

  /**
   * Saves one card. That of the reader's own highlight is made of the highlight, which is then
   * known to have it and never gets a second; another's highlight only names the card's source.
   */
  async function save(kind: CardKind, draft: CardDraft, deck: string | null): Promise<boolean> {
    const { front, back } = draft.texts[kind];
    const text = { front: front.trim(), back: back.trim(), deckContainerId: deck };
    const highlight = highlights.find(({ id }) => id === draft.id);
    if (highlight?.mine) return store.highlighting.saveCard(highlight, kind, text);
    const api = await workspace.backend.fsrs?.();
    if (!api) throw new Error('a workspace without flashcards');
    const { source } = draft;
    await api.createCard(store.workspaceId, { cardKind: kind, clozeIndex: 1, ...text, source });
    return true;
  }

  async function make(): Promise<void> {
    const deck = deckId || null;
    const made = await drafts.make((kind, draft) => save(kind, draft, deck), deck !== null);
    // A card left out may still hold what was written, or a refusal not seen to its end.
    const done = made && !drafts.holds();
    if (drafts.made > 0 && (done || gone || !open)) {
      store.say(m.reader_cards_made({ count: drafts.made }));
    }
    if (done && !gone) open = false;
  }

  /** What is said under a card that was refused. */
  const refusedLine = (refusal: unknown): string =>
    answerLost(refusal) ? m.ai_drafts_answer_lost() : problemLine(refusal, m.ai_drafts_not_made);

  onMount(() => {
    if (open) void askPlan();
  });
  onDestroy(() => {
    gone = true;
  });
</script>

{#snippet kindChoice()}
  <div class="flex items-center gap-1.5" role="group" aria-label={m.ai_cards_kind()}>
    {#each CARD_KINDS as kind (kind)}
      <button
        type="button"
        aria-pressed={drafts.kind === kind}
        disabled={drafts.making}
        data-testid="reader-cards-kind-{kind}"
        class={[
          'min-h-8 rounded-md border px-3 text-xs font-medium transition-colors roomy:min-h-touch',
          drafts.kind === kind
            ? 'border-foreground bg-foreground text-background'
            : 'border-border bg-background text-muted-foreground hover:bg-muted',
        ]}
        onclick={() => {
          drafts.kind = kind;
        }}
      >
        {kind === 'cloze' ? m.fsrs_kind_cloze() : m.fsrs_kind_qa()}
      </button>
    {/each}
  </div>
{/snippet}

{#snippet fields(draft: CardDrafts['rows'][number])}
  {@const text = draft.texts[drafts.kind]}
  {@const wrong = draft.checked ? wrongOf(drafts.kind, text) : undefined}
  {#if draft.had || draft.kept}
    <p class="text-xs text-muted-foreground" role="status" data-testid="reader-card-had">
      {draft.kept ? m.reader_notice_card_kept() : m.reader_card_exists()}
    </p>
  {/if}
  <Textarea
    bind:ref={
      () => fronts[draft.id] ?? null,
      (field: HTMLTextAreaElement | null) => {
        fronts[draft.id] = field;
      }
    }
    bind:value={text.front}
    rows={2}
    maxlength={FSRS.cardTextMaxChars}
    disabled={drafts.making}
    aria-label={m.fsrs_create_front()}
    aria-invalid={wrong !== undefined}
    class="min-h-12"
    data-testid="reader-card-front"
  />
  {#if drafts.kind === 'cloze'}
    <Button
      variant="outline"
      size="sm"
      class="self-start roomy:min-h-touch"
      disabled={drafts.making}
      data-testid="reader-card-hide"
      onclick={() => {
        hide(draft);
      }}
    >
      {m.reader_cards_hide()}
    </Button>
  {/if}
  <Textarea
    bind:value={text.back}
    rows={1}
    maxlength={FSRS.cardTextMaxChars}
    disabled={drafts.making}
    aria-label={m.fsrs_create_back()}
    class="min-h-12"
    data-testid="reader-card-back"
  />
  {#if wrong}<p class="text-xs text-destructive">{WRONG[wrong]()}</p>{/if}
  {#if draft.refusal}
    <p class="text-xs text-destructive" role="alert" data-testid="reader-card-refused">
      {refusedLine(draft.refusal)}
    </p>
  {/if}
{/snippet}

<ReaderDialog
  bind:open
  testId="reader-cards-dialog"
  title={m.reader_cards_open()}
  description={m.reader_cards_hint()}
  holds={() => drafts.holds()}
>
  {#if allowed === false}
    <p class="py-4 text-sm" role="status" data-testid="reader-cards-plan">
      {m.fsrs_plan_readonly()}
    </p>
  {:else}
    <div class="flex flex-wrap items-center justify-between gap-2">
      {@render kindChoice()}
      <label class="flex min-h-8 items-center gap-3 text-sm roomy:min-h-touch">
        <Checkbox
          checked={all}
          indeterminate={!all && drafts.picked.length > 0}
          disabled={drafts.making || drafts.fresh.length === 0}
          onCheckedChange={(checked: boolean) => {
            for (const row of drafts.fresh) row.checked = checked;
          }}
        />
        {m.ai_drafts_all()}
      </label>
    </div>
    <ul class="flex min-h-0 flex-1 flex-col gap-3 overflow-y-auto overscroll-contain pr-0.5">
      {#each drafts.rows as draft, index (draft.id)}
        <li
          class="flex items-start gap-2 rounded-lg border p-2.5 text-sm"
          data-testid="reader-card-draft"
        >
          <Checkbox
            bind:checked={draft.checked}
            disabled={drafts.making}
            aria-label={m.ai_drafts_pick({ number: index + 1 })}
            class="mt-1"
          />
          <div class="flex min-w-0 flex-1 flex-col gap-2">{@render fields(draft)}</div>
        </li>
      {/each}
    </ul>
    <label class="grid min-w-0 gap-1 text-sm" for="{uid}-deck">{m.ai_cards_deck()}</label>
    <select
      id="{uid}-deck"
      class="min-h-touch w-full min-w-0 rounded-lg border border-input-border bg-transparent px-2.5 text-base fine:md:text-sm"
      value={deckId}
      disabled={drafts.making}
      data-testid="reader-cards-deck"
      onchange={(event) => {
        chosen = event.currentTarget.value;
      }}
    >
      <option value="">{m.ai_cards_deck_default()}</option>
      {#each decks as deck (deck.id)}
        <option value={deck.id}>{deck.title.trim() || m.ai_cards_deck_untitled()}</option>
      {/each}
    </select>
  {/if}
  {#if problem}
    <p class="text-sm text-destructive" role="alert" data-testid="reader-cards-problem">
      {problem}
    </p>
  {/if}
  {#snippet footer()}
    <span class="text-sm" role="status">
      {#if drafts.made > 0}{m.reader_cards_made({ count: drafts.made })}{/if}
    </span>
    {#if problem}
      <Button size="sm" class="roomy:min-h-touch" onclick={() => void askPlan()}>
        {m.app_retry()}
      </Button>
    {:else if allowed !== false}
      <Button
        size="sm"
        class="roomy:min-h-touch"
        disabled={!allowed || drafts.making || !drafts.ready}
        aria-busy={drafts.making ? true : undefined}
        data-testid="reader-cards-make"
        onclick={() => void make()}
      >
        {m.ai_cards_make({ count: drafts.picked.length })}
      </Button>
    {/if}
  {/snippet}
</ReaderDialog>
