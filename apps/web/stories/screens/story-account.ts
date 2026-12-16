/**
 * Deterministic zero-network stubs for `Account`, `People`, and optional
 * workspace module APIs (`GoalsApi`, `CatalogsApi`, `ReaderApi`, `LibraryApi`)
 * so assembled Storybook screens render the full authentic shell and remain
 * ready for every module screen in `t2`–`t7`.
 */
import type { Account, AccountDeletion } from '$lib/state/backend.ts';
import type { Catalog, CatalogEntry, CatalogRecap, CatalogsApi } from '$lib/state/catalog-types.ts';
import type { GoalDetail, GoalList, GoalsApi, GoalView } from '$lib/state/goal-types.ts';
import type { LibraryApi, LibraryItemView } from '$lib/state/library-types.ts';
import type { People, WorkspaceMember } from '$lib/state/people-types.ts';
import type { ReaderApi, ReaderFeed, ReaderItem } from '$lib/state/reader-types.ts';
import type { Security } from '$lib/state/security.ts';
import type { MemoryBackend } from '$lib/state/memory/backend.ts';
import type { World } from '$lib/state/memory/world.ts';

import { STORY_NOW } from '../fixtures.ts';
import {
  bi,
  STORY_BOARD_ID,
  STORY_GOAL_ID,
  STORY_ORG_ID,
  STORY_PERSONAL_WS_ID,
  STORY_READER_ID,
  STORY_TEAM_WS_ID,
  type StoryLocaleCode,
} from './ids.ts';

const DAY = 86_400_000;

export function createStoryAccount(
  world: World,
  backend: MemoryBackend,
  userId: string,
  locale: StoryLocaleCode,
): Account {
  const security: Security = {
    passkeys: () =>
      Promise.resolve([
        {
          id: 'passkey-story-1',
          label: bi(locale, 'Work Laptop Passkey', '업무용 노트북 패스키'),
          createdAt: STORY_NOW - 30 * DAY,
          lastUsedAt: STORY_NOW - DAY,
          transports: ['internal'],
          backedUp: true,
        },
      ]),
    addPasskey: (label) =>
      Promise.resolve({
        id: world.newId(),
        label,
        createdAt: STORY_NOW,
        transports: ['internal'],
        backedUp: true,
      }),
    renamePasskey: () => Promise.resolve(),
    removePasskey: () => Promise.resolve(),
    stepUpState: () =>
      Promise.resolve({
        password: true,
        passkey: true,
        steppedUpAt: STORY_NOW,
        method: 'password',
        windowMillis: 15 * 60_000,
      }),
    stepUpWithPasskey: () => Promise.resolve(),
    signInWithPasskey: () => Promise.resolve(),
    orgDeletion: (orgId) =>
      Promise.resolve({
        orgId,
        name: world.workspace.title,
        graceDays: 30,
        requirePasskey: false,
      }),
    scheduleOrgDeletion: (orgId, name) =>
      Promise.resolve({
        orgId,
        name,
        graceDays: 30,
        requirePasskey: false,
      }),
    cancelOrgDeletion: () => Promise.resolve(),
    orgPasskeyPolicy: () => Promise.resolve({ required: false, canRequire: true }),
    setOrgPasskeyPolicy: (_orgId, required) => Promise.resolve({ required, canRequire: true }),
  };

  const deletionInfo: AccountDeletion = {
    graceDays: 30,
    proof: 'password',
    lastInstanceAdmin: false,
    soleAdminOf: [],
    organizations: [
      {
        id: STORY_PERSONAL_WS_ID,
        kind: 'personal',
        name: '',
        boards: 0,
        wikis: 0,
        courses: 0,
        journals: 0,
        diaries: 1,
        files: 0,
      },
    ],
  };

  return {
    signIn: () => Promise.resolve(),
    signInWithPasskey: () => Promise.resolve(),
    security: () => Promise.resolve(security),
    orgDeletionsWaiting: () => Promise.resolve([]),
    register: () => Promise.resolve('made'),
    previewInvitation: () =>
      Promise.resolve({
        workspaceName: world.workspace.title,
        inviterName: bi(locale, 'Hana Kim', '김하나'),
        ssoRequired: false,
      }),
    acceptInvitation: () => Promise.resolve({ workspaceId: STORY_TEAM_WS_ID }),
    signOut: () => Promise.resolve(),
    changePassword: () => Promise.resolve(),
    setPassword: () => Promise.resolve(),
    loginOptions: () =>
      Promise.resolve({
        registrationOpen: true,
        mailEnabled: false,
        emailVerification: false,
        organizationRequired: false,
        signupValve: 'open',
        passkeys: true,
      }),
    legalLinks: () => Promise.resolve({}),
    legalPolicy: () => backend.privacy.legalPolicy(),
    personalData: () => backend.privacy.personalData(),
    reconsent: (request) => backend.privacy.reconsent(request),
    startOidc: () => Promise.resolve('https://example.invalid/oidc'),
    startOidcCarryOver: () => Promise.resolve('https://example.invalid/oidc'),
    finishHeldSignIn: () => Promise.resolve(),
    identities: () => Promise.resolve([]),
    unlinkIdentity: () => Promise.resolve(),
    deletion: () => Promise.resolve(deletionInfo),
    requestDeletion: () => Promise.resolve(STORY_NOW + 30 * DAY),
    leaveOrganization: () => Promise.resolve(),
    cancelDeletion: () => Promise.resolve(),
    emailChange: {
      request: () => Promise.resolve(),
      resend: () => Promise.resolve(),
      cancel: () => Promise.resolve(),
      confirm: () => Promise.resolve(),
      revert: () => Promise.resolve(undefined),
      completeEdu: () => Promise.resolve(),
    },
    apiTokens: {
      list: () => Promise.resolve([]),
      issue: (draft) =>
        Promise.resolve({
          token: 'fvoci_pat_story_placeholder',
          apiToken: {
            id: world.newId(),
            userId,
            name: draft.name,
            tokenPrefix: 'fvoci_pat_story1',
            scope: draft.scope,
            workspaces: [
              { workspaceId: STORY_TEAM_WS_ID, orgId: STORY_ORG_ID, name: world.workspace.title },
            ],
            allowPersonalSpace: draft.allowPersonalSpace,
            notifySelf: draft.notifySelf,
            createdAt: STORY_NOW,
            expiresAt: STORY_NOW + draft.expiresInDays * DAY,
          },
        }),
      revoke: () => Promise.resolve(),
    },
    davTokens: () =>
      Promise.resolve({
        list: () => Promise.resolve([]),
        issue: (draft) =>
          Promise.resolve({
            token: 'fvoci_dav_story_placeholder',
            davToken: {
              id: world.newId(),
              userId,
              orgId: STORY_ORG_ID,
              orgName: world.workspace.title,
              workspaceId: STORY_TEAM_WS_ID,
              workspaceName: world.workspace.title,
              name: draft.name,
              tokenPrefix: 'fvoci_dav_story1',
              scopes: draft.scopes,
              access: draft.access ?? 'read_write',
              createdAt: STORY_NOW,
            },
          }),
        revoke: () => Promise.resolve(),
      }),
    calendarFeed: {
      status: () => Promise.resolve({ active: false }),
      issue: () =>
        Promise.resolve({
          active: true,
          createdAt: STORY_NOW,
          httpsUrl: 'https://example.invalid/feed.ics',
          webcalUrl: 'webcal://example.invalid/feed.ics',
        }),
      revoke: () => Promise.resolve(),
    },
  };
}

export function createStoryPeople(world: World): People {
  const members = (): WorkspaceMember[] =>
    [...world.users.values()].map((user, index) => ({
      userId: user.id,
      username: user.username,
      displayName: user.displayName,
      role: index === 0 ? 'admin' : 'member',
      assignableRoles: ['admin', 'member', 'guest'],
    }));
  let guestsAllowed = true;
  return {
    members: () => Promise.resolve(members()),
    setRole: (_workspaceId, targetUserId, role) => {
      const found = members().find((member) => member.userId === targetUserId) ?? members()[0];
      if (!found) return Promise.reject(new Error('no workspace members'));
      return Promise.resolve({ ...found, role });
    },
    removeMember: () => Promise.resolve(),
    invitations: () => Promise.resolve([]),
    inviteMembers: () =>
      Promise.resolve({
        id: world.newId(),
        role: 'member',
        createdBy: STORY_READER_ID,
        createdAt: STORY_NOW,
        expiresAt: STORY_NOW + 7 * DAY,
        uses: 0,
        token: 'story-invite-member',
      }),
    inviteGuest: (_workspaceId, containerId) =>
      Promise.resolve({
        id: world.newId(),
        role: 'guest',
        containerId,
        createdBy: STORY_READER_ID,
        createdAt: STORY_NOW,
        expiresAt: STORY_NOW + 7 * DAY,
        uses: 0,
        token: 'story-invite-guest',
      }),
    revokeInvitation: () => Promise.resolve(),
    guestInvitations: () => Promise.resolve(guestsAllowed),
    setGuestInvitations: (_workspaceId, enabled) => {
      guestsAllowed = enabled;
      return Promise.resolve(guestsAllowed);
    },
  };
}

export function createStoryGoalsApi(locale: StoryLocaleCode): GoalsApi {
  const keyResult: GoalView['keyResults'][number] = {
    id: 'kr-viewport-audit',
    goalId: STORY_GOAL_ID,
    title: bi(locale, 'Verify all 6 layout viewports across screens', '전 화면 6개 뷰포트 검증'),
    unit: '%',
    startValue: 0,
    currentValue: 68,
    targetValue: 100,
    weight: 1,
    sourceKind: 'board_cards_percent',
    sourceContainerId: STORY_BOARD_ID,
    sourceTitle: bi(locale, 'FVOCI Product Roadmap', 'FVOCI 제품 로드맵'),
    sourceReadable: true,
    live: true,
    syncedAt: STORY_NOW,
    progressPercent: 68,
    sortOrder: 0,
    createdAt: STORY_NOW - 30 * DAY,
    updatedAt: STORY_NOW - DAY,
  };
  const latestCheckin: NonNullable<GoalView['latestCheckin']> = {
    id: 'checkin-q4-1',
    goalId: STORY_GOAL_ID,
    authorId: STORY_READER_ID,
    status: 'on_track',
    progressPercent: 68,
    progressNote: bi(
      locale,
      'Today Hub and Shell viewports verified.',
      '오늘 허브와 셸 뷰포트 검증 완료.',
    ),
    blockersNote: '',
    nextFocusNote: bi(locale, 'Board views and card dialogs.', '보드 뷰와 카드 대화상자 점검.'),
    createdAt: STORY_NOW - 8 * DAY,
  };
  const goalView: GoalView = {
    goal: {
      id: STORY_GOAL_ID,
      workspaceId: STORY_TEAM_WS_ID,
      parentGoalId: null,
      ownerUserId: STORY_READER_ID,
      createdBy: STORY_READER_ID,
      title: bi(
        locale,
        'Ship responsive FVOCI workspace experience',
        '반응형 FVOCI 워크스페이스 완성',
      ),
      description: bi(
        locale,
        'Keep every core screen legible and keyboard-accessible from 390px to 1920px.',
        '390px부터 1920px까지 모든 핵심 화면의 가독성과 키보드 접근성을 유지합니다.',
      ),
      periodLabel: '2026 Q4',
      startDate: '2026-10-01',
      dueDate: '2026-12-31',
      status: 'on_track',
      sortOrder: 0,
      archivedAt: null,
      createdAt: STORY_NOW - 30 * DAY,
      updatedAt: STORY_NOW - 2 * DAY,
    },
    progressPercent: 68,
    keyResults: [keyResult],
    latestCheckin,
    needsCheckin: true,
  };

  const list: GoalList = {
    goals: [goalView],
    periods: ['2026 Q4'],
    activeCount: 1,
    activeLimit: 20,
  };
  const detail: GoalDetail = {
    view: goalView,
    childGoalIds: [],
    history: [
      { postedAt: STORY_NOW - 15 * DAY, progressPercent: 42, status: 'on_track' },
      { postedAt: STORY_NOW - 8 * DAY, progressPercent: 68, status: 'on_track' },
    ],
  };

  return {
    list: () => Promise.resolve(list),
    get: () => Promise.resolve(detail),
    create: () => Promise.resolve(goalView),
    patch: () => Promise.resolve(goalView),
    remove: () => Promise.resolve(),
    createKeyResult: () => Promise.resolve(keyResult),
    patchKeyResult: () => Promise.resolve(keyResult),
    removeKeyResult: () => Promise.resolve(),
    checkins: () => Promise.resolve({ checkins: [latestCheckin], nextCursor: null }),
    postCheckin: () => Promise.resolve({ checkin: latestCheckin, goal: goalView }),
    removeCheckin: () => Promise.resolve(),
  };
}

export function createStoryCatalogsApi(locale: StoryLocaleCode): CatalogsApi {
  const catalog: Catalog = {
    id: 'catalog-coffee',
    workspaceId: STORY_TEAM_WS_ID,
    title: bi(locale, 'Quiet Work Cafes', '작업하기 좋은 카페'),
    icon: '☕',
    category: 'cafe_drink',
    description: bi(
      locale,
      'Tested spots with calm lighting and power outlets.',
      '조용한 조명과 콘센트가 있는 공간 모음.',
    ),
    sortOrder: 0,
    createdBy: STORY_READER_ID,
    createdAt: STORY_NOW - 20 * DAY,
    updatedAt: STORY_NOW - 2 * DAY,
    entryCount: 1,
    placedCount: 1,
  };
  const entry: CatalogEntry = {
    id: 'catalog-entry-1',
    workspaceId: STORY_TEAM_WS_ID,
    catalogId: catalog.id,
    title: bi(locale, 'Seongsu Roastery Lab', '성수 로스터리 랩'),
    subtitle: bi(locale, 'Filter coffee & long oak table', '필터 커피와 넓은 원목 테이블'),
    ratingHalf: 9,
    oneLiner: bi(
      locale,
      'Bright natural light and zero glare on laptop screens.',
      '자연광이 부드럽고 모니터 눈부심이 적다.',
    ),
    notes: '',
    experiencedOn: '2026-11-08',
    tags: ['coffee', 'seoul'],
    lat: 37.5446,
    lng: 127.0559,
    placeName: bi(locale, 'Seongsu-dong', '성수동'),
    formattedAddress: bi(locale, 'Seongdong-gu, Seoul', '서울 성동구 성수동'),
    region: bi(locale, 'Seoul', '서울'),
    countryCode: 'KR',
    mapsUrl: '',
    cover: null,
    createdBy: STORY_READER_ID,
    createdAt: STORY_NOW - 5 * DAY,
    updatedAt: STORY_NOW - 5 * DAY,
  };
  const emptyRecap: CatalogRecap = {
    year: 2026,
    totalCount: 1,
    placedCount: 1,
    ratedCount: 1,
    photoCount: 0,
    averageRatingHalf: 9,
    ratingHistogram: [0, 0, 0, 0, 0, 0, 0, 0, 1, 0],
    monthlyCounts: [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0],
    topEntries: [entry],
    topCountries: [{ name: 'KR', count: 1 }],
    topRegions: [{ name: entry.region, count: 1 }],
    firstDay: '2026-11-08',
    lastDay: '2026-11-08',
  };
  return {
    listCatalogs: () => Promise.resolve([catalog]),
    createCatalog: () => Promise.resolve(catalog),
    updateCatalog: () => Promise.resolve(catalog),
    deleteCatalog: () => Promise.resolve(),
    listEntries: () => Promise.resolve({ entries: [entry], nextCursor: null }),
    createEntry: () => Promise.resolve(entry),
    updateEntry: () => Promise.resolve(entry),
    deleteEntry: () => Promise.resolve(),
    putCover: () => Promise.resolve(entry),
    removeCover: () => Promise.resolve(entry),
    coverUrl: () => undefined,
    recap: () => Promise.resolve(emptyRecap),
    importPlaces: () =>
      Promise.resolve({
        catalog,
        catalogCreated: false,
        added: 0,
        placed: 0,
        existing: 1,
        skipped: 0,
        overLimit: 0,
        warnings: [],
        warningsLeftOut: 0,
      }),
  };
}

export function createStoryReaderApi(locale: StoryLocaleCode): ReaderApi {
  const feed: ReaderFeed = {
    id: 'feed-systems',
    workspaceId: STORY_TEAM_WS_ID,
    createdBy: STORY_READER_ID,
    title: bi(locale, 'Systems Engineering Notes', '시스템 엔지니어링 노트'),
    feedUrl: 'https://example.invalid/feed.xml',
    siteUrl: 'https://example.invalid',
    folder: bi(locale, 'Engineering', '엔지니어링'),
    lastFetchedAt: STORY_NOW - 2 * 3_600_000,
    lastError: '',
    unreadCount: 1,
    createdAt: STORY_NOW - 10 * DAY,
    updatedAt: STORY_NOW - 2 * 3_600_000,
  };
  const item: ReaderItem = {
    id: 'reader-item-1',
    workspaceId: STORY_TEAM_WS_ID,
    feedId: feed.id,
    savedBy: STORY_READER_ID,
    sourceKind: 'rss',
    url: 'https://example.invalid/posts/container-queries',
    canonicalUrl: 'https://example.invalid/posts/container-queries',
    title: bi(locale, 'Designing Calm Multi-Viewport Layouts', '차분한 다중 뷰포트 레이아웃 설계'),
    siteName: feed.title,
    author: 'FVOCI Research',
    excerpt: bi(
      locale,
      'Using container query breakpoints and touch-density rules without layout shift.',
      '레이아웃 흔들림 없이 컨테이너 쿼리 분기점과 터치 밀도 규칙 적용하기.',
    ),
    readingMinutes: 4,
    publishedAt: STORY_NOW - DAY,
    isRead: false,
    isStarred: true,
    isArchived: false,
    tags: ['layout', 'css'],
    highlightCount: 0,
    createdAt: STORY_NOW - DAY,
    updatedAt: STORY_NOW - DAY,
  };
  return {
    feeds: () =>
      Promise.resolve({
        feeds: [feed],
        counts: { inboxUnread: 1, inbox: 1, starred: 1, archived: 0, total: 1 },
        feedLimit: 50,
        itemLimit: 500,
      }),
    subscribe: () => Promise.resolve(feed),
    patchFeed: () => Promise.resolve(feed),
    deleteFeed: () => Promise.resolve(),
    refreshFeed: () => Promise.resolve({ feed, outcome: 'not_modified', added: 0 }),
    refreshAll: () => Promise.resolve({ refreshed: [], remaining: 0 }),
    clip: () =>
      Promise.resolve({
        item,
        contentMarkdown: `# ${item.title}\n\n${item.excerpt}`,
        highlights: [],
      }),
    items: () => Promise.resolve({ items: [item], nextCursor: null }),
    item: () =>
      Promise.resolve({
        item,
        contentMarkdown: `# ${item.title}\n\n${item.excerpt}`,
        highlights: [],
      }),
    patchItem: () => Promise.resolve(item),
    deleteItem: () => Promise.resolve(),
    highlight: () => Promise.reject(new Error('static story')),
    patchHighlight: () => Promise.reject(new Error('static story')),
    deleteHighlight: () => Promise.resolve(),
    makeCard: () => Promise.reject(new Error('static story')),
    importOpml: () =>
      Promise.resolve({
        added: 0,
        existing: 0,
        skipped: 0,
        overLimit: 0,
        warnings: [],
        warningsLeftOut: 0,
      }),
    importBookmarks: () =>
      Promise.resolve({
        added: 0,
        existing: 0,
        skipped: 0,
        overLimit: 0,
        warnings: [],
        warningsLeftOut: 0,
      }),
    snapshot: () => Promise.resolve({ items: [], missed: [] }),
  };
}

export function createStoryLibraryApi(locale: StoryLocaleCode): LibraryApi {
  const paper: LibraryItemView = {
    ownerId: STORY_READER_ID,
    libraryId: 'lib-story',
    itemKey: 'PAPER001',
    visibility: 'workspace',
    workspaceId: STORY_TEAM_WS_ID,
    isOwner: true,
    canOpenFile: false,
    title: bi(
      locale,
      'Local-First Collaborative Interfaces for Knowledge Work',
      '지식 작업을 위한 로컬 우선 협업 인터페이스',
    ),
    authors: [
      { family: 'Kim', given: 'Hana' },
      { family: 'Lee', given: 'Minjun' },
    ],
    year: 2026,
    doi: '10.1000/fvoci.2026.01',
    venue: 'FVOCI Technical Reports',
    citekey: 'kim2026localfirst',
    davNodeId: null,
    fileName: 'kim2026localfirst.pdf',
    pageCount: 12,
    pieceKind: 'page',
    ingestStatus: 'done',
    skipReason: null,
    backlinkCount: 1,
    createdAt: STORY_NOW - 14 * DAY,
    updatedAt: STORY_NOW - 2 * DAY,
  };
  return {
    listItems: () => Promise.resolve({ items: [paper], total: 1 }),
    getItemDetail: () => Promise.resolve({ item: paper, backlinks: [] }),
    batchUpdateVisibility: () => Promise.resolve({ updated: 0, rekeyed: [] }),
    searchPapers: () => Promise.resolve({ hits: [], queryCut: false, vectors: 'vectors_off' }),
    readPages: () =>
      Promise.resolve({
        davNodeId: '',
        item: paper,
        pages: [],
        totalPages: 12,
        truncated: false,
      }),
    downloadFile: () => Promise.resolve({ bytes: new Blob([]), name: 'kim2026localfirst.pdf' }),
    ingestIdentifier: () => Promise.resolve({ item: paper, pdfQueued: false }),
    importBibliography: () => Promise.resolve({ imported: 0, updated: 0, skipped: 0, items: [] }),
    listBacklinks: () => Promise.resolve({ backlinks: [] }),
    similarPapers: () => Promise.resolve({ hits: [], vectors: 'vectors_off' }),
    listCardCitations: () => Promise.resolve([]),
    createCardCitation: () => Promise.reject(new Error('static story')),
    deleteCardCitation: () => Promise.resolve(),
    resolveCitekeys: (_ws, keys) =>
      Promise.resolve({
        citations: keys.map((key) => ({ key, item: key === paper.citekey ? paper : null })),
      }),
    exportBibliography: () => Promise.resolve({ bytes: new Blob([]), name: 'library.bib' }),
    exportCited: () => Promise.resolve({ bytes: new Blob([]), name: 'cited.bib' }),
    exportOverleaf: () => Promise.resolve({ bytes: new Blob([]), name: 'overleaf.zip' }),
  };
}
