<!--
  A review of a week or a month in the workspace the reader is in, written from
  what it holds (`review-sources.ts`): shown as it will read, copied as
  Markdown, or added to one of its journals.

  Nothing in it comes from a diary, and it goes into none. What could not be
  read is named, here and in the review itself, rather than left out of it.
-->
<script lang="ts">
  import './review.css';

  import { untrack } from 'svelte';
  import { SvelteMap } from 'svelte/reactivity';

  import CopyButton from '$lib/components/copy-button/CopyButton.svelte';
  import BodyView from '$lib/editor/BodyView.svelte';
  import { readMarkdown } from '$lib/editor/markdown-paste.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { CalendarDate } from '$lib/logic/dates.ts';
  import type { ReviewFigures } from '$lib/logic/weekly-review-figures.ts';
  import { reviewDocument, reviewMarkdown } from '$lib/logic/weekly-review-markdown.ts';
  import {
    REVIEW_PERIODS,
    reviewSpan,
    type ReviewPeriod,
  } from '$lib/logic/weekly-review-period.ts';
  import { isSignedOut } from '$lib/state/problems.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';
  import * as Dialog from '$lib/ui/dialog/index.js';

  import { readReview } from './review-sources.ts';
  import { periodName, reviewTitle, reviewWords } from './review-words.ts';
  import ReviewSave from './ReviewSave.svelte';

  interface Props {
    open: boolean;
    workspace: Workspace;
    today: CalendarDate;
    onOpenEntry: (journalId: string, entryId: string) => void;
  }

  let { open = $bindable(), workspace, today, onOpenEntry }: Props = $props();

  let period = $state<ReviewPeriod>('thisWeek');
  let read = $state.raw<{ of: object; figures: ReviewFigures }>();
  let turn = $state(0);
  let copyFailed = $state(false);
  const saved = new SvelteMap<string, string>();

  const info = $derived(workspace.info);
  const workspaceId = $derived(info?.id);
  const role = $derived(info?.role);
  const userId = $derived(workspace.me?.id);
  const { timeZone, weekStart } = $derived(workspace.regional);
  const span = $derived(reviewSpan(period, today, timeZone, weekStart));
  /**
   * One asking for a review: a new one for another workspace, role, reader or period, as the
   * dialog is opened again and at a retry, and none while it is closed. What was read is shown
   * and saved for the one it was read for alone. The workspace changing in itself, a board of
   * it renamed or added, asks for nothing: a review is as things were when it was begun. None
   * is begun before the workspace has been entered, as its boards are not known until then.
   */
  const asked = $derived.by(() => {
    if (!open || workspace.entered !== 'ready' || !workspaceId || !userId) return undefined;
    return { workspaceId, role, userId, span, timeZone, turn };
  });
  const figures = $derived(asked && read?.of === asked ? read.figures : undefined);

  const words = $derived(reviewWords(workspace.locale));
  const title = $derived(reviewTitle(span, workspace.locale, timeZone));
  const markdown = $derived(figures && reviewMarkdown(figures, words));
  const body = $derived(
    markdown === undefined ? undefined : { type: 'doc', content: readMarkdown(markdown).content },
  );
  const failed = $derived(
    figures
      ? (Object.keys(words.parts) as (keyof ReviewFigures)[]).filter(
          (part) => figures[part].status === 'failed',
        )
      : [],
  );

  $effect(() => {
    const of = asked;
    const [here, boards] = untrack(() => [info, workspace.containers] as const);
    if (!of || !here) return;
    const stop = new AbortController();
    const { signal } = stop;
    const { userId, span, timeZone } = of;
    const scope = { workspace: here, userId, boards, span, timeZone, now: Date.now(), signal };
    void readReview(workspace.backend, scope, (error) => {
      if (isSignedOut(error)) workspace.report('load', error);
    }).then((answer) => {
      if (!signal.aborted) read = { of, figures: answer };
    });
    return () => {
      stop.abort();
    };
  });
</script>

<Dialog.Root bind:open>
  <Dialog.Content
    class="max-h-[calc(100dvh-2rem-var(--safe-top)-var(--safe-bottom)-var(--keyboard))] overflow-y-auto sm:max-w-2xl"
    data-testid="review-dialog"
  >
    <Dialog.Header>
      <Dialog.Title>{m.review_write()}</Dialog.Title>
      <Dialog.Description>
        {m.review_about({ workspace: info?.title ?? '' })}
      </Dialog.Description>
    </Dialog.Header>

    <div
      class="flex flex-wrap items-center gap-1.5"
      role="group"
      aria-label={m.review_period()}
      data-testid="review-periods"
    >
      {#each REVIEW_PERIODS as one (one)}
        <Button
          variant={one === period ? 'secondary' : 'ghost'}
          size="sm"
          class="roomy:min-h-touch"
          aria-pressed={one === period}
          data-testid="review-period-{one}"
          onclick={() => {
            period = one;
          }}
        >
          {periodName(one)}
        </Button>
      {/each}
    </div>

    {#if body && markdown !== undefined}
      {#if failed.length > 0}
        <div
          class="flex flex-wrap items-center gap-2 text-sm text-destructive"
          role="alert"
          data-testid="review-failed"
        >
          <span>
            {m.review_failed({ parts: failed.map((part) => words.parts[part]).join(', ') })}
          </span>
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
      {/if}
      <article class="review-preview" data-testid="review-preview">
        <h3 class="text-xl font-semibold">{title}</h3>
        <BodyView doc={body} />
      </article>
      <div class="flex flex-wrap items-center gap-2">
        <CopyButton
          text={reviewDocument(title, info?.title ?? '', markdown)}
          label={m.review_copy()}
          size="sm"
          class="roomy:min-h-touch"
          testId="review-copy"
          onCopied={() => {
            copyFailed = false;
          }}
          onFailed={() => {
            copyFailed = true;
          }}
        />
        {#if copyFailed}
          <p class="text-sm text-destructive" role="alert">{m.review_copy_failed()}</p>
        {/if}
      </div>
    {:else if workspace.entered === 'failed' && info}
      <div
        class="flex flex-wrap items-center gap-2 py-10 text-sm text-destructive"
        role="alert"
        data-testid="review-workspace-failed"
      >
        <span>{m.review_failed({ parts: info.title })}</span>
        <Button
          variant="outline"
          size="sm"
          class="roomy:min-h-touch"
          onclick={() => void workspace.enter(info.id)}
        >
          {m.app_retry()}
        </Button>
      </div>
    {:else}
      <p class="py-10 text-center text-sm text-muted-foreground" role="status">
        {m.review_reading_now()}
      </p>
    {/if}
    {#if info}
      {#key info.id}
        <ReviewSave
          {workspace}
          workspaceId={info.id}
          {title}
          tag={span.length === 'week' ? m.review_tag_week() : m.review_tag_month()}
          review={body && markdown !== undefined ? { markdown, body } : undefined}
          {saved}
          onOpenEntry={(journalId: string, entryId: string) => {
            open = false;
            onOpenEntry(journalId, entryId);
          }}
        />
      {/key}
    {/if}
  </Dialog.Content>
</Dialog.Root>
