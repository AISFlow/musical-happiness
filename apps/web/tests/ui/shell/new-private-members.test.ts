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
import type { Container } from '$lib/logic/wire.ts';
import {
  INITIAL_MEMBERS_MAX,
  isBackendError,
  type InitialContainerMember,
  type InitialContainerTeam,
} from '$lib/state/backend.ts';
import { MemoryBackend } from '$lib/state/memory/backend.ts';
import { seedWorld } from '$lib/state/memory/seed.ts';
import type { ContainerDraft, NewKind } from '$lib/state/new-container.ts';
import { Offline } from '$lib/state/offline.svelte.ts';
import { providePeople } from '$lib/state/people.ts';
import type { People, WorkspaceMember } from '$lib/state/people-types.ts';
import type { Team, Teams } from '$lib/state/team-types.ts';
import type { StarterTemplateCreated, StarterTemplates } from '$lib/state/wiki-revisions-types.ts';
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
          createdBy: 'u1',
          createdAt: 1,
          updatedAt: 1,
          isTemplate: false,
          cardProperties: [],
        } as never);
      },
      () => undefined,
      new Offline(vi.fn()),
      () => 'w1',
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
    return { world, backend, workspace, readerId, otherId, guestId };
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

    // Mode tabs exist, blank tab is active by default, and switching to Kits/Templates shows each panel.
    expect(screen.getByTestId('new-tab-kits')).toBeInTheDocument();
    expect(screen.getByTestId('new-tab-templates')).toBeInTheDocument();
    await fireEvent.click(screen.getByTestId('new-tab-kits'));
    expect(screen.getByTestId('starter-templates')).toBeInTheDocument();
    await fireEvent.click(screen.getByTestId('new-tab-templates'));
    expect(await screen.findByTestId(savedTemplateTestId)).toBeInTheDocument();
    expect(screen.getByTestId('use-template-academic-rnr')).toBeInTheDocument();

    // Switching to private with zero selected collaborators still offers Kits and saved templates.
    await fireEvent.click(screen.getByTestId('new-visibility-private'));
    const picker = await screen.findByTestId('new-private-members');
    expect(screen.getByTestId('new-tab-kits')).toBeInTheDocument();
    expect(screen.getByTestId(savedTemplateTestId)).toBeInTheDocument();

    // Switch to Kits, then pick an initial collaborator: Kits tab disappears immediately and active tab resets to Blank.
    await fireEvent.click(screen.getByTestId('new-tab-kits'));
    expect(screen.getByTestId('starter-templates')).toBeInTheDocument();
    const addOther = picker.querySelector<HTMLButtonElement>(
      `[data-testid="new-private-member-add"][data-user-id="${otherId}"]`,
    );
    if (!addOther) throw new Error('expected add button for regular teammate');
    await fireEvent.click(addOther);
    expect(screen.queryByTestId('new-tab-kits')).toBeNull();
    expect(screen.queryByTestId('starter-templates')).toBeNull();
    expect(screen.getByTestId('new-tab-blank')).toHaveAttribute('aria-selected', 'true');
    expect(screen.getByTestId('empty-board')).toBeInTheDocument();

    // In Templates tab, saved workspace templates hide while the local R&R board template remains.
    await fireEvent.click(screen.getByTestId('new-tab-templates'));
    expect(screen.queryByTestId(savedTemplateTestId)).toBeNull();
    expect(screen.getByTestId('use-template-academic-rnr')).toBeInTheDocument();

    // Removing the last selected collaborator restores the Kits tab and saved workspace templates.
    const otherRow = picker.querySelector<HTMLElement>(
      `[data-testid="new-private-member-row"][data-user-id="${otherId}"]`,
    );
    if (!otherRow) throw new Error('expected selected row for regular teammate');
    await fireEvent.click(within(otherRow).getByRole('button'));
    expect(screen.getByTestId('new-tab-kits')).toBeInTheDocument();
    expect(screen.getByTestId(savedTemplateTestId)).toBeInTheDocument();
    await fireEvent.click(screen.getByTestId('new-tab-kits'));
    expect(screen.getByTestId('starter-templates')).toBeInTheDocument();
  });

  it('defaults to the Blank tab with templates and starter kits unmounted and routes Enter focus per active tab', async () => {
    const { workspace } = await makeSharedWorkspace();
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

    expect(screen.getByTestId('new-tab-blank')).toHaveAttribute('aria-selected', 'true');
    expect(screen.getByTestId('empty-board')).toBeInTheDocument();
    expect(screen.queryByTestId('templates')).toBeNull();
    expect(screen.queryByTestId('starter-templates')).toBeNull();

    const titleInput = screen.getByTestId('new-title');
    titleInput.focus();
    await fireEvent.keyDown(titleInput, { key: 'Enter' });
    expect(document.activeElement).toBe(screen.getByTestId('empty-board'));

    // Switching to Templates routes Enter from title to the first template action button.
    await fireEvent.click(screen.getByTestId('new-tab-templates'));
    const firstTemplateUse = await screen.findByTestId('use-template-academic-rnr');
    titleInput.focus();
    await fireEvent.keyDown(titleInput, { key: 'Enter' });
    expect(document.activeElement).toBe(firstTemplateUse);

    // Switching to Starter kits routes Enter from title to the first starter kit button.
    await fireEvent.click(screen.getByTestId('new-tab-kits'));
    const firstKitButton = screen.getByTestId('create-starter-edu_lab_seminar');
    titleInput.focus();
    await fireEvent.keyDown(titleInput, { key: 'Enter' });
    expect(document.activeElement).toBe(firstKitButton);
  });

  it('supports roving ArrowRight, ArrowLeft, Home, and End keyboard navigation across mode tabs', async () => {
    const { workspace } = await makeSharedWorkspace();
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

    const blankTab = screen.getByTestId('new-tab-blank');
    const templatesTab = screen.getByTestId('new-tab-templates');
    const kitsTab = screen.getByTestId('new-tab-kits');

    expect(blankTab).toHaveAttribute('tabindex', '0');
    expect(templatesTab).toHaveAttribute('tabindex', '-1');
    expect(kitsTab).toHaveAttribute('tabindex', '-1');

    blankTab.focus();
    await fireEvent.keyDown(blankTab, { key: 'ArrowRight' });
    expect(templatesTab).toHaveAttribute('aria-selected', 'true');
    expect(templatesTab).toHaveAttribute('tabindex', '0');
    expect(document.activeElement).toBe(templatesTab);

    await fireEvent.keyDown(templatesTab, { key: 'ArrowRight' });
    expect(kitsTab).toHaveAttribute('aria-selected', 'true');
    expect(document.activeElement).toBe(kitsTab);

    await fireEvent.keyDown(kitsTab, { key: 'ArrowRight' });
    expect(blankTab).toHaveAttribute('aria-selected', 'true');
    expect(document.activeElement).toBe(blankTab);

    await fireEvent.keyDown(blankTab, { key: 'ArrowLeft' });
    expect(kitsTab).toHaveAttribute('aria-selected', 'true');
    expect(document.activeElement).toBe(kitsTab);

    await fireEvent.keyDown(kitsTab, { key: 'Home' });
    expect(blankTab).toHaveAttribute('aria-selected', 'true');
    expect(document.activeElement).toBe(blankTab);

    await fireEvent.keyDown(blankTab, { key: 'End' });
    expect(kitsTab).toHaveAttribute('aria-selected', 'true');
    expect(document.activeElement).toBe(kitsTab);
  });

  it('filters templates by kind using aria-pressed pills without adding radio controls', async () => {
    const { world, workspace } = await makeSharedWorkspace();
    const now = Date.now();
    world.containers.set('tpl-course-1', {
      id: 'tpl-course-1',
      workspaceId: world.workspace.id,
      kind: 'course',
      visibility: 'open',
      minimumRole: 'editor',
      title: 'Study Blueprint',
      description: 'Weekly spaced study plan',
      icon: '📚',
      createdBy: 'system',
      modifiedBy: 'system',
      createdAt: now,
      updatedAt: now,
      isTemplate: true,
      isBuiltin: true,
      showDescription: false,
      templateVersion: 0,
      cardProperties: [],
      properties: { templateKey: 'course-blueprint' },
    });
    world.containers.set('tpl-wiki-1', {
      id: 'tpl-wiki-1',
      workspaceId: world.workspace.id,
      kind: 'wiki',
      visibility: 'open',
      minimumRole: 'editor',
      title: 'Team Handbook',
      description: 'Operating manual',
      icon: '📘',
      createdBy: 'system',
      modifiedBy: 'system',
      createdAt: now,
      updatedAt: now,
      isTemplate: true,
      isBuiltin: true,
      showDescription: false,
      templateVersion: 0,
      cardProperties: [],
      properties: { templateKey: 'wiki-handbook' },
    });

    render(TemplatePicker, {
      props: {
        open: true,
        workspace,
        alone: true,
        workspaceName: 'My space',
        onCreate: vi.fn(),
        onFromTemplate: vi.fn(),
        onEditTemplate: vi.fn(),
      },
    });

    const dialog = screen.getByTestId('template-picker');
    expect(within(dialog).queryAllByRole('radio')).toHaveLength(0);

    await fireEvent.click(screen.getByTestId('new-tab-templates'));
    expect(await screen.findByTestId('use-template-course-blueprint')).toBeInTheDocument();
    expect(screen.getByTestId('use-template-wiki-handbook')).toBeInTheDocument();
    expect(screen.getByTestId('use-template-academic-rnr')).toBeInTheDocument();

    const allFilter = screen.getByTestId('template-filter-all');
    const boardFilter = screen.getByTestId('template-filter-board');
    const wikiFilter = screen.getByTestId('template-filter-wiki');
    const courseFilter = screen.getByTestId('template-filter-course');
    expect(allFilter).toHaveAttribute('aria-pressed', 'true');
    expect(boardFilter).toHaveAttribute('aria-pressed', 'false');
    // Filter pills are pressed buttons, never radios.
    expect(within(dialog).queryAllByRole('radio')).toHaveLength(0);

    await fireEvent.click(courseFilter);
    expect(courseFilter).toHaveAttribute('aria-pressed', 'true');
    expect(allFilter).toHaveAttribute('aria-pressed', 'false');
    expect(screen.getByTestId('use-template-course-blueprint')).toBeInTheDocument();
    expect(screen.queryByTestId('use-template-academic-rnr')).toBeNull();
    expect(screen.queryByTestId('use-template-wiki-handbook')).toBeNull();

    await fireEvent.click(boardFilter);
    expect(boardFilter).toHaveAttribute('aria-pressed', 'true');
    expect(screen.getByTestId('use-template-academic-rnr')).toBeInTheDocument();
    expect(screen.queryByTestId('use-template-course-blueprint')).toBeNull();
    expect(screen.queryByTestId('use-template-wiki-handbook')).toBeNull();

    await fireEvent.click(wikiFilter);
    expect(wikiFilter).toHaveAttribute('aria-pressed', 'true');
    expect(screen.getByTestId('use-template-wiki-handbook')).toBeInTheDocument();
    expect(screen.queryByTestId('use-template-academic-rnr')).toBeNull();

    await fireEvent.click(allFilter);
    expect(allFilter).toHaveAttribute('aria-pressed', 'true');
    expect(screen.getByTestId('use-template-course-blueprint')).toBeInTheDocument();
    expect(screen.getByTestId('use-template-wiki-handbook')).toBeInTheDocument();
    expect(screen.getByTestId('use-template-academic-rnr')).toBeInTheDocument();
  });

  it('preserves starter-kit in-flight guard and error state across tab switches', async () => {
    const { backend, workspace } = await makeSharedWorkspace();
    let rejectCreate: ((reason?: unknown) => void) | undefined;
    const create = vi.fn<StarterTemplates['create']>(
      () =>
        new Promise<StarterTemplateCreated>((_resolve, reject) => {
          rejectCreate = reject;
        }),
    );
    vi.spyOn(backend, 'starterTemplates').mockResolvedValue({ create });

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

    // Only mounted panels are referenced by aria-controls.
    expect(screen.getByTestId('new-tab-blank')).toHaveAttribute('aria-controls');
    expect(screen.getByTestId('new-tab-templates')).not.toHaveAttribute('aria-controls');
    expect(screen.getByTestId('new-tab-kits')).not.toHaveAttribute('aria-controls');

    await fireEvent.click(screen.getByTestId('new-tab-kits'));
    const eduButton = screen.getByTestId('create-starter-edu_lab_seminar');
    await fireEvent.click(eduButton);
    await vi.waitFor(() => {
      expect(create).toHaveBeenCalledTimes(1);
    });
    expect(eduButton).toBeDisabled();

    // Switching away and back keeps StarterTemplatesSection mounted so the in-flight guard holds.
    await fireEvent.click(screen.getByTestId('new-tab-blank'));
    expect(screen.getByTestId('new-tab-kits')).toHaveAttribute('aria-controls');
    expect(screen.getByTestId('new-tab-templates')).not.toHaveAttribute('aria-controls');
    await fireEvent.click(screen.getByTestId('new-tab-kits'));
    const eduButtonAgain = screen.getByTestId('create-starter-edu_lab_seminar');
    expect(eduButtonAgain).toBeDisabled();
    await fireEvent.click(eduButtonAgain);
    expect(create).toHaveBeenCalledTimes(1);

    // A rejection settling while on another tab surfaces its error once returning to Starter kits.
    await fireEvent.click(screen.getByTestId('new-tab-blank'));
    if (!rejectCreate) throw new Error('expected deferred starterTemplates.create rejecter');
    rejectCreate(new Error('network down'));
    await Promise.resolve();
    await tick();

    await fireEvent.click(screen.getByTestId('new-tab-kits'));
    expect(await screen.findByTestId('starter-template-error')).toBeVisible();
  });

  it('ignores a deferred starter-kit completion after the dialog closes and reopens', async () => {
    const { world, backend, workspace } = await makeSharedWorkspace();
    let resolveCreate: ((value: StarterTemplateCreated) => void) | undefined;
    const create = vi.fn<StarterTemplates['create']>(
      () =>
        new Promise<StarterTemplateCreated>((resolve) => {
          resolveCreate = resolve;
        }),
    );
    vi.spyOn(backend, 'starterTemplates').mockResolvedValue({ create });
    const onEditTemplate = vi.fn();

    const view = render(TemplatePicker, {
      props: {
        open: true,
        workspace,
        alone: false,
        workspaceName: 'Acme',
        onCreate: vi.fn(),
        onFromTemplate: vi.fn(),
        onEditTemplate,
      },
    });

    await fireEvent.click(screen.getByTestId('new-tab-kits'));
    await fireEvent.click(screen.getByTestId('create-starter-edu_lab_seminar'));
    await vi.waitFor(() => {
      expect(create).toHaveBeenCalledTimes(1);
    });

    await view.rerender({ open: false });
    await view.rerender({ open: true });
    expect(screen.getByTestId('template-picker')).toBeVisible();

    const primary: Container = {
      id: 'kit-reopen-board',
      workspaceId: world.workspace.id,
      kind: 'board',
      visibility: 'open',
      minimumRole: 'editor',
      title: 'Lab Seminar',
      description: '',
      icon: '',
      createdBy: 'u1',
      modifiedBy: 'u1',
      createdAt: 1,
      updatedAt: 1,
      isTemplate: false,
      isBuiltin: false,
      showDescription: false,
      templateVersion: 0,
      cardProperties: [],
      properties: {},
    };
    if (!resolveCreate) throw new Error('expected deferred starterTemplates.create resolver');
    resolveCreate({ preset: 'edu_lab_seminar', containers: [primary], form: null });
    await Promise.resolve();
    await tick();

    expect(onEditTemplate).not.toHaveBeenCalled();
    expect(screen.getByTestId('template-picker')).toBeVisible();
  });

  it('ignores a deferred starter-kit completion after switching to Invited only and picking an initial member', async () => {
    const { world, backend, workspace, otherId } = await makeSharedWorkspace();
    let resolveCreate: ((value: StarterTemplateCreated) => void) | undefined;
    const create = vi.fn<StarterTemplates['create']>(
      () =>
        new Promise<StarterTemplateCreated>((resolve) => {
          resolveCreate = resolve;
        }),
    );
    vi.spyOn(backend, 'starterTemplates').mockResolvedValue({ create });
    const onEditTemplate = vi.fn();

    render(TemplatePicker, {
      props: {
        open: true,
        workspace,
        alone: false,
        workspaceName: 'Acme',
        onCreate: vi.fn(),
        onFromTemplate: vi.fn(),
        onEditTemplate,
      },
    });

    await fireEvent.click(screen.getByTestId('new-tab-kits'));
    await fireEvent.click(screen.getByTestId('create-starter-edu_lab_seminar'));
    await vi.waitFor(() => {
      expect(create).toHaveBeenCalledTimes(1);
    });

    await fireEvent.click(screen.getByTestId('new-visibility-private'));
    const picker = await screen.findByTestId('new-private-members');
    const addOther = picker.querySelector<HTMLButtonElement>(
      `[data-testid="new-private-member-add"][data-user-id="${otherId}"]`,
    );
    if (!addOther) throw new Error('expected add button for regular teammate');
    await fireEvent.click(addOther);
    expect(screen.queryByTestId('new-tab-kits')).toBeNull();

    const primary: Container = {
      id: 'kit-members-board',
      workspaceId: world.workspace.id,
      kind: 'board',
      visibility: 'open',
      minimumRole: 'editor',
      title: 'Lab Seminar',
      description: '',
      icon: '',
      createdBy: 'u1',
      modifiedBy: 'u1',
      createdAt: 1,
      updatedAt: 1,
      isTemplate: false,
      isBuiltin: false,
      showDescription: false,
      templateVersion: 0,
      cardProperties: [],
      properties: {},
    };
    if (!resolveCreate) throw new Error('expected deferred starterTemplates.create resolver');
    resolveCreate({ preset: 'edu_lab_seminar', containers: [primary], form: null });
    await Promise.resolve();
    await tick();

    expect(onEditTemplate).not.toHaveBeenCalled();
    expect(screen.getByTestId('template-picker')).toBeVisible();
  });

  it('wires aria-describedby on the open visibility radio only while its hint is rendered and falls back Enter focus to panels', async () => {
    const { backend, workspace } = await makeSharedWorkspace();
    let resolveTemplates: ((list: Container[]) => void) | undefined;
    vi.spyOn(workspace, 'templates').mockImplementation(
      () =>
        new Promise<Container[]>((resolve) => {
          resolveTemplates = resolve;
        }),
    );
    let resolveCreate: ((value: StarterTemplateCreated) => void) | undefined;
    const create = vi.fn<StarterTemplates['create']>(
      () =>
        new Promise<StarterTemplateCreated>((resolve) => {
          resolveCreate = resolve;
        }),
    );
    vi.spyOn(backend, 'starterTemplates').mockResolvedValue({ create });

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

    const openRadio = screen.getByTestId('new-visibility-open');
    const privateRadio = screen.getByTestId('new-visibility-private');
    const hintId = openRadio.getAttribute('aria-describedby');
    expect(hintId).toBeTruthy();
    expect(hintId ? document.getElementById(hintId) : null).toHaveTextContent('Acme');
    expect(privateRadio).not.toHaveAttribute('aria-describedby');

    await fireEvent.click(privateRadio);
    expect(openRadio).not.toHaveAttribute('aria-describedby');
    expect(privateRadio).not.toHaveAttribute('aria-describedby');
    expect(hintId ? document.getElementById(hintId) : null).toBeNull();

    // While templates are loading (no enabled buttons), Enter in title moves focus to the panel.
    const titleInput = screen.getByTestId('new-title');
    await fireEvent.click(screen.getByTestId('new-tab-templates'));
    const templatesTab = screen.getByTestId('new-tab-templates');
    const templatesPanelId = templatesTab.getAttribute('aria-controls');
    const templatesPanel = templatesPanelId ? document.getElementById(templatesPanelId) : null;
    expect(templatesPanel).not.toBeNull();
    titleInput.focus();
    await fireEvent.keyDown(titleInput, { key: 'Enter' });
    expect(document.activeElement).toBe(templatesPanel);
    resolveTemplates?.([]);

    // While a starter kit is in flight (all kit buttons disabled), Enter moves focus to the kits panel.
    await fireEvent.click(screen.getByTestId('new-tab-kits'));
    await fireEvent.click(screen.getByTestId('create-starter-edu_lab_seminar'));
    await vi.waitFor(() => {
      expect(create).toHaveBeenCalledTimes(1);
    });
    const kitsTab = screen.getByTestId('new-tab-kits');
    const kitsPanelId = kitsTab.getAttribute('aria-controls');
    const kitsPanel = kitsPanelId ? document.getElementById(kitsPanelId) : null;
    expect(kitsPanel).not.toBeNull();
    titleInput.focus();
    await fireEvent.keyDown(titleInput, { key: 'Enter' });
    expect(document.activeElement).toBe(kitsPanel);
    resolveCreate?.({ preset: 'edu_lab_seminar', containers: [], form: null });
  });

  it('resets active tab and template kind filter when the dialog closes and reopens', async () => {
    const { world, workspace } = await makeSharedWorkspace();
    const now = Date.now();
    world.containers.set('tpl-course-reopen', {
      id: 'tpl-course-reopen',
      workspaceId: world.workspace.id,
      kind: 'course',
      visibility: 'open',
      minimumRole: 'editor',
      title: 'Study Blueprint',
      description: 'Weekly spaced study plan',
      icon: '📚',
      createdBy: 'system',
      modifiedBy: 'system',
      createdAt: now,
      updatedAt: now,
      isTemplate: true,
      isBuiltin: true,
      showDescription: false,
      templateVersion: 0,
      cardProperties: [],
      properties: { templateKey: 'course-blueprint' },
    });

    const view = render(TemplatePicker, {
      props: {
        open: true,
        workspace,
        alone: true,
        workspaceName: 'My space',
        onCreate: vi.fn(),
        onFromTemplate: vi.fn(),
        onEditTemplate: vi.fn(),
      },
    });

    await fireEvent.click(screen.getByTestId('new-tab-templates'));
    const courseFilter = await screen.findByTestId('template-filter-course');
    await fireEvent.click(courseFilter);
    expect(courseFilter).toHaveAttribute('aria-pressed', 'true');

    await view.rerender({ open: false });
    await view.rerender({ open: true });

    expect(screen.getByTestId('new-tab-blank')).toHaveAttribute('aria-selected', 'true');
    await fireEvent.click(screen.getByTestId('new-tab-templates'));
    expect(await screen.findByTestId('template-filter-all')).toHaveAttribute(
      'aria-pressed',
      'true',
    );
    expect(screen.getByTestId('template-filter-course')).toHaveAttribute('aria-pressed', 'false');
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
