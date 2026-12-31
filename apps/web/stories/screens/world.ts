/**
 * Deterministic in-memory world builder for full-screen Storybook stories.
 *
 * Uses `World(() => STORY_NOW)` and `MemoryBackend` with `latency = 0`,
 * `shareRooms = undefined`, zero network fetches, and 100% synthetic data.
 */
import { display } from '$lib/display.svelte.ts';
import { getLocale } from '$lib/i18n/paraglide/runtime.js';
import { DEFAULT_ACCOUNT_SETTINGS } from '$lib/logic/account-settings.ts';
import type { Assistant } from '$lib/state/assistant.ts';
import type { Account, AccountToday, Category } from '$lib/state/backend.ts';
import type { BoardAutomations } from '$lib/state/board-automation-types.ts';
import type { BoardForms } from '$lib/state/board-form-types.ts';
import type { Bookings } from '$lib/state/booking-types.ts';
import type { CatalogsApi } from '$lib/state/catalog-types.ts';
import type { Computed } from '$lib/state/computed-types.ts';
import type { GoalsApi } from '$lib/state/goal-types.ts';
import type { LibraryApi } from '$lib/state/library-types.ts';
import { MemoryBackend } from '$lib/state/memory/backend.ts';
import { MemoryOrganizations } from '$lib/state/memory/organizations.ts';
import { seedUsers } from '$lib/state/memory/users.ts';
import type { World } from '$lib/state/memory/world.ts';
import type { Offline } from '$lib/state/offline.svelte.ts';
import type { Organizations } from '$lib/state/organization.ts';
import type { People } from '$lib/state/people-types.ts';
import type { ReaderApi } from '$lib/state/reader-types.ts';

import { STORY_NOW } from '../fixtures.ts';
import {
  bi,
  STORY_BOARD_ID,
  STORY_COURSE_ID,
  STORY_CSAT_COURSE_ID,
  STORY_DIARY_ID,
  STORY_GOAL_ID,
  STORY_JOURNAL_ID,
  STORY_MEMBER_ALEX_ID,
  STORY_MEMBER_MINJUN_ID,
  STORY_MEMBER_SEOYEON_ID,
  STORY_ORG_ID,
  STORY_PERSONAL_WS_ID,
  STORY_READER_ID,
  STORY_RNR_BOARD_ID,
  STORY_TEAM_WS_ID,
  STORY_TRIP_EMPTY_ID,
  STORY_TRIP_ID,
  STORY_WIKI_ID,
  type StoryLocaleCode,
} from './ids.ts';
import { seedRoadmapBoard } from './seed-board.ts';
import { seedTeamContainers } from './seed-containers.ts';
import { seedCsatCourse } from './seed-csat-course.ts';
import { StoryWorld } from './seed-history.ts';
import { seedPersonalAndActivity, seedStoryAsyncDomains } from './seed-personal.ts';
import { seedRevisionBoard } from './seed-rnr-board.ts';
import { seedWorkload } from './seed-workload.ts';
import { createStoryAccount, createStoryPeople } from './story-account.ts';
import { createStoryAssistant } from './story-assistant.ts';
import { createStoryBoardAutomations } from './story-automations.ts';
import {
  createStoryBoardForms,
  createStoryBookings,
  seedWorkspaceTemplates,
} from './story-board-extras.ts';
import { createStoryComputed } from './story-computed.ts';
import {
  createStoryCatalogsApi,
  createStoryGoalsApi,
  createStoryLibraryApi,
  createStoryReaderApi,
} from './story-domains.ts';
import { createStoryOffline } from './story-offline.ts';

/**
 * What a story asks for beyond the world every story has: each would show on other screens
 * too (a tool in the top bar, a strip over the page, a board in the sidebar and the graph).
 */
export interface StoryExtras {
  /** The AI assistant is on, and answers from `story-assistant.ts`. */
  readonly assistant?: boolean;
  /** The connection dropped: copies are shown, and changes wait or were refused. */
  readonly offline?: boolean;
  /** The board of a journal revision. */
  readonly revisionBoard?: boolean;
  /** The course of online lectures a learner finishes before the CSAT. */
  readonly csatCourse?: boolean;
  /** Two more weeks of cards on the roadmap, and some nobody has touched for as long. */
  readonly workload?: boolean;
}

export interface StoryWorldOptions {
  readonly locale?: StoryLocaleCode;
  readonly personalLocked?: boolean;
  readonly emptyWorkspace?: boolean;
  readonly diaryWrittenToday?: boolean;
  readonly extras?: StoryExtras | undefined;
}

export interface StoryWorldBundle {
  readonly world: World;
  readonly backend: StoryBackend;
  readonly account: Account;
  readonly people: People;
  readonly organizations: Organizations;
  readonly seedAsync: () => Promise<void>;
}

const DAY = 86_400_000;

export class StoryBackend extends MemoryBackend {
  readonly #locale: StoryLocaleCode;
  readonly #emptyWorkspace: boolean;
  readonly #goalsApi: GoalsApi;
  readonly #catalogsApi: CatalogsApi;
  readonly #readerApi: ReaderApi;
  readonly #libraryApi: LibraryApi;
  readonly #automationsApi: BoardAutomations;
  readonly #formsApi: BoardForms;
  readonly #bookingsApi: Bookings;
  readonly #assistantApi: Assistant | undefined;

  readonly goals: () => Promise<GoalsApi>;
  readonly catalogs: () => Promise<CatalogsApi>;
  readonly reader: () => Promise<ReaderApi>;
  readonly library: () => Promise<LibraryApi>;
  readonly boardAutomations: () => Promise<BoardAutomations>;
  readonly boardForms: () => Promise<BoardForms>;
  readonly bookings: () => Promise<Bookings>;
  readonly computed: () => Promise<Computed>;
  readonly offline?: Offline;

  constructor(
    world: World,
    userId: string,
    locale: StoryLocaleCode,
    { emptyWorkspace = false, extras = {} }: Pick<StoryWorldOptions, 'emptyWorkspace' | 'extras'>,
  ) {
    super(world, userId);
    this.latency = 0;
    this.#locale = locale;
    this.#emptyWorkspace = emptyWorkspace;
    this.#goalsApi = createStoryGoalsApi(locale);
    this.#catalogsApi = createStoryCatalogsApi(locale);
    this.#readerApi = createStoryReaderApi(locale);
    this.#libraryApi = createStoryLibraryApi(locale);
    this.#automationsApi = createStoryBoardAutomations(world, locale);
    this.#formsApi = createStoryBoardForms(locale);
    this.#bookingsApi = createStoryBookings(locale);
    this.goals = () => Promise.resolve(this.#goalsApi);
    this.catalogs = () => Promise.resolve(this.#catalogsApi);
    this.reader = () => Promise.resolve(this.#readerApi);
    this.library = () => Promise.resolve(this.#libraryApi);
    this.boardAutomations = () => Promise.resolve(this.#automationsApi);
    this.boardForms = () => Promise.resolve(this.#formsApi);
    this.bookings = () => Promise.resolve(this.#bookingsApi);
    this.computed = () => Promise.resolve(createStoryComputed(world));
    this.#assistantApi = extras.assistant ? createStoryAssistant(locale) : undefined;
    if (extras.offline) this.offline = createStoryOffline();
  }

  override get assistant(): Assistant | undefined {
    return this.#assistantApi;
  }

  override async accountToday(): Promise<AccountToday> {
    const base = await super.accountToday();
    if (this.#emptyWorkspace) return base;
    return {
      ...base,
      dueGoalCheckins: [
        {
          goalId: STORY_GOAL_ID,
          title: bi(
            this.#locale,
            'Ship responsive FVOCI workspace experience',
            '반응형 FVOCI 워크스페이스 완성',
          ),
          periodLabel: '2026 Q4',
          status: 'on_track',
          lastCheckinAt: STORY_NOW - 8 * DAY,
          workspace: {
            workspaceId: STORY_TEAM_WS_ID,
            workspaceName: this.world.workspace.title,
            orgId: STORY_ORG_ID,
            orgName: this.world.workspace.title,
            isPersonal: false,
          },
        },
      ],
    };
  }
}

function seedStoryMembers(world: World, locale: StoryLocaleCode): void {
  seedUsers(world, [
    {
      id: STORY_READER_ID,
      username: 'hana',
      displayName: bi(locale, 'Hana Kim', '김하나'),
      email: 'hana@example.test',
      isAdmin: true,
      hasPassword: true,
      createdAt: STORY_NOW - 180 * DAY,
      updatedAt: STORY_NOW - DAY,
    },
    {
      id: STORY_MEMBER_MINJUN_ID,
      username: 'minjun',
      displayName: bi(locale, 'Minjun Lee', '이민준'),
      email: 'minjun@example.test',
      createdAt: STORY_NOW - 150 * DAY,
      updatedAt: STORY_NOW - DAY,
    },
    {
      id: STORY_MEMBER_SEOYEON_ID,
      username: 'seoyeon',
      displayName: bi(locale, 'Seoyeon Park', '박서연'),
      email: 'seoyeon@example.test',
      createdAt: STORY_NOW - 120 * DAY,
      updatedAt: STORY_NOW - DAY,
    },
    {
      id: STORY_MEMBER_ALEX_ID,
      username: 'alex',
      displayName: 'Alex Rivera',
      email: 'alex@example.test',
      createdAt: STORY_NOW - 90 * DAY,
      updatedAt: STORY_NOW - DAY,
    },
  ]);
}

function buildStoryCategories(
  locale: StoryLocaleCode,
  emptyWorkspace: boolean,
  { revisionBoard, csatCourse }: StoryExtras,
): Category[] {
  const teamCategories: Category[] = emptyWorkspace
    ? [
        {
          id: 'cat-team-system',
          name: 'Boards',
          userId: STORY_READER_ID,
          workspaceId: STORY_TEAM_WS_ID,
          type: 'system',
          sortOrder: 0,
          containerIds: [],
          hiddenContainerIds: [],
          createdAt: STORY_NOW - 30 * DAY,
          updatedAt: STORY_NOW - 30 * DAY,
        },
      ]
    : [
        {
          id: 'cat-team-product',
          name: bi(locale, 'Product', '제품'),
          userId: STORY_READER_ID,
          workspaceId: STORY_TEAM_WS_ID,
          type: 'custom',
          sortOrder: 0,
          containerIds: [STORY_BOARD_ID, STORY_WIKI_ID, STORY_JOURNAL_ID],
          hiddenContainerIds: [],
          createdAt: STORY_NOW - 30 * DAY,
          updatedAt: STORY_NOW - DAY,
        },
        {
          id: 'cat-team-learning',
          name: bi(locale, 'Learning & Offsite', '학습 · 워크숍'),
          userId: STORY_READER_ID,
          workspaceId: STORY_TEAM_WS_ID,
          type: 'custom',
          sortOrder: 1,
          containerIds: [
            STORY_COURSE_ID,
            STORY_TRIP_ID,
            STORY_TRIP_EMPTY_ID,
            ...(revisionBoard ? [STORY_RNR_BOARD_ID] : []),
            ...(csatCourse ? [STORY_CSAT_COURSE_ID] : []),
          ],
          hiddenContainerIds: [],
          createdAt: STORY_NOW - 30 * DAY,
          updatedAt: STORY_NOW - DAY,
        },
        {
          id: 'cat-team-system',
          name: 'Boards',
          userId: STORY_READER_ID,
          workspaceId: STORY_TEAM_WS_ID,
          type: 'system',
          sortOrder: 2,
          containerIds: [],
          hiddenContainerIds: [],
          createdAt: STORY_NOW - 30 * DAY,
          updatedAt: STORY_NOW - 30 * DAY,
        },
      ];
  const personalCategories: Category[] = [
    {
      id: 'cat-personal-system',
      name: 'Boards',
      userId: STORY_READER_ID,
      workspaceId: STORY_PERSONAL_WS_ID,
      type: 'system',
      sortOrder: 0,
      containerIds: [STORY_DIARY_ID],
      hiddenContainerIds: [],
      createdAt: STORY_NOW - 30 * DAY,
      updatedAt: STORY_NOW - DAY,
    },
  ];
  return [...teamCategories, ...personalCategories];
}

export function createStoryWorld(options: StoryWorldOptions = {}): StoryWorldBundle {
  const locale: StoryLocaleCode = options.locale ?? (getLocale() === 'ko' ? 'ko' : 'en');
  const emptyWorkspace = options.emptyWorkspace === true;
  const world = new StoryWorld();
  world.shareRooms = undefined;
  world.searchEnabled = true;
  world.aiEnabled = false;
  world.tripGeo = { enabled: false, hasKey: false, keyHint: '', updatedAt: 0 };

  const teamTitle = bi(locale, 'FVOCI Product Team', 'FVOCI 제품 팀');
  world.workspace = {
    id: STORY_TEAM_WS_ID,
    orgId: STORY_ORG_ID,
    title: teamTitle,
    kind: 'shared',
    role: 'admin',
  };

  seedStoryMembers(world, locale);
  world.organizations.set(STORY_READER_ID, [{ id: STORY_ORG_ID, name: teamTitle, role: 'admin' }]);

  // Preserve the active Storybook toolbar theme & density so `workspace.load()` never clobbers them.
  world.settings.set(STORY_READER_ID, {
    ...DEFAULT_ACCOUNT_SETTINGS,
    language: locale,
    timeZone: 'Asia/Seoul',
    weekStart: 'monday',
    hourCycle: 'h23',
    theme: display.settings.theme,
    density: display.settings.density,
  });

  if (!emptyWorkspace) {
    seedRoadmapBoard(world, locale);
    seedTeamContainers(world, locale);
    seedWorkspaceTemplates(world, locale);
    if (options.extras?.revisionBoard) seedRevisionBoard(world, locale);
    if (options.extras?.csatCourse) seedCsatCourse(world, locale);
    if (options.extras?.workload) seedWorkload(world, locale);
    world.publicLinks.set(STORY_BOARD_ID, { enabled: true, token: 'story-board-read-token' });
    world.publicLinks.set(STORY_WIKI_ID, { enabled: true, token: 'story-wiki-read-token' });
    world.publicLinks.set(STORY_JOURNAL_ID, { enabled: true, token: 'story-journal-read-token' });
    world.publicLinks.set(STORY_TRIP_ID, { enabled: true, token: 'story-trip-read-token' });
    world.favorites.set(`${STORY_READER_ID}/${STORY_TEAM_WS_ID}`, [STORY_BOARD_ID, STORY_WIKI_ID]);
  }
  seedPersonalAndActivity(world, {
    locale,
    personalLocked: options.personalLocked,
    diaryWrittenToday: options.diaryWrittenToday,
  });
  world.categories.set(
    STORY_READER_ID,
    buildStoryCategories(locale, emptyWorkspace, options.extras ?? {}),
  );

  const backend = new StoryBackend(world, STORY_READER_ID, locale, options);
  const account = createStoryAccount(world, backend, STORY_READER_ID, locale);
  const people = createStoryPeople(world);
  const organizations = new MemoryOrganizations(world, STORY_READER_ID);

  return {
    world,
    backend,
    account,
    people,
    organizations,
    seedAsync: () =>
      emptyWorkspace ? Promise.resolve() : seedStoryAsyncDomains(world, backend, locale),
  };
}
