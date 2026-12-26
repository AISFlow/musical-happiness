/**
 * Deterministic offline stubs for pre-auth, public site, intake form, booking page,
 * and shared read-only link screens (`Screens/06 Account, Public & Admin`).
 */
import type { LegalLinks } from '$lib/logic/legal-links.ts';
import type { PublicForm, PublicForms } from '$lib/state/board-form-types.ts';
import type { OpenSlot, PublicBookingPage, PublicBookings } from '$lib/state/booking-types.ts';
import type { Backend, LoginOptions } from '$lib/state/backend.ts';
import type { SitePage, SiteReader, SiteShell } from '$lib/state/site-reader.ts';

import { STORY_NOW } from '../fixtures.ts';
import {
  bi,
  callout,
  codeBlock,
  doc,
  heading,
  paragraph,
  STORY_ORG_ID,
  STORY_TEAM_WS_ID,
  STORY_WIKI_PAGE_IDS,
  taskList,
  type StoryLocaleCode,
} from './ids.ts';
import { createStoryWorld } from './world.ts';

const HOUR = 3_600_000;
const DAY = 86_400_000;

export const STORY_SITE_SLUG = 'fvoci-handbook';
export const STORY_FORM_TOKEN = 'story-intake-token';
export const STORY_BOOKING_TOKEN = 'story-booking-token';

export function createStorySignInOptions(locale: StoryLocaleCode): LoginOptions {
  return {
    registrationOpen: true,
    passkeys: true,
    mailEnabled: true,
    signupValve: 'open',
    organization: {
      id: STORY_ORG_ID,
      name: bi(locale, 'FVOCI Product Team', 'FVOCI 제품 팀'),
      oidc: true,
    },
  };
}

export function createStoryLegalLinks(): LegalLinks {
  return {
    terms: '#story-terms',
    privacy: '#story-privacy',
  };
}

function storySitePages(locale: StoryLocaleCode): {
  readonly overview: SitePage;
  readonly byId: Record<string, SitePage>;
} {
  const overview: SitePage = {
    id: STORY_WIKI_PAGE_IDS.overview,
    title: bi(locale, 'Welcome to FVOCI Handbook', 'FVOCI 핸드북 안내'),
    icon: '🏛️',
    body: doc(
      heading(2, bi(locale, 'Workspace Philosophy', '워크스페이스 설계 원칙')),
      paragraph(
        bi(
          locale,
          'FVOCI keeps boards, wikis, courses, journals, and trips calm, keyboard-first, and predictable across every screen width.',
          'FVOCI는 보드, 위키, 학습, 저널, 여행을 모든 화면 크기에서 차분하고 키보드 친화적으로 유지합니다.',
        ),
      ),
      callout(
        'tip',
        paragraph(
          bi(
            locale,
            'Public sites adapt cleanly from 3 columns on 1440px+ down to a collapsible contents drawer on 390px phones.',
            '공개 사이트는 1440px 이상의 3열 레이아웃에서 390px 모바일 목차 서랍까지 자연스럽게 전환됩니다.',
          ),
        ),
      ),
      heading(2, bi(locale, 'Viewport Breakpoints', '뷰포트 분기점')),
      codeBlock(
        'css',
        '/* Compact: <600px | Medium: 600px..839px | Expanded: 840px+ | Wide: 1440px+ */',
      ),
      heading(3, bi(locale, 'Release Checklist', '출시 점검 목록')),
      taskList([
        {
          label: bi(locale, 'Verify zero network fetches in Storybook', '스토리북 무네트워크 확인'),
          checked: true,
        },
        {
          label: bi(locale, 'Audit ko/en and compact/comfortable density', '한·영 및 밀도 검수'),
          checked: true,
        },
      ]),
    ),
  };
  return {
    overview,
    byId: {
      [STORY_WIKI_PAGE_IDS.overview]: overview,
      [STORY_WIKI_PAGE_IDS.architecture]: {
        id: STORY_WIKI_PAGE_IDS.architecture,
        title: bi(locale, 'Client Architecture', '클라이언트 아키텍처'),
        icon: '🧱',
        body: doc(
          heading(2, bi(locale, 'Deterministic State', '결정적 상태 관리')),
          paragraph(
            bi(
              locale,
              'All workspace views share one typed state model and cleanroom Svelte 5 runes.',
              '모든 워크스페이스 뷰는 하나의 타입 상태 모델과 Svelte 5 룬을 공유합니다.',
            ),
          ),
        ),
      },
      [STORY_WIKI_PAGE_IDS.releaseRunbook]: {
        id: STORY_WIKI_PAGE_IDS.releaseRunbook,
        title: bi(locale, 'Release Runbook', '출시 런북'),
        icon: '📋',
        body: doc(
          heading(2, bi(locale, 'Verification Gates', '검증 단계')),
          paragraph(
            bi(
              locale,
              'Run type checks, Playwright Storybook sweeps, and bundle confidentiality verification before deploy.',
              '배포 전 타입 검사, 스토리북 스위프, 번들 기밀성 검증을 모두 통과해야 합니다.',
            ),
          ),
        ),
      },
    },
  };
}

export function createStorySiteReader(locale: StoryLocaleCode): SiteReader {
  const pages = storySitePages(locale);
  const shell: SiteShell = {
    slug: STORY_SITE_SLUG,
    siteTitle: bi(locale, 'FVOCI Public Handbook', 'FVOCI 공개 핸드북'),
    siteDescription: bi(
      locale,
      'Public documentation for FVOCI workspace workflows and responsive design tokens.',
      'FVOCI 워크스페이스 사용법과 반응형 디자인 토큰 공개 문서.',
    ),
    icon: '📖',
    containerKind: 'wiki',
    allowSearch: true,
    allowTemplateClone: true,
    allowIndexing: false,
    pages: [
      {
        id: STORY_WIKI_PAGE_IDS.overview,
        parentId: '',
        order: 'a0',
        title: bi(locale, 'Welcome to FVOCI Handbook', 'FVOCI 핸드북 안내'),
        icon: '🏛️',
      },
      {
        id: STORY_WIKI_PAGE_IDS.architecture,
        parentId: STORY_WIKI_PAGE_IDS.overview,
        order: 'a1',
        title: bi(locale, 'Client Architecture', '클라이언트 아키텍처'),
        icon: '🧱',
      },
      {
        id: STORY_WIKI_PAGE_IDS.releaseRunbook,
        parentId: '',
        order: 'a2',
        title: bi(locale, 'Release Runbook', '출시 런북'),
        icon: '📋',
      },
    ],
    cards: [],
    cardsComplete: true,
  };

  return {
    shell: () => Promise.resolve(shell),
    page: (_slug, pageId) => Promise.resolve(pages.byId[pageId] ?? pages.overview),
    search: () =>
      Promise.resolve([
        {
          id: STORY_WIKI_PAGE_IDS.overview,
          title: pages.overview.title,
          snippet: bi(
            locale,
            'Public sites adapt cleanly across all 6 FVOCI viewports.',
            '공개 사이트는 6개 FVOCI 뷰포트 전반에서 자연스럽게 적응합니다.',
          ),
        },
      ]),
    fileUrl: () => '',
    targets: () =>
      Promise.resolve([
        {
          id: STORY_TEAM_WS_ID,
          name: bi(locale, 'FVOCI Product Team', 'FVOCI 제품 팀'),
          kind: 'shared',
        },
      ]),
    clone: () => Promise.resolve(STORY_WIKI_PAGE_IDS.overview),
  };
}

export function createStoryPublicForms(locale: StoryLocaleCode): PublicForms {
  const form: PublicForm = {
    title: bi(locale, 'FVOCI Feature Request Form', 'FVOCI 기능 제안 신청 폼'),
    description: bi(
      locale,
      'Share workflow ideas or responsive layout feedback directly with the FVOCI product team.',
      '워크플로우 아이디어나 반응형 레이아웃 피드백을 FVOCI 제품 팀에 바로 전달해 주세요.',
    ),
    titleFieldLabel: bi(locale, 'Summary', '요청 요약'),
    submitLabel: bi(locale, 'Submit request', '요청 보내기'),
    thankYouMessage: bi(
      locale,
      'Thank you! Your synthetic submission was received.',
      '감사합니다. 요청이 정상적으로 접수되었습니다.',
    ),
    consentRequired: true,
    consentText: bi(
      locale,
      'I agree that this form submission may be stored for product triage.',
      '제품 개선 검토를 위해 입력한 내용이 저장되는 데 동의합니다.',
    ),
    consentDigest: 'sha256:story-consent-digest',
    showBadge: true,
    badgeUrl: 'https://fvoci.dev',
    fields: [
      {
        propertyId: 'priority',
        label: bi(locale, 'Urgency', '긴급도'),
        helpText: bi(
          locale,
          'Pick the expected urgency for your team.',
          '팀 기준 예상 긴급도를 선택하세요.',
        ),
        required: true,
        type: 'select',
        options: [
          { id: 'p0', label: 'P0', color: 'red' },
          { id: 'p1', label: 'P1', color: 'orange' },
          { id: 'p2', label: 'P2', color: 'yellow' },
        ],
      },
      {
        propertyId: 'tags',
        label: bi(locale, 'Affected areas', '관련 영역'),
        helpText: '',
        required: false,
        type: 'multiSelect',
        options: [
          { id: 'ui', label: 'UI', color: 'blue' },
          { id: 'mobile', label: bi(locale, 'Mobile', '모바일'), color: 'purple' },
          { id: 'a11y', label: bi(locale, 'Accessibility', '접근성'), color: 'green' },
        ],
      },
      {
        propertyId: 'location',
        label: bi(locale, 'Team or workspace', '팀 또는 워크스페이스'),
        helpText: bi(
          locale,
          'Optional context for follow-up.',
          '추가 확인이 필요할 때 참고합니다.',
        ),
        required: false,
        type: 'text',
        options: [],
      },
    ],
  };

  return {
    read: () => Promise.resolve(form),
    submit: () => Promise.resolve({ thankYouMessage: form.thankYouMessage }),
  };
}

export function createStoryPublicBookings(locale: StoryLocaleCode): PublicBookings {
  const slots: OpenSlot[] = [
    { start: STORY_NOW + DAY + HOUR, end: STORY_NOW + DAY + 1.5 * HOUR },
    { start: STORY_NOW + DAY + 2 * HOUR, end: STORY_NOW + DAY + 2.5 * HOUR },
    { start: STORY_NOW + 2 * DAY + HOUR, end: STORY_NOW + 2 * DAY + 1.5 * HOUR },
    { start: STORY_NOW + 2 * DAY + 3 * HOUR, end: STORY_NOW + 2 * DAY + 3.5 * HOUR },
    { start: STORY_NOW + 4 * DAY + HOUR, end: STORY_NOW + 4 * DAY + 1.5 * HOUR },
    { start: STORY_NOW + 4 * DAY + 2 * HOUR, end: STORY_NOW + 4 * DAY + 2.5 * HOUR },
  ];
  const page: PublicBookingPage = {
    title: bi(locale, 'FVOCI Design Office Hours', 'FVOCI 디자인 오피스 아워'),
    description: bi(
      locale,
      'Book a 30-minute walkthrough for FVOCI boards, wikis, and responsive workflows.',
      'FVOCI 보드, 위키 및 반응형 워크플로우를 함께 살펴보는 30분 오피스 아워를 예약하세요.',
    ),
    timeZone: 'Asia/Seoul',
    slotMinutes: 30,
    slots,
  };

  return {
    read: () => Promise.resolve(page),
    claim: (_token, claim) =>
      Promise.resolve({
        id: 'story-booking',
        slotStart: claim.slotStart,
        slotEnd: claim.slotStart + 30 * 60_000,
        timeZone: page.timeZone,
      }),
  };
}

export function createStorySharedLoader(locale: StoryLocaleCode) {
  return async (
    containerId: string,
  ): Promise<{ backend: Backend; place: string; hangul: () => Promise<boolean> }> => {
    const bundle = createStoryWorld({ locale });
    await bundle.seedAsync();
    const base = bundle.backend;

    const sharedBackend: Backend = Object.assign(base, {
      sharedTrip: async (signal?: AbortSignal) => {
        const tripsApi = await base.trips();
        return tripsApi.snapshot(STORY_TEAM_WS_ID, containerId, signal);
      },
      sharedJournal: async () => {
        const journalsApi = await base.journals();
        return {
          listEntries: (query?: Parameters<typeof journalsApi.listEntries>[1]) =>
            journalsApi.listEntries(containerId, query),
          getEntry: (entryId: string) => journalsApi.getEntry(containerId, entryId),
          listTags: () => journalsApi.listTags(containerId),
        };
      },
    });

    return {
      backend: sharedBackend,
      place: STORY_TEAM_WS_ID,
      hangul: () => Promise.resolve(true),
    };
  };
}
