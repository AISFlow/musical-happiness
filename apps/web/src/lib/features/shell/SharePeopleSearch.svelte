<!--
  Adding people of the workspace to a board or a wiki, in its share dialog
  (ShareDialog.svelte): the workspace's oldest ten until something is typed, then
  the ten the server finds by name (D2); members are left out. A search that finds
  nobody offers who may invite to the workspace to invite somebody new.

  Drawn anew each time the dialog opens, it starts with a fresh search.
-->
<script lang="ts">
  import UserPlusIcon from '@lucide/svelte/icons/user-plus';

  import Avatar from '$lib/components/avatar/Avatar.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { userDisplayName } from '$lib/logic/users.ts';
  import type { ContainerRole, User } from '$lib/state/backend.ts';
  import type { Shareable } from '$lib/state/member-writes.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';
  import { Input } from '$lib/ui/input/index.js';

  import { invitesPeople, peopleOpener } from './people-opener.svelte.ts';

  interface Props {
    workspace: Workspace;
    shareable: Shareable;
    workspaceName: string;
    /** The role a person is added with. */
    role: ContainerRole;
    /** The search field: the focus goes to it from a row that goes away. */
    field?: HTMLInputElement | null;
    /** Closes the share dialog, for the people dialog that opens. */
    onInvite: () => void;
  }

  let {
    workspace,
    shareable,
    workspaceName,
    role,
    field = $bindable(null),
    onInvite,
  }: Props = $props();

  let query = $state('');
  let found = $state.raw<User[]>([]);
  /** Readings of `found` begun: the latest is the one that counts. */
  let searches = 0;

  const candidates = $derived(
    (query.trim() === '' ? workspace.workspaceUsers : found).filter(
      (user) => !shareable.members.some((member) => member.userId === user.id && !member.synthetic),
    ),
  );
  const nobody = $derived(candidates.length === 0 && query.trim() !== '');

  async function search(text: string): Promise<void> {
    searches += 1;
    const reading = searches;
    if (text.trim() === '') {
      found = [];
      return;
    }
    const answer = await workspace.searchUsers(text.trim());
    if (reading === searches) found = answer;
  }

  /** The row that held the focus goes away: the focus goes to the search. */
  async function addMember(user: User): Promise<void> {
    field?.focus();
    await shareable.addMember(user.id, role);
  }

  /** The shell's opener of the people dialog: nobody found may be invited to the workspace. */
  const opener = peopleOpener();
  const invites = $derived(opener !== undefined && invitesPeople(workspace));

  function inviteSomebody(): void {
    onInvite();
    if (opener) opener.open = true;
  }
</script>

<Input
  bind:ref={field}
  type="search"
  bind:value={query}
  oninput={() => void search(query)}
  autocomplete="off"
  aria-label={m['ShareBoard.searchPlaceholder']()}
  placeholder={m['ShareBoard.searchPlaceholder']()}
  data-testid="share-search"
  class="roomy:h-touch roomy:text-base"
/>
{#if candidates.length > 0}
  <ul class="grid grid-cols-1 gap-1" data-testid="share-candidates">
    {#each candidates as user (user.id)}
      {@const name = userDisplayName(user)}
      <li class="flex min-h-8 items-center gap-2 roomy:min-h-touch">
        <Avatar {name} colorKey={user.id} locale={workspace.locale} decorative />
        <span class="min-w-0 flex-1 truncate">{name}</span>
        <Button
          variant="outline"
          size="sm"
          class="roomy:min-h-touch"
          aria-label={m.share_add({ name })}
          onclick={() => void addMember(user)}
        >
          <UserPlusIcon aria-hidden="true" />
          {m.share_add_short()}
        </Button>
      </li>
    {/each}
  </ul>
{/if}
<!-- In the page from the start: a live region that appears with its words is often not read. -->
<p class="text-muted-foreground empty:hidden" role="status">
  {nobody ? m.share_nobody_found({ workspace: workspaceName }) : ''}
</p>
{#if invites && nobody}
  <Button
    variant="outline"
    class="justify-self-start roomy:min-h-touch"
    aria-haspopup="dialog"
    data-testid="share-invite-member"
    onclick={inviteSomebody}
  >
    <UserPlusIcon aria-hidden="true" />
    {m.share_invite_member()}
  </Button>
{/if}
