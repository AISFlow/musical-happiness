<!--
  The account's hub of today (`/today`), across the spaces open: a 3-tab
  switcher (`All`, `Today's learning`, `Today's reviews`) with count badges
  when courses are available in the active workspace (`N+` where the server
  listed only the first, read again when a tab completes something), a way to
  unlock a locked space, a warm getting-started card for an empty account with
  nothing locked, and the unified feed of diaries, due cards, due units,
  reviews, meetings, and trips. What is pressed here and answers after the reader
  left the page leads nowhere.
-->
<script lang="ts">
  import { untrack } from 'svelte';

  import '$lib/features/today/today-hub.css';

  import RefreshCwIcon from '@lucide/svelte/icons/refresh-cw';

  import OwnSpacePasswordForm from '$lib/features/account/OwnSpacePasswordForm.svelte';
  import { spaceName } from '$lib/features/shell/space-names.ts';
  import TodayAllView from '$lib/features/today/TodayAllView.svelte';
  import type { TodayTab, TodayTabCount } from '$lib/features/today/today-tabs.ts';
  import TodayTabs from '$lib/features/today/TodayTabs.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { nameWindow } from '$lib/layout/window-title.svelte.ts';
  import { displayDateTime } from '$lib/logic/format.ts';
  import { confirmPassword } from '$lib/state/account.ts';
  import {
    isOwnSpace,
    type TodayCardItem,
    type TodayMeetingItem,
    type TodayTripItem,
    type TodayWorkspaceMeta,
  } from '$lib/state/backend.ts';
  import { organizationNames } from '$lib/state/organization-names.svelte.ts';
  import { isGuest } from '$lib/state/people.ts';
  import { TodayHubStore, type TodayDiary } from '$lib/state/today-hub.svelte.ts';
  import { isOpen } from '$lib/state/workspace-entry.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';
  import * as Dialog from '$lib/ui/dialog/index.js';

  import { LazyChunk } from '$lib/chunk-reload.svelte.ts';

  import LazyView from './LazyView.svelte';
  import { goToPlace } from './places.ts';
  import type { Router } from './router.svelte.ts';
  import TodayHubLearningTab from './TodayHubLearningTab.svelte';
  import TodayHubReviewsTab from './TodayHubReviewsTab.svelte';
  import { askToWriteToday } from './write-today.ts';

  interface Props {
    workspace: Workspace;
    router: Router;
  }

  let { workspace, router }: Props = $props();

  type RoutinesPresence = 'loading' | 'present' | 'empty';

  const uid = $props.id();
  const store = $derived(new TodayHubStore(workspace));
  let unlockingOwn = $state(false);
  let startingDiary = $state(false);
  let routinesReport = $state<{ at: string; state: RoutinesPresence } | undefined>(undefined);

  const routinesStrip = new LazyChunk(
    () => import('$lib/features/routines/TodayRoutinesStrip.svelte'),
  );
  /** The workspace whose routines the hub checks in: the one the reader is in (no guests). */
  const routinesAt = $derived(
    workspace.backend.routines && workspace.me?.id && !isGuest(workspace)
      ? workspace.info?.id
      : undefined,
  );
  const routinesState = $derived<RoutinesPresence>(
    !routinesAt || routinesStrip.failed
      ? 'empty'
      : routinesReport?.at === routinesAt
        ? routinesReport.state
        : 'loading',
  );
  const workspaceId = $derived(
    workspace.backend.course && workspace.info?.id && workspace.me?.id
      ? workspace.info.id
      : undefined,
  );
  const activeTab = $derived<TodayTab>(
    !workspaceId
      ? 'all'
      : router.route.kind === 'learningToday'
        ? 'learning'
        : router.route.kind === 'reviewsToday'
          ? 'reviews'
          : 'all',
  );
  nameWindow(() =>
    activeTab === 'learning'
      ? [m.learning_today_title(), m.today_hub_title()]
      : activeTab === 'reviews'
        ? [m.today_reviews_title(), m.today_hub_title()]
        : [m.today_hub_title()],
  );

  const data = $derived(store.data);
  const unwrittenDiariesCount = $derived(
    store.diaries.filter((diary) => !diary.writtenToday).length,
  );
  const allCount = $derived(
    (data?.cards.length ?? 0) +
      (data?.units.length ?? 0) +
      (data?.reviews.length ?? 0) +
      (data?.meetings.length ?? 0) +
      (data?.trips.length ?? 0) +
      (data?.dueGoalCheckins.length ?? 0) +
      unwrittenDiariesCount,
  );
  const learningCount = $derived(
    workspaceId
      ? (data?.units.filter((unit) => unit.workspace.workspaceId === workspaceId).length ?? 0)
      : 0,
  );
  const reviewsCount = $derived(
    workspaceId
      ? (data?.reviews.filter((review) => review.workspace.workspaceId === workspaceId).length ?? 0)
      : 0,
  );

  const tabs = $derived<readonly TodayTabCount[]>([
    {
      id: 'all',
      label: m.time_filter_all(),
      count: allCount,
      more: Boolean(
        data &&
        (data.hasMoreCards ||
          data.hasMoreUnits ||
          data.hasMoreReviews ||
          data.hasMoreMeetings ||
          data.hasMoreTrips ||
          data.hasMoreDueGoalCheckins),
      ),
    },
    {
      id: 'learning',
      label: m.learning_today_title(),
      count: learningCount,
      more: Boolean(data?.hasMoreUnits),
    },
    {
      id: 'reviews',
      label: m.today_reviews_title(),
      count: reviewsCount,
      more: Boolean(data?.hasMoreReviews),
    },
  ]);

  function selectTab(next: TodayTab, options?: { replace?: boolean }): void {
    if (next === activeTab || !workspaceId) return;
    if (next === 'learning') {
      router.go({ workspaceId, learningToday: true }, options);
    } else if (next === 'reviews') {
      router.go({ workspaceId, reviewsToday: true }, options);
    } else {
      router.go({ todayHub: true }, options);
    }
  }

  /** A tab completed something: the badges are read again, the diaries' days are not. */
  function tabChanged(): void {
    void store.load({ diaries: false });
  }

  $effect(() => {
    const current = store;
    return () => {
      current.close();
    };
  });

  let previousTab: TodayTab = untrack(() => activeTab);
  let previousStore: TodayHubStore | undefined;
  $effect(() => {
    const tab = activeTab;
    const current = store;
    untrack(() => {
      if (current === previousStore && tab === 'all' && previousTab !== 'all') {
        void current.load({ diaries: false });
      }
      previousStore = current;
      previousTab = tab;
    });
  });

  $effect(() => {
    const current = store;
    // Read anew in another time zone, whose today may be another day.
    const _zone = workspace.settings.timeZone;
    untrack(() => {
      void current.load();
    });
  });

  const isEmpty = $derived(
    data?.cards.length === 0 &&
      data.units.length === 0 &&
      data.reviews.length === 0 &&
      data.meetings.length === 0 &&
      data.trips.length === 0 &&
      data.dueGoalCheckins.length === 0 &&
      store.diaries.every((diary) => diary.writtenToday),
  );
  /** A space of the reader's own that is locked: what it has is not known, so nothing is new. */
  const ownLocked = $derived(workspace.workspaces.some((ws) => isOwnSpace(ws) && !isOpen(ws)));
  const isWelcomeState = $derived(
    isEmpty && store.diaries.length === 0 && (data?.lockedWorkspaceCount ?? 0) === 0 && !ownLocked,
  );
  const openOwnWorkspace = $derived(
    workspace.workspaces.find((ws) => isOwnSpace(ws) && isOpen(ws)),
  );
  const primaryWorkspaceId = $derived(
    workspace.info?.id ?? workspace.workspaces.find((ws) => isOpen(ws))?.id,
  );

  /**
   * Whether the reader is still where they pressed, once an answer they waited for comes: on
   * the same page of the hub, which was not left meanwhile (its store would be closed).
   */
  function stillHere(): () => boolean {
    const asked = store;
    const kind = router.route.kind;
    return () => !asked.closed && router.route.kind === kind;
  }

  async function unlockLockedSpace(): Promise<void> {
    const here = stillHere();
    let list = workspace.workspaces;
    let locked = list.find((ws) => !isOpen(ws));
    if (!locked) {
      try {
        list = await workspace.backend.workspaces();
        workspace.workspaces = list;
        locked = list.find((ws) => !isOpen(ws));
      } catch {
        locked = undefined;
      }
      if (!here()) return;
    }
    if (locked?.passwordRequired || (!locked && list.some((ws) => isOwnSpace(ws)))) {
      unlockingOwn = true;
      return;
    }
    if (locked) {
      router.go({ workspaceId: locked.id });
    }
  }

  async function confirmOwnSpace(password: string): Promise<void> {
    await confirmPassword(workspace, password);
    unlockingOwn = false;
    await store.load();
  }

  async function startFirstDiary(): Promise<void> {
    const diaries = workspace.backend.diary;
    const own = openOwnWorkspace;
    if (!diaries || !own || startingDiary) return;
    const here = stillHere();
    startingDiary = true;
    try {
      const diary = await diaries.createDiary(own.id, { ifNone: true });
      if (workspace.info?.id === own.id) workspace.receiveContainer(diary);
      // Made while the reader went elsewhere: it waits in the sidebar, the reader stays.
      if (!here()) return;
      askToWriteToday(diary.id);
      router.go({ workspaceId: own.id, diaryId: diary.id });
    } catch (error) {
      workspace.report('save', error);
    } finally {
      startingDiary = false;
    }
  }

  const orgNames = $derived(organizationNames(workspace));
  /** The space of an item, named as the switcher names it; one not listed by the name it came with. */
  function spaceOf(item: { workspace: TodayWorkspaceMeta }): string {
    const meta = item.workspace;
    if (meta.isPersonal) return m.own_space_name();
    const info = workspace.workspaces.find((one) => one.id === meta.workspaceId);
    if (!info) return meta.workspaceName || m.shell_workspace_unnamed();
    const orgName = (orgId: string | undefined) =>
      orgNames.of(orgId) || (orgId === meta.orgId ? meta.orgName : '');
    return spaceName(info, workspace.workspaces, orgName, m.shell_workspace_unnamed);
  }

  function openCard(item: TodayCardItem): void {
    goToPlace(router, {
      kind: 'card',
      id: item.cardId,
      containerId: item.boardId,
      workspaceId: item.workspace.workspaceId,
    });
  }

  function openDiary(diary: TodayDiary, write: boolean): void {
    if (write) askToWriteToday(diary.diaryId);
    router.go({ workspaceId: diary.workspaceId, diaryId: diary.diaryId });
  }

  function openUnit(targetWorkspaceId: string, containerId: string, unitId: string): void {
    goToPlace(router, { kind: 'unit', id: unitId, containerId, workspaceId: targetWorkspaceId });
  }
</script>

<div
  class="h-full overflow-y-auto overscroll-contain p-4 pb-[calc(1rem+var(--safe-bottom)+var(--keyboard))] @columns/pane:p-6 @columns/pane:pb-[calc(1.5rem+var(--safe-bottom)+var(--keyboard))]"
  data-testid="today-hub-page"
>
  <div class="today-shell">
    <div data-print-document-title data-testid="print-document-title" class="hidden">
      {m.today_hub_title()}
    </div>
    <header class="today-head" data-print-hide>
      <div class="today-head-meta">
        {#if workspaceId}
          <TodayTabs
            {tabs}
            active={activeTab}
            idPrefix={uid}
            counted={Boolean(data)}
            onSelect={selectTab}
          />
        {/if}
        {#if activeTab === 'all'}
          <p class="text-sm text-muted-foreground">{m.today_hub_subtitle()}</p>
        {/if}
      </div>
      {#if activeTab === 'all'}
        <Button
          variant="outline"
          size="sm"
          class="shrink-0 roomy:min-h-touch"
          disabled={store.status === 'loading'}
          onclick={() => void store.load()}
          data-testid="today-hub-refresh"
        >
          <RefreshCwIcon class="size-4" aria-hidden="true" />
          {m.learning_today_refresh()}
        </Button>
      {/if}
    </header>

    {#if activeTab === 'learning' && workspaceId}
      <div role="tabpanel" id="{uid}-panel-learning" aria-labelledby="{uid}-tab-learning">
        <TodayHubLearningTab {workspace} {workspaceId} {router} onChanged={tabChanged} />
      </div>
    {:else if activeTab === 'reviews' && workspaceId}
      <div role="tabpanel" id="{uid}-panel-reviews" aria-labelledby="{uid}-tab-reviews">
        <TodayHubReviewsTab {workspace} {workspaceId} {router} onChanged={tabChanged} />
      </div>
    {:else}
      <div
        role={workspaceId ? 'tabpanel' : undefined}
        id={workspaceId ? `${uid}-panel-all` : undefined}
        aria-labelledby={workspaceId ? `${uid}-tab-all` : undefined}
      >
        <TodayAllView
          {store}
          {isEmpty}
          {isWelcomeState}
          canStartDiary={Boolean(openOwnWorkspace && workspace.backend.diary)}
          {startingDiary}
          hasWorkspace={Boolean(primaryWorkspaceId)}
          {routinesState}
          {spaceOf}
          meetingStartsAt={(meeting: TodayMeetingItem) =>
            displayDateTime(meeting.startsAt, {
              locale: workspace.locale,
              timeZone: workspace.regional.timeZone,
              hourCycle: workspace.regional.hourCycle,
            })}
          onRetry={() => void store.load()}
          onUnlock={() => void unlockLockedSpace()}
          onStartDiary={() => void startFirstDiary()}
          onOpenWorkspace={() => {
            if (primaryWorkspaceId) router.go({ workspaceId: primaryWorkspaceId });
          }}
          onOpenGoals={(goalsOf: string) => {
            router.go({ kind: 'goals', workspaceId: goalsOf });
          }}
          onOpenCard={openCard}
          onOpenDiary={openDiary}
          onOpenTrip={(trip: TodayTripItem) => {
            router.go({
              workspaceId: trip.workspace.workspaceId,
              tripId: trip.containerId,
              ...(trip.todayNote ? { tripNote: trip.todayNote.noteId } : {}),
            });
          }}
          onOpenUnit={openUnit}
          onOpenMeeting={(meeting: TodayMeetingItem) => {
            goToPlace(router, {
              kind: 'meeting',
              id: meeting.meetingId,
              containerId: meeting.containerId,
              workspaceId: meeting.workspace.workspaceId,
            });
          }}
          onOpenEntry={(journalId: string, entryId: string) => {
            const at = workspace.info?.id;
            if (at) router.go({ workspaceId: at, journalId, entryId });
          }}
        >
          {#snippet routines()}
            {#if routinesAt}
              {@const at = routinesAt}
              <LazyView chunk={routinesStrip} quiet>
                {#snippet children(Strip)}
                  <Strip
                    {workspace}
                    workspaceId={at}
                    href={router.href({ kind: 'routines', workspaceId: at })}
                    onOpenAll={() => {
                      router.go({ kind: 'routines', workspaceId: at });
                    }}
                    onPresence={(state: RoutinesPresence) => {
                      if (routinesAt === at) routinesReport = { at, state };
                      else if (routinesReport?.at === at) routinesReport = undefined;
                    }}
                  />
                {/snippet}
              </LazyView>
            {/if}
          {/snippet}
        </TodayAllView>
      </div>
    {/if}
  </div>
</div>

{#if unlockingOwn}
  <Dialog.Root bind:open={unlockingOwn}>
    <Dialog.Content class="max-w-md justify-items-center" data-testid="today-hub-unlock-dialog">
      <OwnSpacePasswordForm username={workspace.me?.username ?? ''} onConfirm={confirmOwnSpace}>
        {#snippet title(id: string)}
          <Dialog.Title {id} class="text-lg font-medium">{m.own_space_locked_title()}</Dialog.Title>
        {/snippet}
      </OwnSpacePasswordForm>
    </Dialog.Content>
  </Dialog.Root>
{/if}
