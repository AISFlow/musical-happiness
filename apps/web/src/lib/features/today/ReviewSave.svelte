<!--
  Adds the review to a journal of the workspace at a press. Only journals are
  offered, those the reader may write in to be chosen; where there is none it
  says why and what to do. The same review is saved once in a journal, and one
  the reader would join by it says so first.
-->
<script lang="ts">
  import type { SvelteMap } from 'svelte/reactivity';

  import type { DocNode } from '$lib/editor/schema.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { problemLine } from '$lib/state/problem-line.ts';
  import { isSignedOut } from '$lib/state/problems.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';

  import { SELECT_CLASS } from './plan-text.ts';
  import { reviewJournals, saveReview, type ReviewJournal } from './review-journals.ts';

  interface Props {
    workspace: Workspace;
    workspaceId: string;
    title: string;
    tag: string;
    /** The review as Markdown and as a body; undefined while it is put together. */
    review: { markdown: string; body: DocNode } | undefined;
    /** The entries made since the hub was opened, by what they say and where. */
    saved: SvelteMap<string, string>;
    onOpenEntry: (journalId: string, entryId: string) => void;
  }

  let { workspace, workspaceId, title, tag, review, saved, onOpenEntry }: Props = $props();

  const uid = $props.id();
  let journals = $state.raw<readonly ReviewJournal[]>();
  /** Journals that were not looked into for whether the reader may write in them. */
  let unasked = $state(0);
  let listFailed = $state(false);
  let turn = $state(0);
  let picked = $state<string>();
  let saving = $state(false);
  let problem = $state('');

  const writable = $derived((journals ?? []).filter((journal) => journal.writes));
  const journal = $derived(writable.find(({ id }) => id === picked) ?? writable[0]);
  const place = $derived(
    journal && review && [workspaceId, journal.id, title, review.markdown].join('\n'),
  );
  const entryId = $derived(place === undefined ? undefined : saved.get(place));

  $effect(() => {
    const _turn = turn;
    const stop = new AbortController();
    const { signal } = stop;
    listFailed = false;
    reviewJournals(workspace.backend, workspaceId, signal).then(
      (listed) => {
        if (!signal.aborted) ({ journals, unasked } = listed);
      },
      (error: unknown) => {
        if (signal.aborted) return;
        listFailed = true;
        if (isSignedOut(error)) workspace.report('load', error);
      },
    );
    return () => {
      stop.abort();
    };
  });

  const nameOf = (journal: ReviewJournal): string => journal.title || m.today_plan_untitled();

  async function save(): Promise<void> {
    if (saving || !journal || !review || place === undefined) return;
    const [into, as, { body }] = [journal.id, place, review];
    let note = '';
    const onJoined = (): void => {
      note = m.review_save_joined();
      journals = journals?.map((one) => (one.id === into ? { ...one, writes: 'member' } : one));
    };
    saving = true;
    problem = '';
    try {
      const entry = { title, tag, body };
      saved.set(as, await saveReview(workspace.backend, workspaceId, into, entry, onJoined));
    } catch (error) {
      problem = `${note} ${problemLine(error, m.review_save_failed)}`.trim();
      if (isSignedOut(error)) workspace.report('save', error);
    } finally {
      saving = false;
    }
  }
</script>

<section class="review-save" aria-labelledby="{uid}-title" data-testid="review-save">
  <h3 id="{uid}-title" class="text-sm font-medium">{m.review_save_title()}</h3>
  {#if listFailed}
    <div class="flex flex-wrap items-center gap-2 text-sm text-destructive" role="alert">
      <span>{m.review_journals_failed()}</span>
      <Button
        variant="outline"
        size="sm"
        class="roomy:min-h-touch"
        onclick={() => {
          turn += 1;
        }}
      >
        {m.app_retry()}
      </Button>
    </div>
  {:else if !journals}
    <p class="text-sm text-muted-foreground" role="status">{m.app_loading()}</p>
  {:else if writable.length === 0}
    <p class="text-sm text-muted-foreground" data-testid="review-no-journal">
      {journals.length === 0 ? m.review_no_journal() : m.review_no_writable_journal()}
    </p>
  {:else}
    <div class="flex flex-wrap items-center gap-2">
      <select
        class={SELECT_CLASS}
        aria-label={m.review_journal()}
        value={journal?.id}
        disabled={saving}
        data-testid="review-journal"
        onchange={(event) => {
          picked = event.currentTarget.value;
        }}
      >
        {#each journals as one (one.id)}
          <option value={one.id} disabled={!one.writes}>
            {one.writes ? nameOf(one) : m.review_journal_read_only({ title: nameOf(one) })}
          </option>
        {/each}
      </select>
      {#if journal && entryId !== undefined}
        <Button
          variant="outline"
          size="sm"
          class="roomy:min-h-touch"
          data-testid="review-open-entry"
          onclick={() => {
            onOpenEntry(journal.id, entryId);
          }}
        >
          {m.review_open_entry()}
        </Button>
      {:else}
        <Button
          size="sm"
          class="roomy:min-h-touch"
          disabled={saving || !review}
          aria-busy={saving ? true : undefined}
          data-testid="review-save-entry"
          onclick={() => void save()}
        >
          {m.review_save()}
        </Button>
      {/if}
    </div>
    <p class="text-xs text-muted-foreground" data-testid="review-save-about">
      {m.review_save_about()}
      {#if journal?.writes === 'joining'}{m.review_save_joins()}{/if}
    </p>
  {/if}
  {#if unasked > 0}
    <p class="text-xs text-muted-foreground" data-testid="review-journals-unasked">
      {m.review_journals_unasked({ count: unasked })}
    </p>
  {/if}
  <p class="text-sm" role="status" data-testid="review-saved">
    {entryId === undefined ? '' : m.review_saved()}
  </p>
  {#if problem}
    <p class="text-sm text-destructive" role="alert" data-testid="review-save-problem">{problem}</p>
  {/if}
</section>
