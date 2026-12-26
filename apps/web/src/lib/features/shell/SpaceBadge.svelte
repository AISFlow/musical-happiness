<!--
  Where the page is, at the head of the top bar: an understated lock badge for
  the reader's own space, a shared space by its organization's name
  (`space-names.ts`, from where two kanban columns fit; from `view-row` where a
  finger needs larger buttons), and from `view-row` "Guest" for a reader who is only
  a guest there (below it `TopBar` says so in a row of its own).

  A name gives way to the title beside it, down to nothing; the lock, "Guest" and
  the stroke after them do not, and nothing of the badge lies on the title.
-->
<script lang="ts">
  import LockIcon from '@lucide/svelte/icons/lock';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { pane } from '$lib/layout/room.svelte.ts';
  import { isOwnSpace } from '$lib/state/backend.ts';
  import { organizationNames } from '$lib/state/organization-names.svelte.ts';
  import { isGuest } from '$lib/state/people.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';

  import { spaceName } from './space-names.ts';

  let { workspace }: { workspace: Workspace } = $props();

  const orgNames = $derived(organizationNames(workspace));
  $effect(() => {
    orgNames.follow(workspace.workspaces);
  });

  const shown = $derived(workspace.info);
  const name = $derived(
    spaceName(shown, workspace.workspaces, (orgId: string | undefined) => orgNames.of(orgId)),
  );
  const guest = $derived(isGuest(workspace));
  const guestBelow = $derived(pane.measured && !pane.row);
</script>

{#snippet spaceTitle(when: string)}
  <!-- The track is what lets the name shrink to nothing while the badge around it, by its own least width, keeps the rest. -->
  <span class={['grid grid-cols-[minmax(0,max-content)] text-sm text-muted-foreground', when]}>
    <span class="truncate">{name}</span>
  </span>
{/snippet}

{#if shown && (isOwnSpace(shown) || (guest && !guestBelow) || pane.columns)}
  <span
    class={[
      'flex shrink-[2] items-center gap-1 pl-1',
      !isOwnSpace(shown) && 'roomy:@max-view-row/pane:hidden',
    ]}
    data-testid="space-badge"
  >
    {#if isOwnSpace(shown)}
      <span
        data-own-space
        data-testid="own-space-badge"
        class="flex items-center gap-1 text-muted-foreground"
      >
        <LockIcon class="size-4 shrink-0" aria-hidden="true" />
        {@render spaceTitle('@max-columns/pane:sr-only')}
      </span>
    {:else}
      {@render spaceTitle('@max-columns/pane:hidden')}
    {/if}
    {#if guest && !guestBelow}
      <span
        class="shrink-0 rounded-md border px-1.5 py-0.5 text-xs whitespace-nowrap text-muted-foreground"
        data-testid="guest-badge"
      >
        {m.people_role_guest()}
      </span>
    {/if}
    <span aria-hidden="true" class="hidden text-muted-foreground/60 @columns/pane:inline">/</span>
  </span>
{/if}
