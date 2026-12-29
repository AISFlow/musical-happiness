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
import type { Container, ContainerKind } from '$lib/logic/wire.ts';
import {
  INITIAL_MEMBERS_MAX,
  isBackendError,
  type InitialContainerMember,
  type InitialContainerTeam,
} from '$lib/state/backend.ts';
import { MemoryBackend } from '$lib/state/memory/backend.ts';
import { seedWorld } from '$lib/state/memory/seed.ts';
import type { World } from '$lib/state/memory/world.ts';
import type { ContainerDraft, NewKind } from '$lib/state/new-container.ts';
import { Offline } from '$lib/state/offline.svelte.ts';
import { providePeople } from '$lib/state/people.ts';
import type { People, WorkspaceMember } from '$lib/state/people-types.ts';
import type { Team, Teams } from '$lib/state/team-types.ts';
import type { StarterTemplateCreated, StarterTemplates } from '$lib/state/wiki-revisions-types.ts';
import { firstKanban } from '$lib/state/workspace-entry.ts';
import { Workspace } from '$lib/state/workspace.svelte.ts';

import { held } from '../../support/held.ts';

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

const uuid = (tail: string): string => `01930000-0000-7000-8000-00000000${tail}`;

const TEAM_DESIGN: Team = {
  id: uuid('t001'),
  workspaceId: 'w1',
  name: 'Design',
  members: [{ userId: 'u2', username: 'grace', displayName: 'Grace' }],
};

/** A person of the workspace, a guest of it where `guest`. */
function join(world: World, id: string, displayName: string, guest = false): string {
  const username = displayName.toLowerCase().replace(' ', '-');
  world.users.set(id, { id, username, displayName, email: '', createdAt: 1, updatedAt: 1 });
  world.workspaceMembers.add(id);
  if (guest) world.workspaceGuests.add(id);
  return id;
}

const roleOf = async (backend: Pick<MemoryBackend, 'members'>, container: string, user: string) =>
  (await backend.members(container)).find((member) => member.userId === user)?.role;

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
    const privateWiki = (title: string, members: ContainerDraft['members']) =>
      backend.wiki.createWiki(world.workspace.id, { title, visibility: 'private', members });

    const teams = [{ teamId: TEAM_DESIGN.id, role: 'editor' as const }];
    const { board } = await backend.createBoard(
      world.workspace.id,
      {
        title: 'Private Project',
        visibility: 'private',
        scaffold: true,
        members: { users: [{ userId: otherId, role: 'commenter' }], teams },
      },
      firstKanban([], 'Board'),
    );
    expect(await roleOf(backend, board.id, readerId)).toBe('admin');
    expect(await roleOf(backend, board.id, otherId)).toBe('commenter');
    expect(world.containerTeams.get(board.id)).toEqual(teams);

    // Workspace guest granted `admin` fails atomically without creating an orphan wiki.
    const guestId = join(world, uuid('g999'), 'Guest User', true);
    const beforeCount = world.containers.size;
    const refused = privateWiki('Bad Wiki', { users: [{ userId: guestId, role: 'admin' }] });
    await expect(refused).rejects.toSatisfy(isBackendError);
    await expect(refused).rejects.toMatchObject({ status: 403, reason: 'guest_role_limit' });
    expect(world.containers.size).toBe(beforeCount);

    // Inherited team grants authorize members in `world.teamMembers` on private containers.
    const teamMemberId = join(world, uuid('u777'), 'Team Member');
    world.teamMembers.set(TEAM_DESIGN.id, new Set([teamMemberId]));
    const teamWiki = await privateWiki('Team Private Wiki', { teams });
    const teamMemberBackend = new MemoryBackend(world, teamMemberId);
    const inheritedRead = await teamMemberBackend.container(teamWiki.id);
    expect(inheritedRead.permissions.canEdit).toBe(true);
    expect((await teamMemberBackend.myPermissions(teamWiki.id)).canEdit).toBe(true);

    // Teams cannot hold `admin`.
    const teamAdmin = { teams: [{ teamId: TEAM_DESIGN.id, role: 'admin' as never }] };
    await expect(privateWiki('Refused', teamAdmin)).rejects.toMatchObject({ status: 400 });
  });

  it('takes 200 users and 200 teams with a new container, and refuses one more of either', async () => {
    const { world, readerId } = seedWorld([]);
    const backend = new MemoryBackend(world, readerId);
    const role = 'viewer' as const;
    // All of them people of the workspace: nothing but how many they are can refuse them.
    const ids = Array.from({ length: INITIAL_MEMBERS_MAX + 1 }, (_, at) => `id-${at}`);
    const users = ids.map((id, at) => ({ userId: join(world, id, `Person ${at}`), role }));
    const teams = ids.map((teamId) => ({ teamId, role }));
    const create = (members: ContainerDraft['members']) =>
      backend.wiki.createWiki(world.workspace.id, {
        title: 'Many',
        visibility: 'private',
        members,
      });

    const most = { users: users.slice(1), teams: teams.slice(1) };
    const { id } = await create(most);
    expect(await backend.members(id)).toHaveLength(INITIAL_MEMBERS_MAX + 1);
    expect(world.containerTeams.get(id)).toEqual(most.teams);
    const containers = world.containers.size;
    const users201 = create({ users, teams: [] });
    await expect(users201).rejects.toMatchObject({
      status: 400,
      message: 'too many initial users',
    });
    const teams201 = create({ users: [], teams });
    await expect(teams201).rejects.toMatchObject({
      status: 400,
      message: 'too many initial teams',
    });
    expect(world.containers.size).toBe(containers);
  });
});

const press = (testId: string): Promise<boolean> => fireEvent.click(screen.getByTestId(testId));
const isThere = (testId: string): void => {
  expect(screen.getByTestId(testId)).toBeInTheDocument();
};
const isGone = (testId: string): void => {
  expect(screen.queryByTestId(testId)).toBeNull();
};
const isChosen = (tab: string): void => {
  expect(screen.getByTestId(tab)).toHaveAttribute('aria-selected', 'true');
};

/** What of `testId` is a person's, in the picker of the first members. */
const ofUser = (testId: string, userId: string): HTMLElement | null =>
  screen
    .getByTestId('new-private-members')
    .querySelector(`[data-testid="${testId}"][data-user-id="${userId}"]`);

/** Adds a person to the first members, once they are offered; gives their row. */
async function pick(userId: string): Promise<HTMLElement> {
  const add = await vi.waitFor(() => {
    const button = ofUser('new-private-member-add', userId);
    if (!button) throw new Error(`${userId} is not offered`);
    return button;
  });
  await fireEvent.click(add);
  const row = ofUser('new-private-member-row', userId);
  if (!row) throw new Error(`${userId} was not added`);
  return row;
}

const rolesIn = (row: HTMLElement): string[] =>
  within(within(row).getByRole('combobox'))
    .getAllByRole<HTMLOptionElement>('option')
    .map((option) => option.value);

/** Enter in the title goes to `there`. */
async function entersTo(there: HTMLElement | null): Promise<void> {
  const title = screen.getByTestId('new-title');
  title.focus();
  await fireEvent.keyDown(title, { key: 'Enter' });
  expect(there).not.toBeNull();
  expect(document.activeElement).toBe(there);
}

/** The panel a tab shows. */
function panelOf(tab: string): HTMLElement | null {
  const id = screen.getByTestId(tab).getAttribute('aria-controls');
  return id ? document.getElementById(id) : null;
}

const container = (world: World, id: string, kind: ContainerKind, title: string): Container => ({
  id,
  workspaceId: world.workspace.id,
  kind,
  visibility: 'open',
  minimumRole: 'editor',
  title,
  description: '',
  icon: '',
  createdBy: 'system',
  modifiedBy: 'system',
  createdAt: 1,
  updatedAt: 1,
  isTemplate: false,
  isBuiltin: false,
  showDescription: false,
  templateVersion: 0,
  cardProperties: [],
  properties: {},
});

/** Puts a template that comes with FVOCI into the workspace. */
function addBuiltin(world: World, kind: ContainerKind, title: string, templateKey: string): void {
  world.containers.set(templateKey, {
    ...container(world, templateKey, kind, title),
    isTemplate: true,
    isBuiltin: true,
    properties: { templateKey },
  });
}

describe('TemplatePicker + NewInitialMembersPicker UI', () => {
  async function makeSharedWorkspace() {
    const { world, readerId } = seedWorld([]);
    const otherId = [...world.workspaceMembers].find((id) => id !== readerId);
    const otherUser = world.users.get(otherId ?? '');
    if (!otherId || !otherUser) throw new Error('expected non-guest teammate');
    const guestId = join(world, uuid('g123'), 'Guest Kim', true);
    const backend = new MemoryBackend(world, readerId);
    const workspace = new Workspace({ backend, locale: () => 'en' });
    await workspace.load(world.workspace.id);
    if (workspace.info) workspace.info = { ...workspace.info, role: 'admin' };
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
    const teams = {
      list: () => Promise.resolve([{ ...TEAM_DESIGN, workspaceId: world.workspace.id }]),
      onContainer: () => Promise.resolve([]),
    } as Partial<Teams> as Teams;
    const people = {
      members: () => Promise.resolve(workspaceMembers),
      teams,
    } as Partial<People> as People;
    providePeople(workspace, { people, inviteLink: (t) => t });
    return { world, backend, workspace, readerId, otherId, guestId };
  }

  /** The dialog open over the workspace, or over the reader's own where `alone`. */
  function show(workspace: Workspace, alone = false) {
    const onCreate = vi.fn<(kind: NewKind, draft: ContainerDraft) => void>();
    const onEditTemplate = vi.fn();
    const { rerender } = render(TemplatePicker, {
      props: {
        open: true,
        workspace,
        alone,
        workspaceName: alone ? 'My space' : 'Acme',
        onCreate,
        onFromTemplate: vi.fn(),
        onEditTemplate,
      },
    });
    const reopen = async (): Promise<void> => {
      await rerender({ open: false });
      await rerender({ open: true });
      expect(screen.getByTestId('template-picker')).toBeVisible();
    };
    return { onCreate, onEditTemplate, reopen };
  }

  /** Answers of the starter kits that come when the test says so. */
  function holdKits(backend: MemoryBackend) {
    const made = held<StarterTemplateCreated>();
    const create = vi.fn<StarterTemplates['create']>(() => made.promise);
    vi.spyOn(backend, 'starterTemplates').mockResolvedValue({ create });
    return {
      create,
      /** Presses the first kit in its tab, which asks for it once. */
      start: async (): Promise<void> => {
        await press('new-tab-kits');
        await press('create-starter-edu_lab_seminar');
        await vi.waitFor(() => {
          expect(create).toHaveBeenCalledTimes(1);
        });
      },
      answer: async (containers: Container[]): Promise<void> => {
        made.answer({ preset: 'edu_lab_seminar', containers, form: null });
        await Promise.resolve();
        await tick();
      },
      refuse: async (error: Error): Promise<void> => {
        made.refuse(error);
        await Promise.resolve();
        await tick();
      },
    };
  }

  it('shows scope picker only for private shared creation, excludes creator, caps guest roles, and passes members on create', async () => {
    const { workspace, readerId, otherId, guestId } = await makeSharedWorkspace();
    const { onCreate } = show(workspace);

    // B27: title input uses contract bound `CONTAINERS.titleMaxChars`.
    const title = screen.getByTestId('new-title');
    expect(title).toHaveAttribute('maxlength', String(CONTAINERS.titleMaxChars));
    // Open by default: initial scope picker is hidden.
    isGone('new-private-members');

    // Switch to private: scope picker appears.
    await press('new-visibility-private');
    const picker = await screen.findByTestId('new-private-members');
    expect(within(picker).getByTestId('new-private-members-creator')).toHaveTextContent(
      /added as admin automatically/,
    );

    // Pick a regular workspace member and promote them to admin once non-guest status is confirmed.
    const otherRow = await pick(otherId);
    // Creator is excluded from selectable candidates.
    expect(ofUser('new-private-member-add', readerId)).toBeNull();
    await vi.waitFor(() => {
      expect(rolesIn(otherRow)).toEqual(['admin', 'editor', 'commenter', 'viewer']);
    });
    await fireEvent.change(within(otherRow).getByRole('combobox'), { target: { value: 'admin' } });

    // Non-supporting creation targets (course, journal, trip, xlsx) are hidden while initial collaborators are picked.
    for (const offered of ['new-private-members-scope-note', 'empty-board', 'new-wiki']) {
      isThere(offered);
    }
    for (const hidden of ['new-course', 'new-trip', 'new-trip-xlsx']) isGone(hidden);

    // Pick a workspace guest: guest tag is shown and `admin` option is never offered.
    const guestRow = await pick(guestId);
    expect(guestRow).toHaveTextContent('Guest');
    expect(rolesIn(guestRow)).toEqual(['editor', 'commenter', 'viewer']);
    await fireEvent.change(within(guestRow).getByRole('combobox'), { target: { value: 'viewer' } });

    // Pick a workspace team.
    const teamSelect = await within(picker).findByTestId('new-private-team-select');
    await fireEvent.change(teamSelect, { target: { value: TEAM_DESIGN.id } });
    await fireEvent.change(screen.getByTestId('new-private-team-role'), {
      target: { value: 'commenter' },
    });
    await press('new-private-team-add');

    // Create a private wiki and verify the emitted draft carries atomic initial members.
    await fireEvent.input(title, { target: { value: 'Secret Wiki' } });
    await press('new-wiki');
    const draft: ContainerDraft = {
      title: 'Secret Wiki',
      visibility: 'private',
      members: {
        users: [
          { userId: otherId, role: 'admin' },
          { userId: guestId, role: 'viewer' },
        ],
        teams: [{ teamId: TEAM_DESIGN.id, role: 'commenter' }],
      },
    };
    expect(onCreate).toHaveBeenCalledWith('wiki', draft);

    // Threading through makeNew creates the private wiki with initial members & teams atomically.
    const made = await makeNew(workspace, 'wiki', draft);
    if (!made) throw new Error('expected created wiki');
    expect(made.visibility).toBe('private');
    expect(await roleOf(workspace.backend, made.id, otherId)).toBe('admin');
    expect(await roleOf(workspace.backend, made.id, guestId)).toBe('viewer');
  });

  it('hides starter kits and saved workspace templates while initial collaborators are selected and restores them when cleared', async () => {
    const { world, workspace, backend, otherId } = await makeSharedWorkspace();
    const { board } = await backend.createBoard(
      world.workspace.id,
      { title: 'Sprint', visibility: 'open', scaffold: true },
      firstKanban([], 'Board'),
    );
    const { id } = await backend.duplicateContainer(board.id, true, world.workspace.id);
    const saved = `use-template-${id}`;
    show(workspace);

    // Mode tabs exist, blank tab is active by default, and switching to Kits/Templates shows each panel.
    isThere('new-tab-templates');
    await press('new-tab-kits');
    isThere('starter-templates');
    await press('new-tab-templates');
    expect(await screen.findByTestId(saved)).toBeInTheDocument();
    isThere('use-template-academic-rnr');

    // Switching to private with zero selected collaborators still offers Kits and saved templates.
    await press('new-visibility-private');
    await screen.findByTestId('new-private-members');
    isThere('new-tab-kits');
    isThere(saved);

    // Switch to Kits, then pick an initial collaborator: Kits tab disappears immediately and active tab resets to Blank.
    await press('new-tab-kits');
    isThere('starter-templates');
    const otherRow = await pick(otherId);
    isGone('new-tab-kits');
    isGone('starter-templates');
    isChosen('new-tab-blank');
    isThere('empty-board');

    // In Templates tab, saved workspace templates hide while the local R&R board template remains.
    await press('new-tab-templates');
    isGone(saved);
    isThere('use-template-academic-rnr');

    // Removing the last selected collaborator restores the Kits tab and saved workspace templates.
    await fireEvent.click(within(otherRow).getByRole('button'));
    isThere('new-tab-kits');
    isThere(saved);
    await press('new-tab-kits');
    isThere('starter-templates');
  });

  it('defaults to the Blank tab with templates and starter kits unmounted and routes Enter focus per active tab', async () => {
    const { workspace } = await makeSharedWorkspace();
    show(workspace);
    isChosen('new-tab-blank');
    isGone('templates');
    isGone('starter-templates');
    await entersTo(screen.getByTestId('empty-board'));

    // Switching to Templates routes Enter from title to the first template action button.
    await press('new-tab-templates');
    await entersTo(await screen.findByTestId('use-template-academic-rnr'));

    // Switching to Starter kits routes Enter from title to the first starter kit button.
    await press('new-tab-kits');
    await entersTo(screen.getByTestId('create-starter-edu_lab_seminar'));
  });

  it('supports roving ArrowRight, ArrowLeft, Home, and End keyboard navigation across mode tabs', async () => {
    const { workspace } = await makeSharedWorkspace();
    show(workspace);
    const tabs = ['new-tab-blank', 'new-tab-templates', 'new-tab-kits'] as const;
    /** One tab is chosen, and the only one Tab stops at. */
    const only = (chosen: (typeof tabs)[number]): void => {
      isChosen(chosen);
      const stops = tabs.map((tab) => screen.getByTestId(tab).getAttribute('tabindex'));
      expect(stops).toEqual(tabs.map((tab) => (tab === chosen ? '0' : '-1')));
    };
    only('new-tab-blank');
    screen.getByTestId('new-tab-blank').focus();
    for (const [key, chosen] of [
      ['ArrowRight', 'new-tab-templates'],
      ['ArrowRight', 'new-tab-kits'],
      ['ArrowRight', 'new-tab-blank'],
      ['ArrowLeft', 'new-tab-kits'],
      ['Home', 'new-tab-blank'],
      ['End', 'new-tab-kits'],
    ] as const) {
      await fireEvent.keyDown(document.activeElement ?? document.body, { key });
      only(chosen);
      expect(document.activeElement, key).toBe(screen.getByTestId(chosen));
    }
  });

  it('filters templates by kind using aria-pressed pills without adding radio controls', async () => {
    const { world, workspace } = await makeSharedWorkspace();
    addBuiltin(world, 'course', 'Study Blueprint', 'course-blueprint');
    addBuiltin(world, 'wiki', 'Team Handbook', 'wiki-handbook');
    show(workspace, true);

    const dialog = screen.getByTestId('template-picker');
    const noRadios = (): void => {
      expect(within(dialog).queryAllByRole('radio')).toHaveLength(0);
    };
    noRadios();
    const templates = { course: 'course-blueprint', wiki: 'wiki-handbook', board: 'academic-rnr' };
    /** One filter is pressed, and the templates of `kinds` are there, no others. */
    const shows = (filter: string, kinds: string[]): void => {
      for (const one of ['all', 'board', 'wiki', 'course']) {
        const pressed = String(one === filter);
        expect(screen.getByTestId(`template-filter-${one}`)).toHaveAttribute(
          'aria-pressed',
          pressed,
        );
      }
      for (const [kind, key] of Object.entries(templates)) {
        (kinds.includes(kind) ? isThere : isGone)(`use-template-${key}`);
      }
    };

    await press('new-tab-templates');
    await screen.findByTestId('use-template-course-blueprint');
    shows('all', ['course', 'wiki', 'board']);
    // Filter pills are pressed buttons, never radios.
    noRadios();
    for (const kind of ['course', 'board', 'wiki']) {
      await press(`template-filter-${kind}`);
      shows(kind, [kind]);
    }
    await press('template-filter-all');
    shows('all', ['course', 'wiki', 'board']);
  });

  it('preserves starter-kit in-flight guard and error state across tab switches', async () => {
    const { backend, workspace } = await makeSharedWorkspace();
    const kits = holdKits(backend);
    show(workspace);
    /** Only mounted panels are referenced by aria-controls. */
    const mounted = (): string[] =>
      ['blank', 'templates', 'kits'].filter((tab) =>
        screen.getByTestId(`new-tab-${tab}`).hasAttribute('aria-controls'),
      );
    expect(mounted()).toEqual(['blank']);

    await kits.start();
    expect(screen.getByTestId('create-starter-edu_lab_seminar')).toBeDisabled();

    // Switching away and back keeps StarterTemplatesSection mounted so the in-flight guard holds.
    await press('new-tab-blank');
    expect(mounted()).toEqual(['blank', 'kits']);
    await press('new-tab-kits');
    expect(screen.getByTestId('create-starter-edu_lab_seminar')).toBeDisabled();
    await press('create-starter-edu_lab_seminar');
    expect(kits.create).toHaveBeenCalledTimes(1);

    // A rejection settling while on another tab surfaces its error once returning to Starter kits.
    await press('new-tab-blank');
    await kits.refuse(new Error('network down'));
    await press('new-tab-kits');
    expect(await screen.findByTestId('starter-template-error')).toBeVisible();
  });

  it('ignores a deferred starter-kit completion after the dialog closes and reopens', async () => {
    const { world, backend, workspace } = await makeSharedWorkspace();
    const kits = holdKits(backend);
    const { onEditTemplate, reopen } = show(workspace);
    await kits.start();
    await reopen();
    await kits.answer([container(world, 'kit-board', 'board', 'Lab Seminar')]);
    expect(onEditTemplate).not.toHaveBeenCalled();
    expect(screen.getByTestId('template-picker')).toBeVisible();
  });

  it('ignores a deferred starter-kit completion after switching to Invited only and picking an initial member', async () => {
    const { world, backend, workspace, otherId } = await makeSharedWorkspace();
    const kits = holdKits(backend);
    const { onEditTemplate } = show(workspace);
    await kits.start();
    await press('new-visibility-private');
    await screen.findByTestId('new-private-members');
    await pick(otherId);
    isGone('new-tab-kits');
    await kits.answer([container(world, 'kit-board', 'board', 'Lab Seminar')]);
    expect(onEditTemplate).not.toHaveBeenCalled();
    expect(screen.getByTestId('template-picker')).toBeVisible();
  });

  it('wires aria-describedby on the open visibility radio only while its hint is rendered and falls back Enter focus to panels', async () => {
    const { backend, workspace } = await makeSharedWorkspace();
    const templates = held<Container[]>();
    vi.spyOn(workspace, 'templates').mockReturnValue(templates.promise);
    const kits = holdKits(backend);
    show(workspace);

    const openRadio = screen.getByTestId('new-visibility-open');
    const privateRadio = screen.getByTestId('new-visibility-private');
    const hintId = openRadio.getAttribute('aria-describedby') ?? '';
    expect(document.getElementById(hintId)).toHaveTextContent('Acme');
    expect(privateRadio).not.toHaveAttribute('aria-describedby');

    await fireEvent.click(privateRadio);
    expect(openRadio).not.toHaveAttribute('aria-describedby');
    expect(privateRadio).not.toHaveAttribute('aria-describedby');
    expect(document.getElementById(hintId)).toBeNull();

    // While templates are loading (no enabled buttons), Enter in title moves focus to the panel.
    await press('new-tab-templates');
    await entersTo(panelOf('new-tab-templates'));
    templates.answer([]);

    // While a starter kit is in flight (all kit buttons disabled), Enter moves focus to the kits panel.
    await kits.start();
    await entersTo(panelOf('new-tab-kits'));
    await kits.answer([]);
  });

  it('resets active tab and template kind filter when the dialog closes and reopens', async () => {
    const { world, workspace } = await makeSharedWorkspace();
    addBuiltin(world, 'course', 'Study Blueprint', 'course-blueprint');
    const { reopen } = show(workspace, true);
    const isPressed = async (kind: string, pressed: boolean): Promise<void> => {
      const filter = await screen.findByTestId(`template-filter-${kind}`);
      expect(filter).toHaveAttribute('aria-pressed', String(pressed));
    };

    await press('new-tab-templates');
    await fireEvent.click(await screen.findByTestId('template-filter-course'));
    await isPressed('course', true);
    await reopen();
    isChosen('new-tab-blank');
    await press('new-tab-templates');
    await isPressed('all', true);
    await isPressed('course', false);
  });

  it('enforces the 200-entry cap on initial users and teams in NewInitialMembersPicker', async () => {
    const { workspace } = await makeSharedWorkspace();
    const full = Array.from({ length: INITIAL_MEMBERS_MAX }, (_, i) => `id-${i}`);
    const users: InitialContainerMember[] = full.map((userId) => ({ userId, role: 'viewer' }));
    const teams: InitialContainerTeam[] = full.map((teamId) => ({ teamId, role: 'viewer' }));
    render(NewInitialMembersPicker, { props: { workspace, users, teams } });
    expect(screen.getByTestId('new-private-members-search')).toBeDisabled();
    expect(screen.getByText(/at most 200 people/i)).toBeInTheDocument();
    expect(await screen.findByText(/at most 200 groups/i)).toBeInTheDocument();
  });

  it('clears stale search candidates immediately, ignores delayed responses, and restricts non-admin creators', async () => {
    const { workspace } = await makeSharedWorkspace();
    if (workspace.info) workspace.info = { ...workspace.info, role: 'member' };

    // A user found only via `searchUsers`, with explicit control over each in-flight query.
    const alice = {
      id: uuid('u901'),
      username: 'alice-remote',
      displayName: 'Alice Remote',
      email: '',
      createdAt: 1,
      updatedAt: 1,
    };
    const pending: { asked: string; answer: (users: (typeof alice)[]) => void }[] = [];
    vi.spyOn(workspace, 'searchUsers').mockImplementation((asked) => {
      const { promise, answer } = held<(typeof alice)[]>();
      pending.push({ asked, answer });
      return promise;
    });
    /** Answers the oldest search for `asked` that waits. */
    const answers = async (asked: string, users: (typeof alice)[]): Promise<void> => {
      const [next] = pending.splice(
        pending.findIndex((one) => one.asked === asked),
        1,
      );
      expect(next?.asked).toBe(asked);
      next?.answer(users);
      await Promise.resolve();
      await tick();
    };
    render(NewInitialMembersPicker, { props: { workspace, users: [], teams: [] } });
    const type = (value: string): Promise<boolean> =>
      fireEvent.input(screen.getByTestId('new-private-members-search'), { target: { value } });
    const showsNobody = (): void => {
      isGone('new-private-members-candidates');
      expect(screen.queryByText(/Alice Remote/)).toBeNull();
      isGone('new-private-members-no-matches');
    };

    // Resolve "Alice" first without picking her, then switch to "Bob" whose search stays pending:
    // "Alice Remote" must vanish immediately while "Bob" is in flight.
    await type('Alice');
    await answers('Alice', [alice]);
    expect(await screen.findByText(/Alice Remote/)).toBeInTheDocument();
    await type('Bob');
    showsNobody();

    // Start a delayed "Alice" search, switch to "Bob", then settle the delayed "Alice" response
    // after "Bob" starts: the out-of-order response must be ignored.
    await type('Alice');
    await type('Bob');
    await answers('Alice', [alice]);
    showsNobody();

    // Superseded first "Bob" settling empty is ignored; active second "Bob" settling empty shows no-matches.
    await answers('Bob', []);
    isGone('new-private-members-no-matches');
    await answers('Bob', []);
    expect(await screen.findByTestId('new-private-members-no-matches')).toBeInTheDocument();

    // Now search and pick "Alice": non-admin creator cannot verify guest status via `people.members`
    // -> never offered `admin`, and the picked label survives subsequent query changes.
    await type('Alice');
    await answers('Alice', [alice]);
    await fireEvent.click(await screen.findByTestId('new-private-member-add'));
    const row = screen.getByTestId('new-private-member-row');
    expect(row).toHaveTextContent('Alice Remote');
    expect(rolesIn(row)).toEqual(['editor', 'commenter', 'viewer']);

    await type('Zed');
    expect(row).toHaveTextContent('Alice Remote');
    isGone('new-private-members-candidates');
    await answers('Zed', []);
    expect(await screen.findByTestId('new-private-members-no-matches')).toBeInTheDocument();
  });

  it('forwards members atomically through newRnrBoard for a private R&R board', async () => {
    const { workspace, world, otherId } = await makeSharedWorkspace();
    if (workspace.info) workspace.info = { ...workspace.info, role: 'member' };
    const teams = [{ teamId: TEAM_DESIGN.id, role: 'viewer' as const }];
    const rnr = await makeNew(workspace, 'board', {
      title: 'Private R&R',
      visibility: 'private',
      template: 'academic-rnr',
      members: { users: [{ userId: otherId, role: 'commenter' }], teams },
    });
    if (!rnr) throw new Error('expected R&R board');
    expect(await roleOf(workspace.backend, rnr.id, otherId)).toBe('commenter');
    expect(world.containerTeams.get(rnr.id)).toEqual(teams);
  });
});
