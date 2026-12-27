<!--
  Global host for the active personal timer:
  - Starts/stops `TimeTracker` lifecycle sync (boot, focus/visibility, BroadcastChannel).
  - Gives the top bar `ActiveTimerPill` to draw whenever a timer is running: the bar moves it
    as its pane widens, and this host, whose going forgets the timer, stays where it is.
  - Shows a polite toast when starting a timer automatically stopped a previous one.
  - Keeps the focus timer of the hub of today going on every other page (`FocusHost`), with
    the time left of it beside the active timer.
  - Reuses `OwnSpacePasswordForm` / `SsoRequired` dialogs when a mutation hits a 401 session wall.
-->
<script lang="ts">
  import { untrack, type Snippet } from 'svelte';
  import XIcon from '@lucide/svelte/icons/x';

  import OwnSpacePasswordForm from '$lib/features/account/OwnSpacePasswordForm.svelte';
  import SsoRequired from '$lib/features/account/SsoRequired.svelte';
  import ActiveTimerPill from '$lib/features/time/ActiveTimerPill.svelte';
  import { focusSession } from '$lib/features/today/focus-session.svelte.ts';
  import FocusHost from '$lib/features/today/FocusHost.svelte';
  import FocusPill from '$lib/features/today/FocusPill.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { confirmPassword } from '$lib/state/account.ts';
  import type { WorkspaceInfo } from '$lib/state/backend.ts';
  import { timeTracker } from '$lib/state/time.svelte.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';
  import * as Dialog from '$lib/ui/dialog/index.js';

  import type { Router } from './router.svelte.ts';
  import { openTimeEntryTarget, timeEntryTargetHref } from './time-places.ts';

  interface Props {
    workspace: Workspace;
    router: Router;
    openWorkspaces: readonly (WorkspaceInfo & { href: string })[];
    onOpenLinked: () => void;
    onSso: (orgId: string) => Promise<void>;
    /** Takes the pill to draw in the bar; nothing once this host is gone. */
    onPill: (pill: Snippet | undefined) => void;
  }

  let { workspace, router, openWorkspaces, onOpenLinked, onSso, onPill }: Props = $props();

  $effect.pre(() => {
    onPill(pill);
    return () => {
      onPill(undefined);
    };
  });

  const SWITCH_TOAST_MS = 6000;

  const tracker = $derived(workspace.me?.id ? timeTracker(workspace) : undefined);
  const focus = $derived(focusSession(workspace));
  const focusUnderWay = $derived(
    focus !== undefined && focus.state.status !== 'idle' && !focus.inView,
  );

  $effect(() => {
    const current = tracker;
    return current ? untrack(() => current.start()) : undefined;
  });

  $effect(() => {
    const current = tracker;
    const notice = current?.lastSwitched;
    if (!current || !notice) return;
    const handle = setTimeout(() => {
      if (current.lastSwitched?.id === notice.id) current.dismissSwitched();
    }, SWITCH_TOAST_MS);
    return () => {
      clearTimeout(handle);
    };
  });

  const pillHref = $derived(
    tracker?.active
      ? (timeEntryTargetHref(router, tracker.active) ?? router.href({ meTime: true }))
      : router.href({ meTime: true }),
  );

  const wallOrgName = $derived.by(() => {
    const wall = tracker?.wall;
    if (wall?.kind !== 'sso') return '';
    return workspace.workspaces.find((one) => one.orgId === wall.orgId)?.title ?? '';
  });

  async function confirmForTime(password: string): Promise<void> {
    await confirmPassword(workspace, password);
    await tracker?.refreshAfterUnlock();
  }
</script>

{#snippet pill()}
  {#if focus && focusUnderWay}
    <FocusPill
      session={focus}
      href={router.href({ todayHub: true })}
      onOpen={() => {
        router.go({ todayHub: true });
      }}
    />
  {/if}
  {#if tracker?.active}
    {@const active = tracker.active}
    <ActiveTimerPill
      entry={active}
      elapsedMs={tracker.elapsedMs}
      busy={tracker.busy}
      href={pillHref}
      onOpen={() => {
        openTimeEntryTarget(router, active);
      }}
      onStop={() => void tracker.stopTimer()}
    />
  {/if}
{/snippet}

{#if focus}
  <FocusHost session={focus} />
{/if}

{#if tracker?.lastSwitched}
  <div
    class="pointer-events-none fixed inset-x-0 bottom-[calc(var(--safe-bottom)+var(--keyboard)+3.5rem)] z-[60] flex justify-center px-3"
    role="status"
    aria-live="polite"
    data-testid="time-switch-toast"
  >
    <div
      class="pointer-events-auto flex max-w-md items-center gap-2 rounded-lg border bg-popover py-2 pr-2 pl-3 text-sm text-popover-foreground shadow-md"
    >
      <p class="min-w-0 flex-1">{m.time_switched_toast()}</p>
      <button
        type="button"
        class="grid size-8 shrink-0 place-items-center rounded-md hover:bg-muted roomy:size-touch"
        aria-label={m.app_problem_dismiss()}
        onclick={() => {
          tracker.dismissSwitched();
        }}
      >
        <XIcon class="size-4" aria-hidden="true" />
      </button>
    </div>
  </div>
{/if}

{#if tracker?.wall}
  {@const wall = tracker.wall}
  <Dialog.Root
    bind:open={
      () => tracker.wall !== null,
      (open: boolean) => {
        if (!open) tracker.clearWall();
      }
    }
  >
    <Dialog.Content class="max-w-md" data-testid="time-session-wall">
      {#if wall.kind === 'password'}
        <OwnSpacePasswordForm username={workspace.me?.username ?? ''} onConfirm={confirmForTime}>
          {#snippet title(id: string)}
            <Dialog.Title {id} class="text-lg font-medium">
              {m.time_wall_password_title()}
            </Dialog.Title>
          {/snippet}
        </OwnSpacePasswordForm>
      {:else}
        <Dialog.Title class="sr-only">{m.time_wall_sso_title()}</Dialog.Title>
        <SsoRequired
          name={wallOrgName}
          others={openWorkspaces}
          onContinue={() => onSso(wall.orgId)}
          onOpenLinked={() => {
            tracker.clearWall();
            onOpenLinked();
          }}
          onGo={(workspaceId: string) => {
            tracker.clearWall();
            router.go({ workspaceId });
          }}
        />
      {/if}
    </Dialog.Content>
  </Dialog.Root>
{/if}
