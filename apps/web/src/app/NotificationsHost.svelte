<!--
  The reader's notifications, where the features meet: the bell (in the top
  bar, beside the search), the inbox that keeps its count, and going to what
  a notification is about by the router (`places.ts`), in its own workspace,
  at its comment where it has one (`reveal-comment.ts`). Going there marks it
  read. Each says the board, wiki or course it is in, where this workspace has
  it, and its organization.

  Only where the backend keeps notifications: none through a public link.
-->
<script lang="ts">
  import { tick } from 'svelte';

  import NotificationBell from '$lib/features/notifications/NotificationBell.svelte';
  import { shownTitle } from '$lib/features/shell/shown-title.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { isOwnSpace } from '$lib/state/backend.ts';
  import { organizationNames } from '$lib/state/organization-names.svelte.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';
  import { NotificationInbox } from '$lib/state/notification-inbox.svelte.ts';
  import type { Notification } from '$lib/state/notification-types.ts';

  import { focusThePlace, goToPlace, routeOfPlace, type Place } from './places.ts';
  import { revealComment } from './reveal-comment.ts';
  import type { Router } from './router.svelte.ts';

  let { workspace, router }: { workspace: Workspace; router: Router } = $props();

  /** One for the backend, which is the page's for its life. */
  const inbox = $derived.by(() => {
    const { notifications } = workspace.backend;
    if (!notifications) return undefined;
    return new NotificationInbox(notifications, workspace.backend, (error: unknown) => {
      workspace.report('load', error);
    });
  });

  // Listens while the bell is there.
  $effect(() => inbox?.start());

  const orgNames = $derived(organizationNames(workspace));
  $effect(() => {
    orgNames.follow(workspace.workspaces);
  });

  const containersById = $derived(new Map(workspace.containers.map((one) => [one.id, one])));
  const workspacesById = $derived(new Map(workspace.workspaces.map((one) => [one.id, one])));

  /** "Board · organization", of what this session knows: the boards of the workspace shown. */
  function sourceOf({ subject }: Notification): string {
    if (!subject) return '';
    const container = containersById.get(subject.containerId);
    const space = workspacesById.get(subject.workspaceId);
    const where = isOwnSpace(space)
      ? m.own_space_name()
      : orgNames.of(space?.orgId) || space?.title;
    return [container && shownTitle(container), where].filter(Boolean).join(' · ');
  }

  /** Waiting for the comment of the last notification gone to, if it is still on its way. */
  let revealing: (() => void) | undefined;

  function placeOf({ subject }: Notification): Place | undefined {
    if (!subject) return undefined;
    const {
      blockKind,
      blockId: id,
      containerId,
      containerKind,
      workspaceId,
      title,
      kind: notifKind,
    } = subject;
    if (notifKind === 'added_to_container' || id === '') {
      return { kind: 'container', id: '', containerId, containerKind, workspaceId, title };
    }
    const kind =
      notifKind === 'meeting_upcoming'
        ? 'meeting'
        : notifKind === 'review_due'
          ? 'unit'
          : blockKind;
    return { kind, id, containerId, containerKind, workspaceId, title };
  }

  /** The organization whose webhook endpoint a notification is about: its screen has it. */
  function orgOf({ subject }: Notification): string | undefined {
    return subject?.kind === 'webhook_disabled' ? subject.containerId : undefined;
  }

  function hrefOf(notification: Notification): string {
    const orgId = orgOf(notification);
    if (orgId) return router.href({ orgId });
    const place = placeOf(notification);
    return place ? router.href(routeOfPlace(router, place)) : '';
  }

  /** Marks it read and goes to it, once the bell has closed; then to its comment. */
  async function go(notification: Notification): Promise<void> {
    const orgId = orgOf(notification);
    if (orgId && inbox) {
      void inbox.read(notification);
      router.go({ orgId });
      revealing?.();
      revealing = undefined;
      await tick();
      settleFocus();
      return;
    }
    const place = placeOf(notification);
    if (!place || !inbox) return;
    void inbox.read(notification);
    await tick();
    goToPlace(router, place);
    revealing?.();
    const commentId = notification.subject?.commentId;
    revealing = commentId ? revealComment(commentId) : undefined;
    await tick();
    settleFocus();
  }

  /** The focus, left on nothing by the bell that closed, goes to the card shown, else to the page. */
  function settleFocus(): void {
    const at = document.activeElement;
    if (at instanceof HTMLElement && at !== document.body && at.isConnected) return;
    focusThePlace();
  }
</script>

{#if inbox}
  <NotificationBell
    {inbox}
    locale={workspace.locale}
    {hrefOf}
    onGo={(notification: Notification) => void go(notification)}
    {sourceOf}
    canPrefetch={workspace.entered === 'ready' && workspace.info !== undefined}
  />
{/if}
