<!--
  Initial scope picker shown in `TemplatePicker` when creating a private board
  or wiki in a shared workspace: lets the creator optionally pick workspace
  members and teams to include atomically in the create request
  (`InitialContainerMembers`), capped at `INITIAL_MEMBERS_MAX` (200) each.
-->
<script lang="ts">
  import { SvelteMap, SvelteSet } from 'svelte/reactivity';

  import UserPlusIcon from '@lucide/svelte/icons/user-plus';
  import XIcon from '@lucide/svelte/icons/x';

  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { userDisplayName } from '$lib/logic/users.ts';
  import {
    INITIAL_MEMBERS_MAX,
    type ContainerRole,
    type InitialContainerMember,
    type InitialContainerTeam,
    type User,
  } from '$lib/state/backend.ts';
  import { administers, peopleOf } from '$lib/state/people.ts';
  import type { WorkspaceMember } from '$lib/state/people-types.ts';
  import type { Team, TeamRole } from '$lib/state/team-types.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';
  import { Input } from '$lib/ui/input/index.js';

  interface Props {
    workspace: Workspace;
    users: InitialContainerMember[];
    teams: InitialContainerTeam[];
  }

  let { workspace, users = $bindable([]), teams = $bindable([]) }: Props = $props();

  const uid = $props.id();
  const USER_ROLES: readonly ContainerRole[] = ['admin', 'editor', 'commenter', 'viewer'];
  const TEAM_ROLES: readonly TeamRole[] = ['editor', 'commenter', 'viewer'];
  const ROLE_LABELS: Record<ContainerRole, () => string> = {
    admin: () => m['BoardMember.roleAdmin'](),
    editor: () => m['BoardMember.roleEditor'](),
    commenter: () => m['BoardMember.roleCommenter'](),
    viewer: () => m['BoardMember.roleViewer'](),
  };

  let query = $state('');
  let searched = $state.raw<User[]>([]);
  let knownMembers = $state.raw<WorkspaceMember[]>([]);
  let workspaceTeams = $state.raw<Team[]>([]);
  let chosenTeamId = $state('');
  let chosenTeamRole = $state<TeamRole>('editor');
  let directoryGen = 0;
  let searchGen = 0;

  const access = $derived(peopleOf(workspace));
  const meId = $derived(workspace.me?.id);
  const creatorName = $derived(workspace.me ? userDisplayName(workspace.me) : '');
  const guestIds = $derived(
    new Set(knownMembers.filter((one) => one.role === 'guest').map((one) => one.userId)),
  );
  const selectedUserIds = $derived(new Set(users.map((entry) => entry.userId)));
  const selectedTeamIds = $derived(new Set(teams.map((entry) => entry.teamId)));
  const usersAtCap = $derived(users.length >= INITIAL_MEMBERS_MAX);
  const teamsAtCap = $derived(teams.length >= INITIAL_MEMBERS_MAX);

  /** Known workspace people by ID (workers + any guests read via `People.members`). */
  const directoryById = $derived.by(() => {
    const byId = new SvelteMap<string, { id: string; label: string; username: string }>();
    for (const person of workspace.workspaceUsers) {
      byId.set(person.id, {
        id: person.id,
        label: userDisplayName(person),
        username: person.username,
      });
    }
    for (const person of searched) {
      if (!byId.has(person.id)) {
        byId.set(person.id, {
          id: person.id,
          label: userDisplayName(person),
          username: person.username,
        });
      }
    }
    for (const member of knownMembers) {
      if (!byId.has(member.userId)) {
        byId.set(member.userId, {
          id: member.userId,
          label: userDisplayName(member),
          username: member.username,
        });
      }
    }
    return byId;
  });

  const userCandidates = $derived.by(() => {
    const trimmed = query.trim().toLowerCase();
    const base = trimmed === '' ? [...directoryById.values()] : [];
    if (trimmed !== '') {
      const seen = new SvelteSet<string>();
      for (const person of searched) {
        seen.add(person.id);
        base.push({ id: person.id, label: userDisplayName(person), username: person.username });
      }
      for (const member of knownMembers) {
        if (seen.has(member.userId)) continue;
        const label = userDisplayName(member);
        if (
          label.toLowerCase().includes(trimmed) ||
          member.username.toLowerCase().includes(trimmed)
        ) {
          seen.add(member.userId);
          base.push({ id: member.userId, label, username: member.username });
        }
      }
    }
    return base
      .filter((person) => person.id !== meId && !selectedUserIds.has(person.id))
      .slice(0, 10);
  });

  const teamCandidates = $derived(workspaceTeams.filter((team) => !selectedTeamIds.has(team.id)));

  const teamById = $derived(new Map(workspaceTeams.map((team) => [team.id, team])));

  function rolesForUser(userId: string): readonly ContainerRole[] {
    return guestIds.has(userId) ? TEAM_ROLES : USER_ROLES;
  }

  function labelOfUser(userId: string): string {
    return directoryById.get(userId)?.label ?? workspace.userName(userId) ?? userId;
  }

  function addUser(userId: string): void {
    if (usersAtCap || userId === meId || selectedUserIds.has(userId)) return;
    users = [...users, { userId, role: 'editor' }];
  }

  function setUserRole(userId: string, role: ContainerRole): void {
    const safeRole: ContainerRole = guestIds.has(userId) && role === 'admin' ? 'editor' : role;
    users = users.map((entry) => (entry.userId === userId ? { ...entry, role: safeRole } : entry));
  }

  function removeUser(userId: string): void {
    users = users.filter((entry) => entry.userId !== userId);
  }

  function addTeam(): void {
    if (teamsAtCap || !chosenTeamId || selectedTeamIds.has(chosenTeamId)) return;
    teams = [...teams, { teamId: chosenTeamId, role: chosenTeamRole }];
    chosenTeamId = '';
  }

  function setTeamRole(teamId: string, role: TeamRole): void {
    teams = teams.map((entry) => (entry.teamId === teamId ? { ...entry, role } : entry));
  }

  function removeTeam(teamId: string): void {
    teams = teams.filter((entry) => entry.teamId !== teamId);
  }

  $effect(() => {
    const workspaceId = workspace.info?.id;
    const peopleAccess = access;
    const canReadMembers = administers(workspace);
    const gen = ++directoryGen;
    knownMembers = [];
    workspaceTeams = [];
    if (!workspaceId || !peopleAccess) return;
    if (canReadMembers) {
      void peopleAccess.people.members(workspaceId).then(
        (members) => {
          if (gen !== directoryGen) return;
          knownMembers = members;
          // Ensure any workspace guest picked before directory loaded cannot hold admin.
          const guests = new Set(
            members.filter((one) => one.role === 'guest').map((o) => o.userId),
          );
          if (users.some((entry) => guests.has(entry.userId) && entry.role === 'admin')) {
            users = users.map((entry) =>
              guests.has(entry.userId) && entry.role === 'admin'
                ? { ...entry, role: 'editor' }
                : entry,
            );
          }
        },
        // dropped: directory guests are optional; workspace.workspaceUsers still populates non-guests
        () => undefined,
      );
    }
    if (peopleAccess.people.teams) {
      void peopleAccess.people.teams.list(workspaceId).then(
        (list) => {
          if (gen === directoryGen) workspaceTeams = list;
        },
        // dropped: optional workspace teams list; direct member selection remains usable
        () => undefined,
      );
    }
    return () => {
      directoryGen += 1;
    };
  });

  $effect(() => {
    const trimmed = query.trim();
    const gen = ++searchGen;
    if (!trimmed) {
      searched = [];
      return;
    }
    void workspace.searchUsers(trimmed).then(
      (results) => {
        if (gen === searchGen) searched = results;
      },
      // dropped: search failure falls back quietly to already-loaded directory entries
      () => undefined,
    );
    return () => {
      searchGen += 1;
    };
  });
</script>

<section
  class="grid gap-3 rounded-lg border bg-card p-3"
  style="word-break: keep-all"
  aria-labelledby="{uid}-heading"
  data-testid="new-private-members"
>
  <div class="grid gap-1">
    <h3 id="{uid}-heading" class="text-sm font-medium">{m.new_private_members_title()}</h3>
    <p class="text-xs text-muted-foreground">{m.new_private_members_hint()}</p>
    {#if creatorName}
      <p class="text-xs text-muted-foreground" data-testid="new-private-members-creator">
        {m.new_private_members_you_admin({ name: creatorName })}
      </p>
    {/if}
  </div>

  <div class="grid gap-2">
    <label for="{uid}-search" class="text-xs font-medium text-muted-foreground">
      {m.new_private_members_people_label()}
    </label>
    {#if users.length > 0}
      <ul class="grid gap-1" data-testid="new-private-members-selected-users">
        {#each users as entry (entry.userId)}
          {@const name = labelOfUser(entry.userId)}
          {@const isGuestUser = guestIds.has(entry.userId)}
          <li
            class="flex min-h-8 flex-wrap items-center justify-between gap-2 roomy:min-h-touch"
            data-testid="new-private-member-row"
            data-user-id={entry.userId}
          >
            <span class="flex min-w-0 flex-1 items-center gap-2 text-sm">
              <span class="min-w-0 truncate" translate="no">{name}</span>
              {#if isGuestUser}
                <span class="shrink-0 text-xs text-muted-foreground">
                  {m.new_private_members_guest_tag()}
                </span>
              {/if}
            </span>
            <div class="flex shrink-0 items-center gap-2">
              <select
                class="h-8 max-w-full min-w-0 rounded-lg border border-input-border bg-transparent pr-8 pl-2 text-base text-foreground focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/50 focus-visible:outline-none disabled:opacity-60 dark:bg-input/30 fine:md:text-sm roomy:min-h-touch"
                aria-label={m.new_private_members_role_of({ name })}
                value={entry.role}
                onchange={(event) => {
                  setUserRole(entry.userId, event.currentTarget.value as ContainerRole);
                }}
              >
                {#each rolesForUser(entry.userId) as option (option)}
                  <option value={option}>{ROLE_LABELS[option]()}</option>
                {/each}
              </select>
              <IconButton
                label={m.new_private_members_remove_of({ name })}
                class="text-muted-foreground"
                onclick={() => {
                  removeUser(entry.userId);
                }}
              >
                <XIcon />
              </IconButton>
            </div>
          </li>
        {/each}
      </ul>
    {/if}

    <Input
      id="{uid}-search"
      type="search"
      bind:value={query}
      placeholder={m.new_private_members_people_search()}
      aria-label={m.new_private_members_people_search()}
      autocomplete="off"
      disabled={usersAtCap}
      data-testid="new-private-members-search"
      class="text-base roomy:h-touch"
    />

    {#if usersAtCap}
      <p class="text-xs text-muted-foreground" role="status">
        {m.new_private_members_people_limit({ limit: INITIAL_MEMBERS_MAX })}
      </p>
    {:else if userCandidates.length > 0}
      <ul class="grid gap-1" data-testid="new-private-members-candidates">
        {#each userCandidates as person (person.id)}
          {@const isGuestUser = guestIds.has(person.id)}
          <li class="flex min-h-8 items-center justify-between gap-2 roomy:min-h-touch">
            <span class="flex min-w-0 flex-1 items-center gap-2 text-sm">
              <span class="min-w-0 truncate" translate="no">{person.label}</span>
              {#if isGuestUser}
                <span class="shrink-0 text-xs text-muted-foreground">
                  {m.new_private_members_guest_tag()}
                </span>
              {/if}
            </span>
            <Button
              type="button"
              variant="outline"
              size="sm"
              class="shrink-0 roomy:min-h-touch"
              data-testid="new-private-member-add"
              data-user-id={person.id}
              onclick={() => {
                addUser(person.id);
              }}
            >
              <UserPlusIcon aria-hidden="true" />
              {m.new_private_members_people_add()}
            </Button>
          </li>
        {/each}
      </ul>
    {:else if users.length === 0}
      <p class="text-xs text-muted-foreground">{m.new_private_members_people_empty()}</p>
    {/if}
  </div>

  {#if workspaceTeams.length > 0}
    <div class="grid gap-2 border-t pt-3">
      <p class="text-xs font-medium text-muted-foreground">
        {m.new_private_members_teams_label()}
      </p>
      {#if teams.length > 0}
        <ul class="grid gap-1" data-testid="new-private-members-selected-teams">
          {#each teams as entry (entry.teamId)}
            {@const team = teamById.get(entry.teamId)}
            {@const name = team?.name ?? entry.teamId}
            <li
              class="flex min-h-8 flex-wrap items-center justify-between gap-2 roomy:min-h-touch"
              data-testid="new-private-team-row"
              data-team-id={entry.teamId}
            >
              <span class="flex min-w-0 flex-1 items-center gap-2 text-sm">
                <span class="min-w-0 truncate" translate="no">{name}</span>
                {#if team}
                  <span class="shrink-0 text-xs text-muted-foreground">
                    ({team.members.length})
                  </span>
                {/if}
              </span>
              <div class="flex shrink-0 items-center gap-2">
                <select
                  class="h-8 max-w-full min-w-0 rounded-lg border border-input-border bg-transparent pr-8 pl-2 text-base text-foreground focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/50 focus-visible:outline-none disabled:opacity-60 dark:bg-input/30 fine:md:text-sm roomy:min-h-touch"
                  aria-label={m.new_private_members_role_of({ name })}
                  value={entry.role}
                  onchange={(event) => {
                    setTeamRole(entry.teamId, event.currentTarget.value as TeamRole);
                  }}
                >
                  {#each TEAM_ROLES as option (option)}
                    <option value={option}>{ROLE_LABELS[option]()}</option>
                  {/each}
                </select>
                <IconButton
                  label={m.new_private_members_remove_of({ name })}
                  class="text-muted-foreground"
                  onclick={() => {
                    removeTeam(entry.teamId);
                  }}
                >
                  <XIcon />
                </IconButton>
              </div>
            </li>
          {/each}
        </ul>
      {/if}

      {#if teamsAtCap}
        <p class="text-xs text-muted-foreground" role="status">
          {m.new_private_members_teams_limit({ limit: INITIAL_MEMBERS_MAX })}
        </p>
      {:else if teamCandidates.length > 0}
        <div class="flex flex-wrap gap-2">
          <select
            class="h-8 max-w-full min-w-0 flex-1 rounded-lg border border-input-border bg-transparent pr-8 pl-2 text-base text-foreground focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/50 focus-visible:outline-none disabled:opacity-60 dark:bg-input/30 fine:md:text-sm roomy:min-h-touch"
            aria-label={m.new_private_members_teams_choose()}
            bind:value={chosenTeamId}
            data-testid="new-private-team-select"
          >
            <option value="">{m.new_private_members_teams_choose()}</option>
            {#each teamCandidates as team (team.id)}
              <option value={team.id}>{team.name}</option>
            {/each}
          </select>
          <select
            class="h-8 max-w-full min-w-0 rounded-lg border border-input-border bg-transparent pr-8 pl-2 text-base text-foreground focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/50 focus-visible:outline-none disabled:opacity-60 dark:bg-input/30 fine:md:text-sm roomy:min-h-touch"
            aria-label={m.new_private_members_teams_role()}
            bind:value={chosenTeamRole}
            data-testid="new-private-team-role"
          >
            {#each TEAM_ROLES as option (option)}
              <option value={option}>{ROLE_LABELS[option]()}</option>
            {/each}
          </select>
          <Button
            type="button"
            variant="outline"
            size="sm"
            class="roomy:min-h-touch"
            disabled={!chosenTeamId}
            data-testid="new-private-team-add"
            onclick={addTeam}
          >
            <UserPlusIcon aria-hidden="true" />
            {m.new_private_members_people_add()}
          </Button>
        </div>
      {/if}
    </div>
  {/if}
</section>
