/**
 * Atomic initial-members scope picker (`5d`) and title length bound (`B27`):
 * - `INITIAL_MEMBERS_MAX` matches `contracts/openapi.json` (`InitialContainerMembers`).
 * - `newBoardOf` / `newWikiOf` serialize `members: { users, teams }` on create.
 * - `MemoryBackend` validates & persists initial users/teams atomically (including 403 `guest_role_limit`).
 * - `TemplatePicker` + `NewInitialMembersPicker` shows only for private shared creation,
 *   excludes creator, restricts workspace guests off `admin`, supports teams & 200-cap,
 *   and enforces `CONTAINERS.titleMaxChars`.
 */
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';

import { cleanup, fireEvent, render, screen, within } from '@testing-library/svelte';
import { tick } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { CONTAINERS } from '$lib/api/contract-bounds.ts';
import { newBoardOf } from '$lib/api/convert.ts';
import { ServerWikis } from '$lib/api/wikis.ts';
import { makeNew } from '$lib/features/shell/new-container.ts';
import NewInitialMembersPicker from '$lib/features/shell/NewInitialMembersPicker.svelte';
import TemplatePicker from '$lib/features/shell/TemplatePicker.svelte';
import {
  INITIAL_MEMBERS_MAX,
  isBackendError,
  type InitialContainerMember,
  type InitialContainerTeam,
} from '$lib/state/backend.ts';
import { MemoryBackend } from '$lib/state/memory/backend.ts';
import { seedWorld } from '$lib/state/memory/seed.ts';
import type { ContainerDraft, NewKind } from '$lib/state/new-container.ts';
import { providePeople } from '$lib/state/people.ts';
import type { People, WorkspaceMember } from '$lib/state/people-types.ts';
import type { Team, Teams } from '$lib/state/team-types.ts';
import { firstKanban } from '$lib/state/workspace-entry.ts';
import { Workspace } from '$lib/state/workspace.svelte.ts';

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

const TEAM_DESIGN: Team = {
  id: '01930000-0000-7000-8000-00000000t001',
  workspaceId: 'w1',
  name: 'Design',
  members: [{ userId: 'u2', username: 'grace', displayName: 'Grace' }],
};

describe('5d initial container members contract, API, and memory double', () => {
  it('pins INITIAL_MEMBERS_MAX to contracts/openapi.json InitialContainerMembers maxItems', () => {
    const specPath = resolve(process.cwd(), '../../contracts/openapi.json');
    const spec = JSON.parse(readFileSync(specPath, 'utf8')) as {
      components: {
        schemas: {
          InitialContainerMembers: {
            properties: {
              users: { maxItems: number };
              teams: { maxItems: number };
            };
          };
        };
      };
    };
    const schema = spec.components.schemas.InitialContainerMembers.properties;
    expect(INITIAL_MEMBERS_MAX).toBe(schema.users.maxItems);
    expect(INITIAL_MEMBERS_MAX).toBe(schema.teams.maxItems);
  });

  it('serializes InitialContainerMembers on NewBoard and NewWiki when non-empty and omits when empty', async () => {
    const view = firstKanban([], 'Board');
    const members = {
      users: [{ userId: 'u2', role: 'editor' as const }],
      teams: [{ teamId: TEAM_DESIGN.id, role: 'viewer' as const }],
    };
    expect(
      newBoardOf({ title: 'Priv', visibility: 'private', scaffold: true, members }, view),
    ).toMatchObject({
      visibility: 'private',
      scaffold: true,
      members,
    });
    expect(
      newBoardOf(
        {
          title: 'Empty',
          visibility: 'private',
          scaffold: true,
          members: { users: [], teams: [] },
        },
        view,
      ).members,
    ).toBeUndefined();

    const sent: unknown[] = [];
    const wikis = new ServerWikis(
      (_path, _params, options) => {
        sent.push(options?.json);
        return Promise.resolve({
          id: 'wiki-1',
          workspaceId: 'w1',
          kind: 'wiki',
          visibility: 'private',
          minimumRole: 'editor',
          title: 'Spec',
          description: '',
          icon: '',
          createdBy: 'u1',
          modifiedBy: 'u1',
          createdAt: 1,
          updatedAt: 1,
          isTemplate: false,
          cardProperties: [],
        } as never);
      },
      () => undefined,
    );
    await wikis.createWiki('w1', { title: 'Spec', visibility: 'private', members });
    expect(sent[0]).toMatchObject({ title: 'Spec', visibility: 'private', members });
    await wikis.createWiki('w1', {
      title: 'Empty',
      visibility: 'private',
      members: { users: [], teams: [] },
    });
    expect((sent[1] as { members?: unknown }).members).toBeUndefined();
  });

  it('adds initial users and teams atomically in MemoryBackend and rejects guest admin with 403 guest_role_limit', async () => {
    const { world, readerId } = seedWorld([]);
    const backend = new MemoryBackend(world, readerId);
    const otherId = [...world.workspaceMembers].find((id) => id !== readerId);
    if (!otherId) throw new Error('expected another workspace member');

    const { board } = await backend.createBoard(
      world.workspace.id,
      {
        title: 'Private Project',
        visibility: 'private',
        scaffold: true,
        members: {
          users: [{ userId: otherId, role: 'commenter' }],
          teams: [{ teamId: TEAM_DESIGN.id, role: 'editor' }],
        },
      },
      firstKanban([], 'Board'),
    );
    const boardMembers = await backend.members(board.id);
    expect(boardMembers.find((m) => m.userId === readerId)?.role).toBe('admin');
    expect(boardMembers.find((m) => m.userId === otherId)?.role).toBe('commenter');
    expect(world.containerTeams.get(board.id)).toEqual([
      { teamId: TEAM_DESIGN.id, role: 'editor' },
    ]);

    // Workspace guest granted `admin` fails atomically without creating an orphan wiki.
    const guestId = '01930000-0000-7000-8000-00000000g999';
    world.users.set(guestId, {
      id: guestId,
      username: 'guest-user',
      displayName: 'Guest User',
      email: '',
      createdAt: 1,
      updatedAt: 1,
    });
    world.workspaceMembers.add(guestId);
    world.workspaceGuests.add(guestId);
    const beforeCount = world.containers.size;
    let caught: unknown;
    try {
      await backend.wiki.createWiki(world.workspace.id, {
        title: 'Bad Wiki',
        visibility: 'private',
        members: { users: [{ userId: guestId, role: 'admin' }] },
      });
    } catch (error) {
      caught = error;
    }
    expect(
      isBackendError(caught) && caught.status === 403 && caught.reason === 'guest_role_limit',
    ).toBe(true);
    expect(world.containers.size).toBe(beforeCount);

    // Inherited team grants authorize members in `world.teamMembers` on private containers.
    const teamMemberId = '01930000-0000-7000-8000-00000000u777';
    world.users.set(teamMemberId, {
      id: teamMemberId,
      username: 'team-member',
      displayName: 'Team Member',
      email: '',
      createdAt: 1,
      updatedAt: 1,
    });
    world.workspaceMembers.add(teamMemberId);
    world.teamMembers.set(TEAM_DESIGN.id, new Set([teamMemberId]));
    const teamWiki = await backend.wiki.createWiki(world.workspace.id, {
      title: 'Team Private Wiki',
      visibility: 'private',
      members: { teams: [{ teamId: TEAM_DESIGN.id, role: 'editor' }] },
    });
    const teamMemberBackend = new MemoryBackend(world, teamMemberId);
    const inheritedRead = await teamMemberBackend.container(teamWiki.id);
    expect(inheritedRead.permissions.canEdit).toBe(true);
    expect((await teamMemberBackend.myPermissions(teamWiki.id)).canEdit).toBe(true);

    // Teams cannot hold `admin`, and > 200 users or > 200 teams are refused with 400.
    await expect(
      backend.wiki.createWiki(world.workspace.id, {
        title: 'Bad Team Role',
        visibility: 'private',
        members: { teams: [{ teamId: TEAM_DESIGN.id, role: 'admin' as never }] },
      }),
    ).rejects.toMatchObject({ status: 400 });
    await expect(
      backend.wiki.createWiki(world.workspace.id, {
        title: 'Too Many Users',
        visibility: 'private',
        members: {
          users: Array.from({ length: INITIAL_MEMBERS_MAX + 1 }, (_, i) => ({
            userId: `u-${i}`,
            role: 'viewer' as const,
          })),
        },
      }),
    ).rejects.toMatchObject({ status: 400 });
    await expect(
      backend.wiki.createWiki(world.workspace.id, {
        title: 'Too Many Teams',
        visibility: 'private',
        members: {
          teams: Array.from({ length: INITIAL_MEMBERS_MAX + 1 }, (_, i) => ({
            teamId: `t-${i}`,
            role: 'viewer' as const,
          })),
        },
      }),
    ).rejects.toMatchObject({ status: 400 });
  });
});

describe('TemplatePicker + NewInitialMembersPicker UI', () => {
  async function makeSharedWorkspace() {
    const { world, readerId } = seedWorld([]);
    const guestId = '01930000-0000-7000-8000-00000000g123';
    world.users.set(guestId, {
      id: guestId,
      username: 'guest-kim',
      displayName: 'Guest Kim',
      email: '',
      createdAt: 1,
      updatedAt: 1,
    });
    world.workspaceMembers.add(guestId);
    world.workspaceGuests.add(guestId);
    const backend = new MemoryBackend(world, readerId);
    const workspace = new Workspace({ backend, locale: () => 'en' });
    await workspace.load(world.workspace.id);
    if (workspace.info) workspace.info = { ...workspace.info, role: 'admin' };
    const otherId = [...world.workspaceMembers].find((id) => id !== readerId && id !== guestId);
    if (!otherId) throw new Error('expected non-guest teammate');
    const otherUser = world.users.get(otherId);
    if (!otherUser) throw new Error('expected regular user in world');
    const workspaceMembers: WorkspaceMember[] = [
      {
        userId: readerId,
        username: workspace.me?.username ?? 'me',
        displayName: workspace.me?.displayName ?? 'Me',
        role: 'admin',
        assignableRoles: ['admin'],
      },
      {
        userId: otherId,
        username: otherUser.username,
        displayName: otherUser.displayName,
        role: 'member',
        assignableRoles: ['admin', 'member', 'guest'],
      },
      {
        userId: guestId,
        username: 'guest-kim',
        displayName: 'Guest Kim',
        role: 'guest',
        assignableRoles: ['guest'],
      },
    ];
    const teams: Teams = {
      list: () => Promise.resolve([{ ...TEAM_DESIGN, workspaceId: world.workspace.id }]),
      create: vi.fn(),
      rename: vi.fn(),
      delete: vi.fn(),
      addMember: vi.fn(),
      removeMember: vi.fn(),
      onContainer: () => Promise.resolve([]),
      assign: vi.fn(),
      unassign: vi.fn(),
    };
    const people = {
      members: () => Promise.resolve(workspaceMembers),
      teams,
    } as Partial<People> as People;
    providePeople(workspace, { people, inviteLink: (t) => t });
    return { world, workspace, readerId, otherId, guestId };
  }

  it('shows scope picker only for private shared creation, excludes creator, caps guest roles, and passes members on create', async () => {
    const { workspace, readerId, otherId, guestId } = await makeSharedWorkspace();
    const onCreate = vi.fn<(kind: NewKind, draft: ContainerDraft) => void>();
    render(TemplatePicker, {
      props: {
        open: true,
        workspace,
        alone: false,
        workspaceName: 'Acme',
        onCreate,
        onFromTemplate: vi.fn(),
        onEditTemplate: vi.fn(),
      },
    });

    // B27: title input uses contract bound `CONTAINERS.titleMaxChars`.
    expect(screen.getByTestId('new-title')).toHaveAttribute(
      'maxlength',
      String(CONTAINERS.titleMaxChars),
    );
    // Open by default: initial scope picker is hidden.
    expect(screen.queryByTestId('new-private-members')).toBeNull();

    // Switch to private: scope picker appears.
    await fireEvent.click(screen.getByTestId('new-visibility-private'));
    const picker = await screen.findByTestId('new-private-members');
    expect(within(picker).getByTestId('new-private-members-creator')).toHaveTextContent(
      /added as admin automatically/,
    );
    // Creator is excluded from selectable candidates.
    expect(
      picker.querySelector(`[data-testid="new-private-member-add"][data-user-id="${readerId}"]`),
    ).toBeNull();

    // Pick a regular workspace member and promote them to admin once non-guest status is confirmed.
    const addOther = picker.querySelector<HTMLButtonElement>(
      `[data-testid="new-private-member-add"][data-user-id="${otherId}"]`,
    );
    if (!addOther) throw new Error('expected add button for regular teammate');
    await fireEvent.click(addOther);
    const otherRow = picker.querySelector<HTMLElement>(
      `[data-testid="new-private-member-row"][data-user-id="${otherId}"]`,
    );
    if (!otherRow) throw new Error('expected selected row for regular teammate');
    const otherRoleSelect = within(otherRow).getByRole('combobox');
    await vi.waitFor(() => {
      expect(
        within(otherRoleSelect)
          .getAllByRole('option')
          .map((o) => (o as HTMLOptionElement).value),
      ).toEqual(['admin', 'editor', 'commenter', 'viewer']);
    });
    await fireEvent.change(otherRoleSelect, { target: { value: 'admin' } });

    // Non-supporting creation targets (course, journal, trip, xlsx) are hidden while initial collaborators are picked.
    expect(screen.getByTestId('new-private-members-scope-note')).toBeInTheDocument();
    expect(screen.getByTestId('empty-board')).toBeInTheDocument();
    expect(screen.getByTestId('new-wiki')).toBeInTheDocument();
    expect(screen.queryByTestId('new-course')).toBeNull();
    expect(screen.queryByTestId('new-trip')).toBeNull();
    expect(screen.queryByTestId('new-trip-xlsx')).toBeNull();

    // Pick a workspace guest: guest tag is shown and `admin` option is never offered.
    await vi.waitFor(() => {
      expect(
        picker.querySelector(`[data-testid="new-private-member-add"][data-user-id="${guestId}"]`),
      ).not.toBeNull();
    });
    const addGuest = picker.querySelector<HTMLButtonElement>(
      `[data-testid="new-private-member-add"][data-user-id="${guestId}"]`,
    );
    if (!addGuest) throw new Error('expected add button for guest');
    await fireEvent.click(addGuest);
    const guestRow = picker.querySelector<HTMLElement>(
      `[data-testid="new-private-member-row"][data-user-id="${guestId}"]`,
    );
    if (!guestRow) throw new Error('expected selected row for guest');
    expect(guestRow).toHaveTextContent('Guest');
    const guestRoleSelect = within(guestRow).getByRole('combobox');
    expect(
      within(guestRoleSelect)
        .getAllByRole('option')
        .map((o) => (o as HTMLOptionElement).value),
    ).toEqual(['editor', 'commenter', 'viewer']);
    await fireEvent.change(guestRoleSelect, { target: { value: 'viewer' } });

    // Pick a workspace team.
    const teamSelect = await within(picker).findByTestId('new-private-team-select');
    await fireEvent.change(teamSelect, { target: { value: TEAM_DESIGN.id } });
    await fireEvent.change(within(picker).getByTestId('new-private-team-role'), {
      target: { value: 'commenter' },
    });
    await fireEvent.click(within(picker).getByTestId('new-private-team-add'));

    // Create a private wiki and verify the emitted draft carries atomic initial members.
    await fireEvent.input(screen.getByTestId('new-title'), { target: { value: 'Secret Wiki' } });
    await fireEvent.click(screen.getByTestId('new-wiki'));
    expect(onCreate).toHaveBeenCalledWith('wiki', {
      title: 'Secret Wiki',
      visibility: 'private',
      members: {
        users: [
          { userId: otherId, role: 'admin' },
          { userId: guestId, role: 'viewer' },
        ],
        teams: [{ teamId: TEAM_DESIGN.id, role: 'commenter' }],
      },
    });

    // Threading through makeNew creates the private wiki with initial members & teams atomically.
    const emittedDraft = onCreate.mock.calls[0]?.[1];
    if (!emittedDraft) throw new Error('expected emitted create draft');
    const made = await makeNew(workspace, 'wiki', emittedDraft);
    expect(made?.visibility).toBe('private');
    if (!made) throw new Error('expected created wiki');
    const members = await workspace.backend.members(made.id);
    expect(members.find((m) => m.userId === otherId)?.role).toBe('admin');
    expect(members.find((m) => m.userId === guestId)?.role).toBe('viewer');
  });

  it('hides starter kits and saved workspace templates while initial collaborators are selected and restores them when cleared', async () => {
    const { world, workspace, otherId } = await makeSharedWorkspace();
    const { board } = await workspace.backend.createBoard(
      world.workspace.id,
      { title: 'Sprint', visibility: 'open', scaffold: true },
      firstKanban([], 'Board'),
    );
    const savedTemplate = await workspace.backend.duplicateContainer(
      board.id,
      true,
      world.workspace.id,
    );
    const savedTemplateTestId = `use-template-${savedTemplate.id}`;

    render(TemplatePicker, {
      props: {
        open: true,
        workspace,
        alone: false,
        workspaceName: 'Acme',
        onCreate: vi.fn(),
        onFromTemplate: vi.fn(),
        onEditTemplate: vi.fn(),
      },
    });

    // Both starter kits and saved workspace template rows show before any collaborator is chosen.
    expect(await screen.findByTestId(savedTemplateTestId)).toBeInTheDocument();
    expect(screen.getByTestId('starter-templates')).toBeInTheDocument();

    // Switching to private with zero selected collaborators still shows both sections.
    await fireEvent.click(screen.getByTestId('new-visibility-private'));
    const picker = await screen.findByTestId('new-private-members');
    expect(screen.getByTestId('starter-templates')).toBeInTheDocument();
    expect(screen.getByTestId(savedTemplateTestId)).toBeInTheDocument();

    // Picking an initial collaborator hides both starter templates and saved workspace templates,
    // while keeping the local R&R board template that forwards initial members.
    const addOther = picker.querySelector<HTMLButtonElement>(
      `[data-testid="new-private-member-add"][data-user-id="${otherId}"]`,
    );
    if (!addOther) throw new Error('expected add button for regular teammate');
    await fireEvent.click(addOther);
    expect(screen.queryByTestId('starter-templates')).toBeNull();
    expect(screen.queryByTestId(savedTemplateTestId)).toBeNull();
    expect(screen.getByTestId('use-template-academic-rnr')).toBeInTheDocument();

    // Removing the last selected collaborator restores both starter kits and saved workspace templates.
    const otherRow = picker.querySelector<HTMLElement>(
      `[data-testid="new-private-member-row"][data-user-id="${otherId}"]`,
    );
    if (!otherRow) throw new Error('expected selected row for regular teammate');
    await fireEvent.click(within(otherRow).getByRole('button'));
    expect(screen.getByTestId('starter-templates')).toBeInTheDocument();
    expect(screen.getByTestId(savedTemplateTestId)).toBeInTheDocument();
  });

  it('enforces the 200-entry cap on initial users and teams in NewInitialMembersPicker', async () => {
    const { workspace } = await makeSharedWorkspace();
    const maxedUsers: InitialContainerMember[] = Array.from(
      { length: INITIAL_MEMBERS_MAX },
      (_, i) => ({ userId: `u-${i}`, role: 'viewer' }),
    );
    const maxedTeams: InitialContainerTeam[] = Array.from(
      { length: INITIAL_MEMBERS_MAX },
      (_, i) => ({ teamId: `t-${i}`, role: 'viewer' }),
    );
    render(NewInitialMembersPicker, {
      props: { workspace, users: maxedUsers, teams: maxedTeams },
    });
    expect(screen.getByTestId('new-private-members-search')).toBeDisabled();
    expect(screen.getByText(/at most 200 people/i)).toBeInTheDocument();
    expect(await screen.findByText(/at most 200 groups/i)).toBeInTheDocument();
  });

  it('clears stale search candidates immediately, ignores delayed responses, restricts non-admin creators, and forwards members on R&R boards', async () => {
    const { workspace, world, otherId } = await makeSharedWorkspace();
    if (workspace.info) workspace.info = { ...workspace.info, role: 'member' };

    // Simulate a user found only via `searchUsers`, with explicit control over each in-flight query.
    const remoteUser = {
      id: '01930000-0000-7000-8000-00000000u901',
      username: 'alice-remote',
      displayName: 'Alice Remote',
      email: '',
      createdAt: 1,
      updatedAt: 1,
    };
    const pendingSearches = new Map<string, ((users: (typeof remoteUser)[]) => void)[]>();
    vi.spyOn(workspace, 'searchUsers').mockImplementation(
      (q) =>
        new Promise((resolve) => {
          const queue = pendingSearches.get(q) ?? [];
          queue.push(resolve);
          pendingSearches.set(q, queue);
        }),
    );
    const resolveSearch = (q: string, users: (typeof remoteUser)[]) => {
      const next = pendingSearches.get(q)?.shift();
      if (!next) throw new Error(`expected pending searchUsers("${q}")`);
      next(users);
    };

    render(NewInitialMembersPicker, {
      props: { workspace, users: [], teams: [] },
    });

    const search = screen.getByTestId('new-private-members-search');

    // Resolve "Alice" first without picking her, then switch to "Bob" whose search stays pending:
    // "Alice Remote" must vanish immediately while "Bob" is in flight.
    await fireEvent.input(search, { target: { value: 'Alice' } });
    resolveSearch('Alice', [remoteUser]);
    expect(await screen.findByText(/Alice Remote/)).toBeInTheDocument();

    await fireEvent.input(search, { target: { value: 'Bob' } });
    expect(screen.queryByTestId('new-private-members-candidates')).toBeNull();
    expect(screen.queryByText(/Alice Remote/)).toBeNull();
    expect(screen.queryByTestId('new-private-members-no-matches')).toBeNull();

    // Start a delayed "Alice" search, switch to "Bob", then settle the delayed "Alice" response
    // after "Bob" starts: the out-of-order response must be ignored.
    await fireEvent.input(search, { target: { value: 'Alice' } });
    await fireEvent.input(search, { target: { value: 'Bob' } });
    resolveSearch('Alice', [remoteUser]);
    await Promise.resolve();
    await tick();
    expect(screen.queryByTestId('new-private-members-candidates')).toBeNull();
    expect(screen.queryByText(/Alice Remote/)).toBeNull();
    expect(screen.queryByTestId('new-private-members-no-matches')).toBeNull();

    // Superseded first "Bob" settling empty is ignored; active second "Bob" settling empty shows no-matches.
    resolveSearch('Bob', []);
    await Promise.resolve();
    await tick();
    expect(screen.queryByTestId('new-private-members-no-matches')).toBeNull();
    resolveSearch('Bob', []);
    expect(await screen.findByTestId('new-private-members-no-matches')).toBeInTheDocument();

    // Now search and pick "Alice": non-admin creator cannot verify guest status via `people.members`
    // -> never offered `admin`, and the picked label survives subsequent query changes.
    await fireEvent.input(search, { target: { value: 'Alice' } });
    resolveSearch('Alice', [remoteUser]);
    const addRemote = await screen.findByTestId('new-private-member-add');
    await fireEvent.click(addRemote);

    const row = screen.getByTestId('new-private-member-row');
    expect(row).toHaveTextContent('Alice Remote');
    const select = within(row).getByRole('combobox');
    expect(
      within(select)
        .getAllByRole('option')
        .map((o) => (o as HTMLOptionElement).value),
    ).toEqual(['editor', 'commenter', 'viewer']);

    await fireEvent.input(search, { target: { value: 'Zed' } });
    expect(row).toHaveTextContent('Alice Remote');
    expect(screen.queryByTestId('new-private-members-candidates')).toBeNull();
    resolveSearch('Zed', []);
    expect(await screen.findByTestId('new-private-members-no-matches')).toBeInTheDocument();

    // `makeNew` with `academic-rnr` forwards `members` atomically through `newRnrBoard`.
    const rnr = await makeNew(workspace, 'board', {
      title: 'Private R&R',
      visibility: 'private',
      template: 'academic-rnr',
      members: {
        users: [{ userId: otherId, role: 'commenter' }],
        teams: [{ teamId: TEAM_DESIGN.id, role: 'viewer' }],
      },
    });
    if (!rnr) throw new Error('expected R&R board');
    const rnrMembers = await workspace.backend.members(rnr.id);
    expect(rnrMembers.find((m) => m.userId === otherId)?.role).toBe('commenter');
    expect(world.containerTeams.get(rnr.id)).toEqual([{ teamId: TEAM_DESIGN.id, role: 'viewer' }]);
  });
});
