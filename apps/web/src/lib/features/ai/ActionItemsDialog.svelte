<!--
  Action items the assistant found in a document, gone over and made cards of a board in
  one go. The due day of one goes in the board's date property; where the board has none,
  into the card's body, so that it is not lost. Boards the reader may edit are offered, and
  no other kind of container (`editableContainers`).
-->
<script lang="ts">
  import { onDestroy, onMount, untrack } from 'svelte';

  import { AI } from '$lib/api/contract-bounds.ts';
  import type { DocNode } from '$lib/editor/schema.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { cardValues, EMPTY_DRAFT, noteLines } from '$lib/logic/command-palette-create.ts';
  import { duePropertyOf } from '$lib/logic/recurrence.ts';
  import type { Container } from '$lib/logic/wire.ts';
  import type { Assistant } from '$lib/state/assistant.ts';
  import { Input } from '$lib/ui/input/index.js';
  import { Textarea } from '$lib/ui/textarea/index.js';

  import {
    DraftRows,
    type AiDraftAsk,
    type AiDraftPlaces,
    type DraftRow,
  } from './draft-rows.svelte.ts';
  import DraftsDialog from './DraftsDialog.svelte';
  import { editableContainers } from './editable-containers.ts';

  interface Props {
    open: boolean;
    assistant: Assistant;
    workspaceId: string;
    ask: AiDraftAsk;
    places: AiDraftPlaces;
  }

  let { open = $bindable(), assistant, workspaceId, ask, places }: Props = $props();

  interface ActionDraft {
    title: string;
    notes: string;
    /** `YYYY-MM-DD`, or empty. */
    dueDate: string;
  }

  const uid = $props.id();
  const drafts = untrack(() => new DraftRows<ActionDraft>(places.workspace, workspaceId));
  let boards = $state.raw<readonly Container[]>();
  let boardsFailed = $state(false);
  let chosen = $state('');
  let madeOn = $state.raw<Container>();

  /** The board the document is on comes first; else the first there is. */
  const board = $derived.by(() => {
    const here = ask.target.kind === 'card' ? ask.target.boardId : '';
    const id = chosen || here;
    const found = boards?.find((one) => one.id === id) ?? boards?.[0];
    // As the workspace has it now: its properties may have changed since it was listed.
    return places.workspace.containers.find((one) => one.id === found?.id) ?? found;
  });
  const undated = $derived(
    board !== undefined &&
      duePropertyOf(board) === undefined &&
      drafts.picked.some((row) => row.value.dueDate !== ''),
  );
  const ready = $derived(
    board !== undefined && drafts.picked.every((row) => row.value.title.trim() !== ''),
  );

  function draw(): void {
    void drafts.ask(async (signal) => {
      const request = { ...ask, action: 'extract_actions' } as const;
      const answer = await assistant.suggest(workspaceId, request, () => undefined, signal);
      const items = answer.drafts?.kind === 'action_items' ? answer.drafts.items : [];
      return {
        items: items.map(({ title, notes, dueDate }) => ({
          title,
          notes: notes ?? '',
          dueDate: dueDate ?? '',
        })),
        truncated: answer.truncated,
      };
    });
  }

  async function loadBoards(): Promise<void> {
    boardsFailed = false;
    try {
      boards = await editableContainers(places.workspace, 'board');
    } catch {
      boardsFailed = true;
    }
  }

  function bodyOf(draft: ActionDraft, on: Container): DocNode | null {
    const lines = noteLines(draft.notes);
    if (draft.dueDate !== '' && duePropertyOf(on) === undefined) {
      lines.unshift(m.ai_actions_due_line({ date: draft.dueDate }));
    }
    if (lines.length === 0) return null;
    const content = lines.map((text) => ({
      type: 'paragraph',
      content: [{ type: 'text', text }],
    }));
    return { type: 'doc', content };
  }

  async function make(): Promise<void> {
    const on = board;
    if (!on || !ready) return;
    madeOn = on;
    await drafts.make((draft) => {
      const body = bodyOf(draft, on);
      return places.workspace.backend.createCard(on.id, {
        title: draft.title.trim(),
        properties: cardValues(on, { ...EMPTY_DRAFT, date: draft.dueDate }),
        ...(body ? { body } : {}),
      });
    });
  }

  onMount(() => {
    // Closed while its code was loading: nothing is asked for nobody.
    if (!open) return;
    draw();
    void loadBoards();
  });
  onDestroy(() => {
    drafts.dispose();
  });
</script>

<DraftsDialog
  bind:open
  testId="ai-action-items-dialog"
  title={m.ai_actions_title()}
  {drafts}
  empty={m.ai_actions_empty()}
  excerpt={ask.excerpt !== undefined}
  {ready}
  makeLabel={(count: number) => m.ai_actions_make({ count })}
  onAsk={draw}
  onMake={() => void make()}
  destination={madeOn}
  destinationLabel={m.ai_actions_open_board()}
  {places}
>
  {#snippet row(draft: DraftRow<ActionDraft>)}
    {@const locked = drafts.making !== undefined}
    <Input
      bind:value={draft.value.title}
      maxlength={AI.actionItemTitleMaxChars}
      disabled={locked}
      aria-label={m.ai_actions_item_title()}
      aria-invalid={draft.checked && draft.value.title.trim() === ''}
      data-testid="ai-action-title"
    />
    <Textarea
      bind:value={draft.value.notes}
      rows={1}
      maxlength={AI.actionItemNotesMaxChars}
      disabled={locked}
      placeholder={m.ai_actions_item_notes()}
      aria-label={m.ai_actions_item_notes()}
      class="min-h-12"
    />
    <label class="flex items-center gap-2 text-xs text-muted-foreground">
      <span class="shrink-0">{m.ai_actions_item_due()}</span>
      <Input
        type="date"
        bind:value={draft.value.dueDate}
        disabled={locked}
        data-testid="ai-action-due"
      />
    </label>
  {/snippet}
  {#snippet place()}
    {#if boardsFailed}
      <p class="text-sm text-destructive" role="alert">
        {m.ai_drafts_places_failed()}
        <button type="button" class="underline" onclick={() => void loadBoards()}>
          {m.app_retry()}
        </button>
      </p>
    {:else if boards?.length === 0}
      <p class="text-sm text-muted-foreground" data-testid="ai-actions-no-board">
        {m.ai_actions_no_board()}
      </p>
    {:else}
      <label class="grid min-w-0 gap-1 text-sm" for="{uid}-board">{m.ai_actions_board()}</label>
      <select
        id="{uid}-board"
        class="min-h-touch w-full min-w-0 rounded-lg border border-input-border bg-transparent px-2.5 text-base fine:md:text-sm"
        value={board?.id ?? ''}
        disabled={boards === undefined || drafts.making !== undefined}
        data-testid="ai-actions-board"
        onchange={(event) => {
          chosen = event.currentTarget.value;
        }}
      >
        {#each boards ?? [] as one (one.id)}
          <option value={one.id}>{one.title.trim() || m['Sidebar.untitled-board']()}</option>
        {/each}
      </select>
      {#if undated}
        <p class="text-xs text-muted-foreground">{m.ai_actions_no_date()}</p>
      {/if}
    {/if}
  {/snippet}
</DraftsDialog>
