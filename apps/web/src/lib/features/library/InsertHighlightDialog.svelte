<!--
  Puts the quote of an annotation, with its page and the paper's citation, into a page of a
  wiki or the response of an R&R item (quote-targets.ts says which there are, and that a
  diary is none). The place chosen stays chosen while the paper's annotations are gone
  through, so the next quote is one press more.

  What came of it is said here while the dialog is open, and beside the annotations
  (`onSaid`) once it is not: a quote on its way goes on when the dialog is closed.
-->
<script lang="ts">
  import { untrack } from 'svelte';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { citationOf } from '$lib/logic/citation-export.ts';
  import { hasCitekey } from '$lib/logic/citation-export-key.ts';
  import { foldCase } from '$lib/logic/text.ts';
  import type { LibraryAnnotation, LibraryItemView } from '$lib/state/library-types.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';
  import * as Dialog from '$lib/ui/dialog/index.js';

  import type { Appended } from './append-to-body.ts';
  import { citedQuote } from './cited-quote.ts';
  import {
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
  let targets = $state.raw<readonly QuoteTarget[]>([]);
  let status = $state<'reading' | 'ready' | 'failed' | 'read-only'>('reading');
  let busy = $state(false);
  let problem = $state('');

  const quote = $derived(citedQuote(annotation, paper));
  const containers = $derived(targetContainers(workspace, kind));
  const containerId = $derived(
    (containers.find(({ id }) => id === chosenContainer) ?? containers[0])?.id,
  );
  const matching = $derived.by(() => {
    const wanted = foldCase(search.trim());
    return wanted ? targets.filter(({ label }) => foldCase(label).includes(wanted)) : targets;
  });
  const listed = $derived(matching.slice(0, LISTED));
  /** The place chosen, while it is among those shown. */
  const target = $derived(listed.find(({ id }) => id === targetId));

  /** Told apart from the readings before it, whose answers come too late. */
  let reading = 0;
  function readTargets(): void {
    const turn = ++reading;
    const container = containers.find(({ id }) => id === containerId);
    if (!container) return;
    status = 'reading';
    problem = '';
    Promise.all([writesIn(workspace, container.id), targetsIn(workspace, container, kind)]).then(
      ([writes, found]) => {
        if (turn !== reading) return;
        targets = found;
        status = writes === 'no' ? 'read-only' : 'ready';
      },
      () => {
        if (turn === reading) status = 'failed';
      },
    );
  }
  // Read by what they are of, not whenever the workspace tells of its containers again.
  $effect(() => {
    if (!open || containerId === undefined) return;
    untrack(readTargets);
  });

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
    if (!target || containerId === undefined || busy) return;
    const { id, label } = target;
    const title = label || m.library_insert_untitled();
    busy = true;
    problem = '';
    let came: Appended;
    try {
      const { insertQuote } = await import('./append-to-body.ts');
      came = await insertQuote(workspace, { kind, containerId, blockId: id }, quote);
    } catch {
      // Refused, or not reached, before anything was written.
      came = 'unreachable';
    }
    busy = false;
    const said = outcome(came, title);
    if (came === 'saved' || !open) {
      open = false;
      onSaid(said);
    } else {
      problem = said;
    }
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
      {#if !hasCitekey(paper)}
        <!-- The mark is made of the paper: on a page it is text that leads nowhere. -->
        <p class="text-xs text-muted-foreground" data-testid="library-insert-made">
          {m.library_citation_made({ citation: citationOf(paper) })}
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
          disabled={busy || containerId === undefined || status !== 'ready' || !target}
          data-testid="library-insert-submit"
        >
          {busy ? m.library_insert_busy() : m.library_insert_submit()}
        </Button>
      </Dialog.Footer>
    </form>
  </Dialog.Content>
</Dialog.Root>
