<!--
  What the shell says of a dropped connection, over the pane: that the page, trip, article
  or deck shown is a copy kept on this browser, and which changes made meanwhile the server
  would not take. It also has what waits sent (`Offline.send`): once the workspaces are
  there, when the connection is back, and when the reader comes back to the window.
-->
<script lang="ts">
  import { untrack } from 'svelte';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { paneCovered } from '$lib/layout/over-pane.svelte.ts';
  import { displayDate, displayTime } from '$lib/logic/format.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';

  import type { Router } from './router.svelte.ts';

  let { workspace, router }: { workspace: Workspace; router: Router } = $props();

  const offline = $derived(workspace.backend.offline);
  /** What is shown that a copy may stand in for; of a workspace, its due flashcards. */
  const shown = $derived.by(() => {
    const { route } = router;
    const open = workspace.activeContainer;
    switch (route.kind) {
      case 'wiki':
        return (open?.kind === 'wiki' ? open.pagesInSight : undefined) ?? [route.pageId];
      case 'trip':
        return [route.tripId, open?.kind === 'trip' ? open.openNoteId : undefined];
      case 'reader':
        return [route.readerItemId];
      case 'reviewsToday':
        return [route.workspaceId];
      default:
        return [];
    }
  });
  /** When the copy shown was saved, or the older of two. */
  const savedAt = $derived(
    shown
      .flatMap((id) => (id === undefined ? [] : (offline?.copies.get(id) ?? [])))
      .sort((one, other) => one - other)[0],
  );
  const moment = $derived({
    locale: workspace.locale,
    timeZone: workspace.regional.timeZone,
    hourCycle: workspace.regional.hourCycle,
  });
  const refused = $derived(offline?.refused.length ?? 0);

  function send(back = false): void {
    void offline?.send((error) => workspace.ends(error), back);
  }

  $effect(() => {
    if (workspace.status === 'ready') untrack(send);
  });
</script>

<svelte:window
  ononline={() => {
    send(true);
  }}
  onfocus={() => {
    send();
  }}
/>

{#if offline}
  <!-- There before what it says, so that a screen reader hears it come. -->
  <div class="shrink-0" role="status" inert={paneCovered()}>
    {#if savedAt !== undefined}
      <p
        class="border-b bg-muted/60 px-4 py-2 text-xs text-muted-foreground"
        data-testid="offline-cached-notice"
      >
        {m.offline_copy_notice({
          time: displayTime(savedAt, moment),
          date: displayDate(savedAt, moment),
        })}
      </p>
    {/if}
    {#if refused > 0}
      <div
        class="flex flex-wrap items-center justify-between gap-2 border-b bg-muted/60 px-4 py-2 text-sm"
        data-testid="offline-refused"
      >
        <p class="min-w-0 flex-1">
          {refused === 1
            ? m.offline_changes_refused_one()
            : m.offline_changes_refused({ count: refused })}
        </p>
        <Button
          type="button"
          variant="outline"
          size="sm"
          class="shrink-0 roomy:min-h-touch"
          onclick={() => {
            offline.refused = [];
          }}
        >
          {m.app_problem_dismiss()}
        </Button>
      </div>
    {/if}
  </div>
{/if}
