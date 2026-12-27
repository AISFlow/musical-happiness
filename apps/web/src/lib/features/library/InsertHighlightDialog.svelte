<!--
  Puts the quote of an annotation, with its page and its source, into a page of a wiki or the
  response of an R&R item (quote-targets.ts says which there are, that a diary is none, and
  whether the paper's key may cite it there). The place chosen stays chosen while the
  paper's annotations are gone through, so the next quote is one press more.

  A quote on its way goes on when the dialog is closed, as what it was and to where it was
  sent. What came of it is said here while the dialog is still open for it, else beside the
  annotations (`onSaid`); and once those are left too, by the workspace, where it failed.
-->
<script lang="ts">
  import { onDestroy, untrack } from 'svelte';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { citationOf } from '$lib/logic/citation-export.ts';
  import { foldCase } from '$lib/logic/text.ts';
  import type { LibraryAnnotation, LibraryItemView } from '$lib/state/library-types.ts';
  import { BackendError } from '$lib/state/problems.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';
  import * as Dialog from '$lib/ui/dialog/index.js';

  import type { Appended } from './append-to-body.ts';
  import { citedQuote } from './cited-quote.ts';
  import {
    sourceIn,
    targetContainers,
    targetsIn,
    writesIn,
    type QuoteTarget,
    type TargetKind,
  } from './quote-targets.ts';

  interface Props {
    open: boolean;
    workspace: Workspace;
    paper: LibraryItemView;
    annotation: LibraryAnnotation;
    onSaid: (text: string) => void;
  }

  let { open = $bindable(), workspace, paper, annotation, onSaid }: Props = $props();

  /** The most places listed at once: the others are found by searching. */
  const LISTED = 50;
  const FIELD =
    'min-h-9 w-full min-w-0 rounded-md border border-input-border bg-background px-2 text-base text-foreground fine:md:text-sm roomy:min-h-touch';
  const KINDS: Record<TargetKind, { name: () => string; container: () => string }> = {
    page: { name: m.library_insert_page, container: m.library_insert_wiki },
    response: { name: m.library_insert_response, container: m.library_insert_board },
  };

  const uid = $props.id();
  let kind = $state<TargetKind>('page');
  let chosenContainer = $state('');
  let targetId = $state('');
  let search = $state('');
  /** The places last read, with what they are of: a quote goes to both or to neither. */
  let read = $state.raw<{
    readonly kind: TargetKind;
    readonly containerId: string;
    readonly targets: readonly QuoteTarget[];
  }>({ kind: 'page', containerId: '', targets: [] });
  let status = $state<'reading' | 'ready' | 'failed' | 'read-only'>('reading');
  let busy = $state(false);
  let problem = $state('');

  /** How the quote tells its source; undefined until it is known whether its key may. */
  let source = $state<string>();

  const quote = $derived(citedQuote(annotation, paper, source ?? ''));
  const containers = $derived(targetContainers(workspace, kind));
  const containerId = $derived(
    (containers.find(({ id }) => id === chosenContainer) ?? containers[0])?.id,
  );
  const matching = $derived.by(() => {
    const wanted = foldCase(search.trim());
    return wanted
      ? read.targets.filter(({ label }) => foldCase(label).includes(wanted))
      : read.targets;
  });
  const listed = $derived(matching.slice(0, LISTED));
  /** The place chosen, while it is among those shown. */
  const target = $derived(listed.find(({ id }) => id === targetId));

  /** Raised as the dialog is closed: what was begun in an opening before is not this one's. */
  let opening = 0;
  $effect(() => {
    if (!open) return;
    return () => {
      opening += 1;
    };
  });
  let isGone = false;
  onDestroy(() => {
    isGone = true;
  });

  $effect(() => {
    if (!open) return;
    const [asked, stop] = [paper, new AbortController()];
    source = undefined;
    void untrack(() => sourceIn(workspace, asked, stop.signal)).then((found) => {
      if (!stop.signal.aborted) source = found;
    });
    return () => {
      stop.abort();
    };
  });

  /** The last reading; stopped, its answer comes too late. */
  let reading: AbortController | undefined;
  function readTargets(): void {
    reading?.abort();
    const { signal } = (reading = new AbortController());
    const container = containers.find(({ id }) => id === containerId);
    if (!container) return;
    const of = { kind, containerId: container.id };
    status = 'reading';
    problem = '';
    Promise.all([
      writesIn(workspace, container.id),
      targetsIn(workspace, container, kind, signal),
    ]).then(
      ([writes, targets]) => {
        if (signal.aborted) return;
        read = { ...of, targets };
        status = writes === 'no' ? 'read-only' : 'ready';
      },
      () => {
        if (!signal.aborted) status = 'failed';
      },
    );
  }
  // Read by what they are of, not whenever the workspace tells of its containers again.
  $effect(() => {
    if (!open || containerId === undefined) return;
    untrack(readTargets);
    return () => reading?.abort();
  });
  const canInsert = $derived(
    !busy && status === 'ready' && containerId !== undefined && source !== undefined,
  );

  function outcome(came: Appended, title: string): string {
    switch (came) {
      case 'saved':
        return m.library_insert_done({ title });
      case 'read-only':
        return m.library_insert_read_only();
      case 'too-large':
        return m.library_insert_too_large();
      case 'unsure':
        return m.library_insert_unsure({ title });
      case 'unreachable':
        return m.library_insert_unreachable();
    }
  }

  async function insert(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    if (!target || !canInsert) return;
    // All of it as it is now: the dialog may be of another quote and place before this is put.
    const [begun, space, spaceId, blocks] = [opening, workspace, workspace.info?.id, quote];
    const place = { kind: read.kind, containerId: read.containerId, blockId: target.id };
    const title = target.label || m.library_insert_untitled();
    busy = true;
    problem = '';
    let [came, error]: [Appended, unknown] = ['unreachable', undefined];
    try {
      const { insertQuote } = await import('./append-to-body.ts');
      came = await insertQuote(space, place, blocks);
    } catch (refused) {
      // Refused, or not reached, before anything was written.
      error = refused;
    }
    busy = false;
    const isHere = !isGone && open && opening === begun;
    const isLeft = space.entered !== 'ready' || space.info?.id !== spaceId;
    // The line beside the annotations may be hidden, or behind the dialog of the next quote:
    // a failure that its own dialog cannot tell is told above them all. Of a quote that may
    // be there or not that is said as of a request without an answer.
    if (!isHere && came !== 'saved' && !isLeft) {
      space.report('save', came === 'unsure' ? new BackendError(0) : error);
    }
    if (isGone) return;
    if (isHere && came !== 'saved') {
      problem = outcome(came, title);
      return;
    }
    if (isHere) open = false;
    onSaid(outcome(came, title));
  }
</script>

<Dialog.Root bind:open>
  <Dialog.Content class="max-w-lg" data-testid="library-insert-dialog">
    <Dialog.Header>
      <Dialog.Title>{m.library_insert_title()}</Dialog.Title>
      <Dialog.Description>{m.library_insert_description()}</Dialog.Description>
    </Dialog.Header>

    <form class="flex min-w-0 flex-col gap-3" onsubmit={insert}>
      <div
        class="max-h-40 overflow-y-auto rounded-md border bg-muted/30 px-3 py-2 text-xs text-foreground"
        data-testid="library-insert-preview"
      >
        {#each quote as block, at (at)}
          <p class={['break-words', block.quoted && 'border-l-2 border-border pl-2.5']}>
            {block.text}
            {block.citation}
          </p>
        {/each}
      </div>
      {#if source !== undefined && source !== citationOf(paper)}
        <p class="text-xs text-muted-foreground" data-testid="library-insert-plain">
          {m.library_insert_plain()}
        </p>
      {/if}

      <div class="grid min-w-0 gap-3 sm:grid-cols-2">
        <label class="flex min-w-0 flex-col gap-1 text-xs font-medium text-foreground">
          {m.library_insert_kind()}
          <select class={FIELD} bind:value={kind} data-testid="library-insert-kind">
            {#each Object.entries(KINDS) as [value, { name }] (value)}
              <option {value}>{name()}</option>
            {/each}
          </select>
        </label>
        {#if containerId !== undefined}
          <label class="flex min-w-0 flex-col gap-1 text-xs font-medium text-foreground">
            {KINDS[kind].container()}
            <select
              class={FIELD}
              data-testid="library-insert-container"
              bind:value={() => containerId, (id: string) => (chosenContainer = id)}
            >
              {#each containers as container (container.id)}
                <option value={container.id}>
                  {container.title || m.library_insert_untitled()}
                </option>
              {/each}
            </select>
          </label>
        {/if}
      </div>

      {#if containerId === undefined}
        <p class="text-sm text-muted-foreground" data-testid="library-insert-none">
          {kind === 'page' ? m.library_insert_no_wiki() : m.library_insert_no_board()}
        </p>
      {:else if status === 'reading'}
        <p class="text-sm text-muted-foreground" role="status">{m.app_loading()}</p>
      {:else if status === 'read-only'}
        <p class="text-sm text-muted-foreground" role="status">{m.library_insert_read_only()}</p>
      {:else if status === 'failed'}
        <div class="flex items-center gap-3">
          <p class="min-w-0 flex-1 text-sm text-destructive" role="alert">
            {m.library_insert_read_failed()}
          </p>
          <Button
            type="button"
            variant="outline"
            size="sm"
            class="roomy:min-h-touch"
            data-testid="library-insert-retry"
            onclick={readTargets}
          >
            {m.app_retry()}
          </Button>
        </div>
      {:else}
        <input
          type="search"
          bind:value={search}
          placeholder={m.library_insert_search()}
          aria-label={m.library_insert_search()}
          class={FIELD}
          data-testid="library-insert-search"
        />
        <fieldset class="max-h-60 min-w-0 overflow-y-auto rounded-md border">
          <legend class="sr-only">{KINDS[kind].name()}</legend>
          {#each listed as { id, label } (id)}
            <label
              class="flex min-h-9 cursor-pointer items-center gap-2 px-3 py-1.5 text-sm text-foreground hover:bg-muted roomy:min-h-touch"
            >
              <input
                type="radio"
                name="{uid}-target"
                value={id}
                bind:group={targetId}
                class="size-4 shrink-0 accent-primary"
                data-testid="library-insert-target"
              />
              <span class="min-w-0 break-words">{label || m.library_insert_untitled()}</span>
            </label>
          {:else}
            <p class="px-3 py-2 text-sm text-muted-foreground">{m.library_insert_empty()}</p>
          {/each}
        </fieldset>
        {#if matching.length > LISTED}
          <p class="text-xs text-muted-foreground">
            {m.library_insert_more({ shown: String(LISTED), total: String(matching.length) })}
          </p>
        {/if}
      {/if}

      <p
        class="text-xs text-destructive empty:hidden"
        role="alert"
        data-testid="library-insert-problem"
      >
        {problem}
      </p>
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
          class="roomy:min-h-touch"
          disabled={!canInsert || !target}
          data-testid="library-insert-submit"
        >
          {busy ? m.library_insert_busy() : m.library_insert_submit()}
        </Button>
      </Dialog.Footer>
    </form>
  </Dialog.Content>
</Dialog.Root>
