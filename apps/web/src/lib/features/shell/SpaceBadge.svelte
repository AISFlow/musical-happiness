<!--
  Where the page is, at the head of the top bar: the reader's own space with a
  lock (the lock alone in a narrow pane), a shared space by its organization's
  name (`space-names.ts`), and "Guest" for a reader who is only a guest there.
  In a narrow pane (a phone) the shared space's name is kept to a few words'
  width and cut short, so that the title beside it keeps its room; all of it
  is in its tooltip.
-->
<script lang="ts">
  import LockIcon from '@lucide/svelte/icons/lock';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { isGuest, isOwnSpace, organizationNames, type Workspace } from '$lib/state/index.ts';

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
</script>

{#if shown}
  <span class="flex min-w-0 shrink-[2] items-center gap-1 pl-1" data-testid="space-badge">
    {#if isOwnSpace(shown)}
      <span class="flex shrink-0 items-center gap-1 text-sm text-muted-foreground" data-own-space>
        <LockIcon class="size-4" aria-hidden="true" />
        <span class="sr-only @columns/pane:not-sr-only">{name}</span>
      </span>
    {:else}
      <span
        class="max-w-28 min-w-0 truncate text-xs text-muted-foreground @columns/pane:max-w-none @columns/pane:text-sm"
        title={name}
        data-testid="space-badge-name"
      >
        {name}
      </span>
    {/if}
    {#if guest}
      <span
        class="shrink-0 rounded-md border px-1.5 py-0.5 text-xs text-muted-foreground"
        data-testid="guest-badge"
      >
        {m.people_role_guest()}
      </span>
    {/if}
    <!-- The lock alone on a phone needs no slash after it; a name does. -->
    <span
      aria-hidden="true"
      class={[
        'text-muted-foreground/60',
        isOwnSpace(shown) && !guest && 'hidden @columns/pane:inline',
      ]}
    >
      /
    </span>
  </span>
{/if}
