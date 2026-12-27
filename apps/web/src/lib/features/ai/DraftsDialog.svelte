<!--
  The frame of the dialogs that go over what the assistant drafted
  (`ActionItemsDialog`, `FlashcardDraftsDialog`): asking and its failure, the drafts with a
  tick each, where they go, and making the ticked ones with what came of it. Everything a
  model wrote is the value of a field, never HTML. With drafts in it, it does not close by a
  press beside it, and asks before what was changed or refused is lost.
-->
<script lang="ts" generics="T extends object">
  import SparklesIcon from '@lucide/svelte/icons/sparkles';
  import SquareIcon from '@lucide/svelte/icons/square';
  import XIcon from '@lucide/svelte/icons/x';
  import { tick, type Snippet } from 'svelte';

  import { provideCloseGuard } from '$lib/components/close-guard/close-guard.svelte.ts';
  import CloseGuardDialog from '$lib/components/close-guard/CloseGuardDialog.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { page } from '$lib/layout/room.svelte.ts';
  import { problemLine } from '$lib/state/problem-line.ts';
  import { Button } from '$lib/ui/button/index.js';
  import { Checkbox } from '$lib/ui/checkbox/index.js';
  import * as Dialog from '$lib/ui/dialog/index.js';

  import { answerLost } from './ai-problem.ts';
  import type {
    AiDraftPlaces,
    DraftDestination,
    DraftRow,
    DraftRows,
  } from './draft-rows.svelte.ts';

  interface Props {
    open: boolean;
    testId: string;
    title: string;
    drafts: DraftRows<T>;
    /** What is said where the document has nothing of the kind. */
    empty: string;
    /** Whether what was asked about is a part of the body the reader picked. */
    excerpt: boolean;
    /** Whether what is ticked can be made: there is a place, and no field is wrong. */
    ready: boolean;
    makeLabel: (count: number) => string;
    onAsk: () => void;
    onMake: () => void;
    /** The fields of one draft. */
    row: Snippet<[DraftRow<T>]>;
    /** Where the drafts go. */
    place: Snippet;
    /** Where what the last run made is, once there was one. */
    destination: DraftDestination | undefined;
    destinationLabel: string;
    places: AiDraftPlaces;
  }

  let {
    open = $bindable(),
    testId,
    title,
    drafts,
    empty,
    excerpt,
    ready,
    makeLabel,
    onAsk,
    onMake,
    row,
    place,
    destination,
    destinationLabel,
    places,
  }: Props = $props();

  const compact = $derived(page.stage === 'compact');
  const count = $derived(drafts.picked.length);
  const all = $derived(count > 0 && count === drafts.rows.length);

  /** Closed, nothing is waited for any more, and no draft after the one being made is made. */
  function close(): void {
    drafts.dispose();
    open = false;
  }

  const guard = provideCloseGuard(() => open, close);
  guard.hold(() => (drafts.holds() ? 'unsaved' : undefined));

  async function go(to: DraftDestination): Promise<void> {
    close();
    await tick();
    places.go(to);
  }
</script>

<Dialog.Root
  bind:open={
    () => open,
    (next: boolean) => {
      if (next) open = true;
      else close();
    }
  }
>
  <Dialog.Content
    data-testid={testId}
    data-compact={compact}
    showCloseButton={false}
    onEscapeKeydown={(event: KeyboardEvent) => {
      guard.intercept(event, close);
    }}
    interactOutsideBehavior={drafts.rows.length > 0 ? 'ignore' : 'close'}
    class={[
      'flex flex-col gap-3 p-4',
      compact
        ? 'inset-0 h-[calc(100dvh-var(--keyboard))] max-w-none translate-x-0 translate-y-0 rounded-none pt-[calc(var(--safe-top)+0.75rem)] pr-[calc(var(--safe-right)+0.75rem)] pb-(--safe-bottom) pl-[calc(var(--safe-left)+0.75rem)] ring-0 sm:max-w-none'
        : 'top-[12dvh] max-h-[76dvh] translate-y-0 sm:max-w-2xl',
    ]}
  >
    <div class="flex items-start justify-between gap-2">
      <div class="min-w-0">
        <Dialog.Title class="flex items-center gap-1.5 text-base font-semibold">
          <SparklesIcon class="size-4 shrink-0 text-primary" aria-hidden="true" />
          <span>{title}</span>
        </Dialog.Title>
        <Dialog.Description class="mt-0.5 text-xs text-muted-foreground">
          {excerpt ? m.ai_drafts_of_excerpt() : m.ai_drafts_of_whole()}
        </Dialog.Description>
      </div>
      <Button
        variant="ghost"
        size="icon"
        class="shrink-0 roomy:size-touch"
        onclick={() => {
          guard.close(close);
        }}
      >
        <XIcon aria-hidden="true" />
        <span class="sr-only">{m.ui_close()}</span>
      </Button>
    </div>

    {#if drafts.asking}
      <p
        class="rounded-lg border bg-muted/40 p-3 text-sm text-muted-foreground"
        role="status"
        aria-busy="true"
        data-testid="ai-drafts-asking"
      >
        {m.ai_drafts_asking()}
      </p>
      <Button
        variant="outline"
        size="sm"
        class="self-start roomy:min-h-touch"
        onclick={() => {
          drafts.stop();
        }}
      >
        <SquareIcon class="size-3 fill-current" aria-hidden="true" />
        {m.ai_assist_stop()}
      </Button>
    {:else if drafts.rows.length > 0}
      <div class="flex items-center justify-between gap-2 text-xs text-muted-foreground">
        <label class="flex min-h-8 items-center gap-3 text-sm roomy:min-h-touch">
          <Checkbox
            checked={all}
            indeterminate={count > 0 && !all}
            disabled={drafts.making !== undefined}
            data-testid="ai-drafts-all"
            onCheckedChange={(checked: boolean) => {
              drafts.pickAll(checked);
            }}
          />
          {m.ai_drafts_all()}
        </label>
        <span>{m.ai_drafts_picked({ count, total: drafts.rows.length })}</span>
      </div>
      <ul
        class="flex min-h-0 flex-1 flex-col gap-3 overflow-y-auto overscroll-contain pr-0.5"
        data-testid="ai-drafts-rows"
      >
        {#each drafts.rows as draft (draft.id)}
          <li class="flex items-start gap-2 rounded-lg border p-2.5 text-sm">
            <Checkbox
              bind:checked={draft.checked}
              disabled={drafts.making !== undefined}
              aria-label={m.ai_drafts_pick({ number: draft.id + 1 })}
              class="mt-1"
            />
            <div class="flex min-w-0 flex-1 flex-col gap-2">
              {@render row(draft)}
              {#if draft.refusal}
                <p class="text-xs text-destructive" role="alert">
                  {answerLost(draft.refusal)
                    ? m.ai_drafts_answer_lost()
                    : problemLine(draft.refusal, m.ai_drafts_not_made)}
                </p>
              {/if}
            </div>
          </li>
        {/each}
      </ul>
      {#if drafts.truncated}
        <p class="text-xs text-muted-foreground">{m.ai_drafts_truncated()}</p>
      {/if}
      {@render place()}
    {:else if drafts.problem}
      <p class="text-sm text-destructive" role="alert" data-testid="ai-drafts-problem">
        {drafts.problem}
      </p>
    {:else if drafts.answered && !drafts.last}
      <p class="px-1 py-4 text-sm text-muted-foreground" data-testid="ai-drafts-empty">{empty}</p>
    {/if}

    <div
      class={['flex flex-wrap items-center justify-between gap-2 border-t pt-2', compact && 'pb-3']}
    >
      <div class="flex items-center gap-2 text-sm" role="status" data-testid="ai-drafts-made">
        {#if drafts.last}
          <span>
            {drafts.last.left > 0
              ? m.ai_drafts_made_partly({ made: drafts.last.made, left: drafts.last.left })
              : m.ai_drafts_made({ made: drafts.last.made })}
          </span>
          {#if drafts.last.made > 0 && destination}
            <a
              href={places.hrefOf(destination)}
              class="font-medium underline underline-offset-2"
              data-testid="ai-drafts-go"
              onclick={(event) => {
                if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
                event.preventDefault();
                guard.close(() => void go(destination));
              }}
            >
              {destinationLabel}
            </a>
          {/if}
        {/if}
      </div>
      {#if drafts.rows.length > 0}
        <Button
          size="sm"
          class="roomy:min-h-touch"
          disabled={drafts.making !== undefined || count === 0 || !ready}
          aria-busy={drafts.making ? true : undefined}
          data-testid="ai-drafts-make"
          onclick={onMake}
        >
          {drafts.making ? m.ai_drafts_making(drafts.making) : makeLabel(count)}
        </Button>
      {:else if !drafts.asking && !drafts.last}
        <Button
          variant="outline"
          size="sm"
          class="roomy:min-h-touch"
          data-testid="ai-drafts-again"
          onclick={onAsk}
        >
          {m.ai_drafts_again()}
        </Button>
      {/if}
    </div>
  </Dialog.Content>
</Dialog.Root>

<CloseGuardDialog {guard} />
