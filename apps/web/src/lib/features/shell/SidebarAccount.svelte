<!-- The reader, at the foot of the sidebar (`Sidebar.svelte`): the button that opens the settings. -->
<script lang="ts">
  import Avatar from '$lib/components/avatar/Avatar.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';

  let { workspace, onOpenSettings }: { workspace: Workspace; onOpenSettings: () => void } =
    $props();

  const myName = $derived(
    (workspace.me && workspace.userName(workspace.me.id)) ?? m['centerPanel.unknown-user'](),
  );
</script>

<button
  type="button"
  data-testid="open-settings"
  aria-label={m.shell_account_of({ name: myName })}
  aria-haspopup="dialog"
  class="flex min-h-8 w-full items-center gap-2 rounded-md px-2 text-left hover:bg-sidebar-accent roomy:min-h-touch"
  onclick={onOpenSettings}
>
  <Avatar
    name={myName}
    colorKey={workspace.me?.id}
    locale={workspace.locale}
    decorative
    class="size-5"
  />
  <span class="min-w-0 flex-1 truncate">{myName}</span>
</button>
