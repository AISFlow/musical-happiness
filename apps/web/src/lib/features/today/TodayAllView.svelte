<!--
  The "All" dashboard view of Today Hub (`/today`): the plan of the day, the focus
  timer and the review stand over the lists (`TodayTools`), closed until they are
  wanted. They are there on a day with nothing due too, and while the lists are
  read: a timer may be running, and a week is reviewed when all is done. Of the lists it keeps urgent unlock notices, check-ins, routines, and
  diary prompts first in DOM/mobile order, then places them in a sticky right rail
  on wide monitors (`>= 90rem`) via CSS Grid when the aside actually has rendered
  content alongside the primary agenda.
-->
<script lang="ts">
  import type { Snippet } from 'svelte';
  import { on } from 'svelte/events';
  import LockOpenIcon from '@lucide/svelte/icons/lock-open';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import type {
    TodayCardItem,
    TodayMeetingItem,
    TodayReviewEntry,
    TodayTripItem,
    TodayUnitEntry,
    TodayWorkspaceMeta,
  } from '$lib/state/backend.ts';
  import type { TodayDiary, TodayHubStore } from '$lib/state/today-hub.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';

  import TodayCards from './TodayCards.svelte';
  import TodayDiaries from './TodayDiaries.svelte';
  import TodayGoalCheckins from './TodayGoalCheckins.svelte';
  import TodayHubWelcome from './TodayHubWelcome.svelte';
  import TodayMeetings from './TodayMeetings.svelte';
  import TodayReviews from './TodayReviews.svelte';
  import TodayTools from './TodayTools.svelte';
  import TodayTrips from './TodayTrips.svelte';
  import TodayUnits from './TodayUnits.svelte';

  interface Props {
    store: TodayHubStore;
    isEmpty: boolean;
    isWelcomeState: boolean;
    canStartDiary: boolean;
    startingDiary: boolean;
    hasWorkspace: boolean;
    routinesState: 'loading' | 'present' | 'empty';
    routines?: Snippet | undefined;
    spaceOf: (item: { workspace: TodayWorkspaceMeta }) => string;
    meetingStartsAt: (meeting: TodayMeetingItem) => string;
    onRetry: () => void;
    onUnlock: () => void;
    onStartDiary: () => void;
    onOpenWorkspace: () => void;
    onOpenGoals: (workspaceId: string) => void;
    onOpenCard: (item: TodayCardItem) => void;
    onOpenDiary: (diary: TodayDiary, write: boolean) => void;
    onOpenTrip: (trip: TodayTripItem) => void;
    onOpenUnit: (workspaceId: string, courseId: string, unitId: string) => void;
    onOpenMeeting: (meeting: TodayMeetingItem) => void;
    onOpenEntry: (journalId: string, entryId: string) => void;
  }

  let {
    store,
    isEmpty,
    isWelcomeState,
    canStartDiary,
    startingDiary,
    hasWorkspace,
    routinesState,
    routines,
    spaceOf,
    meetingStartsAt,
    onRetry,
    onUnlock,
    onStartDiary,
    onOpenWorkspace,
    onOpenGoals,
    onOpenCard,
    onOpenDiary,
    onOpenTrip,
    onOpenUnit,
    onOpenMeeting,
    onOpenEntry,
  }: Props = $props();

  const data = $derived(store.data);
  /** How often a routine was tapped in the strip, which says nothing itself of what it logs. */
  let routineTaps = $state(0);
  const countTaps = (aside: HTMLElement): (() => void) =>
    on(aside, 'click', ({ target }) => {
      if (target instanceof Element && target.closest('[data-routine-id]')) routineTaps += 1;
    });
  const hasLoadedAside = $derived(
    routinesState === 'present' ||
      store.diaries.length > 0 ||
      Boolean(data && (data.dueGoalCheckins.length > 0 || data.lockedWorkspaceCount > 0)),
  );
  const asideLoading = $derived(
    routinesState === 'loading' && !hasLoadedAside && store.status !== 'failed' && !isWelcomeState,
  );
  const hasAside = $derived(hasLoadedAside || asideLoading);
  const hasAgenda = $derived(
    Boolean(
      data &&
      (data.cards.length > 0 ||
        data.units.length > 0 ||
        data.reviews.length > 0 ||
        data.trips.length > 0 ||
        data.meetings.length > 0),
    ),
  );
  const hasPrimary = $derived(
    (store.status === 'loading' && !data) ||
      (store.status === 'failed' && !data) ||
      isEmpty ||
      hasAgenda,
  );
</script>

<TodayTools {store} {onOpenEntry} {routineTaps} />

<div
  class="today-columns"
  data-has-aside={hasAside && hasPrimary && !isWelcomeState ? 'true' : 'false'}
>
  <aside
    class="today-aside"
    {@attach countTaps}
    aria-label={m.today_hub_title()}
    hidden={!hasAside}
    data-loading-only={asideLoading ? 'true' : undefined}
    data-testid="today-aside"
  >
    {#if data && data.lockedWorkspaceCount > 0}
      <div
        class="flex flex-wrap items-center justify-between gap-3 rounded-lg border bg-muted/60 px-3 py-2 text-sm text-muted-foreground"
        data-testid="today-hub-locked"
      >
        <span>{m.today_hub_locked_notice({ count: data.lockedWorkspaceCount })}</span>
        <Button
          variant="outline"
          size="sm"
          class="shrink-0 gap-1.5 roomy:min-h-touch"
          data-testid="today-hub-unlock"
          data-print-hide
          onclick={onUnlock}
        >
          <LockOpenIcon class="size-3.5" aria-hidden="true" />
          {m.today_hub_unlock()}
        </Button>
      </div>
    {/if}
    {#if data}
      <TodayGoalCheckins
        due={data.dueGoalCheckins}
        more={data.hasMoreDueGoalCheckins}
        {spaceOf}
        onOpen={onOpenGoals}
      />
    {/if}
    {@render routines?.()}
    {#if asideLoading}
      <div
        class="today-routines-skeleton today-skeleton-card animate-pulse"
        aria-hidden="true"
        data-testid="today-routines-skeleton"
      >
        <div class="h-4 w-24 rounded bg-muted"></div>
        <div class="h-9 w-full rounded-md bg-muted"></div>
      </div>
    {/if}
    {#if store.diaries.length > 0}
      <TodayDiaries
        diaries={store.diaries}
        onWrite={(diary: TodayDiary) => {
          onOpenDiary(diary, true);
        }}
        onOpen={(diary: TodayDiary) => {
          onOpenDiary(diary, false);
        }}
      />
    {/if}
  </aside>

  {#if hasPrimary}
    <div class="today-primary">
      {#if store.status === 'loading' && !data}
        <div class="grid gap-3" role="status" data-testid="today-hub-skeleton">
          <span class="sr-only">{m.app_loading()}</span>
          {#each [0, 1, 2] as row (row)}
            <div class="today-skeleton-card animate-pulse" aria-hidden="true">
              <div class="h-4 w-36 rounded bg-muted"></div>
              <div class="h-9 w-full rounded-md bg-muted"></div>
              <div class="h-9 w-full rounded-md bg-muted"></div>
            </div>
          {/each}
        </div>
      {:else if store.status === 'failed' && !data}
        <div
          class="flex flex-col items-center gap-3 rounded-lg border border-dashed px-6 py-10 text-center"
          role="alert"
        >
          <p class="text-sm text-muted-foreground">{m.app_problem_load()}</p>
          <Button variant="outline" size="sm" class="roomy:min-h-touch" onclick={onRetry}>
            {m.app_retry()}
          </Button>
        </div>
      {:else if isEmpty}
        {#if isWelcomeState}
          <TodayHubWelcome
            {canStartDiary}
            {startingDiary}
            {hasWorkspace}
            {onStartDiary}
            {onOpenWorkspace}
          />
        {:else}
          <p
            class="rounded-lg border border-dashed py-10 text-center text-sm text-muted-foreground"
            data-testid="today-hub-empty"
          >
            {m.today_hub_empty()}
          </p>
        {/if}
      {:else if data && hasAgenda}
        <TodayTrips trips={data.trips} {spaceOf} onOpen={onOpenTrip} />
        <TodayCards {store} {spaceOf} onOpen={onOpenCard} />
        <TodayUnits
          {store}
          {spaceOf}
          onOpen={(unit: TodayUnitEntry) => {
            onOpenUnit(unit.workspace.workspaceId, unit.courseId, unit.unitId);
          }}
        />
        <TodayReviews
          reviews={data.reviews}
          {spaceOf}
          onOpen={(review: TodayReviewEntry) => {
            onOpenUnit(review.workspace.workspaceId, review.containerId, review.unitId);
          }}
        />
        <TodayMeetings
          meetings={data.meetings}
          {spaceOf}
          startsAt={meetingStartsAt}
          onOpen={onOpenMeeting}
        />
      {/if}
    </div>
  {/if}
</div>
