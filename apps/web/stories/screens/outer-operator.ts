/**
 * Clean synthetic `OperatorAdminApi` for Storybook's `/admin` screen.
 * Intentionally does NOT import `MemoryOperatorAdmin` so zero confidential
 * module code or strings ever enter the public Storybook bundle.
 */
import type {
  OperatorAdminApi,
  OperatorOverview,
  OperatorPolicies,
} from '$lib/state/compliance-types.ts';

import { STORY_NOW } from '../fixtures.ts';
import {
  bi,
  STORY_MEMBER_MINJUN_ID,
  STORY_ORG_ID,
  STORY_READER_ID,
  type StoryLocaleCode,
} from './ids.ts';

const HOUR = 3_600_000;
const DAY = 86_400_000;

function storyOperatorOverview(): OperatorOverview {
  return {
    activeUserCount: 148,
    suspendedUserCount: 2,
    pendingDeletionUserCount: 1,
    sharedOrganizationCount: 19,
    uninspectedAuditCount: 4,
    lastAuditInspectedAt: STORY_NOW - 12 * DAY,
    termsVersion: '2026-10-01',
    privacyVersion: '2026-10-01',
    policyUpdatedAt: STORY_NOW - 43 * DAY,
    signupValve: 'waitlist',
    waitlistCount: 27,
  };
}

function storyOperatorRegisters(locale: StoryLocaleCode) {
  return {
    audit: [
      {
        id: 'op-audit-1',
        actorUserId: STORY_READER_ID,
        actorChannel: 'web_admin' as const,
        clientIp: '198.51.100.24',
        userAgent: 'FVOCI-Storybook/1.0',
        action: 'update_policies',
        reason: bi(locale, 'Quarterly terms update', '분기 약관 개정'),
        outcome: 'succeeded' as const,
        detail: { termsVersion: '2026-10-01' },
        createdAt: STORY_NOW - 2 * DAY,
      },
      {
        id: 'op-audit-2',
        actorUserId: STORY_READER_ID,
        actorChannel: 'web_admin' as const,
        clientIp: '198.51.100.24',
        userAgent: 'FVOCI-Storybook/1.0',
        action: 'search_users',
        subjectUserId: STORY_MEMBER_MINJUN_ID,
        reason: bi(locale, 'Data subject disclosure check', '정보주체 열람 요청 확인'),
        outcome: 'succeeded' as const,
        detail: {},
        createdAt: STORY_NOW - 6 * HOUR,
      },
    ],
    privileges: [
      {
        id: 'op-priv-1',
        actorUserId: STORY_READER_ID,
        actorChannel: 'bootstrap' as const,
        targetUserId: STORY_READER_ID,
        granted: true,
        reason: bi(locale, 'Initial operator setup', '초기 운영 관리자 구성'),
        clientIp: '198.51.100.1',
        createdAt: STORY_NOW - 180 * DAY,
      },
    ],
    destructions: [
      {
        id: 'op-dest-1',
        subjectRef: 'hmac-sha256:9f2a4c7e1b',
        kind: 'expired_signup_purged' as const,
        actorChannel: 'housekeeping' as const,
        reason: bi(locale, 'Unverified signup expired after 7 days', '미인증 가입 7일 경과 파기'),
        destroyedItems: { registrations: 3 },
        createdAt: STORY_NOW - 3 * DAY,
      },
    ],
    waitlist: [
      {
        id: 'waitlist-1',
        email: 'seojun@example.test',
        note: bi(locale, 'Design systems research lab', '디자인 시스템 연구실'),
        language: locale,
        pipaConsentedAt: STORY_NOW - 2 * DAY,
        createdAt: STORY_NOW - 2 * DAY,
      },
      {
        id: 'waitlist-2',
        email: 'yuna@example.test',
        note: bi(locale, 'Product operations team', '프로덕트 운영 팀'),
        language: locale,
        pipaConsentedAt: STORY_NOW - DAY,
        createdAt: STORY_NOW - DAY,
      },
    ],
    feedback: [
      {
        id: 'fb-1',
        userId: STORY_MEMBER_MINJUN_ID,
        category: 'usability' as const,
        summary: bi(
          locale,
          'Compact table sticky footer is crisp',
          '표 하단 고정 요약이 깔끔합니다',
        ),
        message: bi(
          locale,
          'Column counts stay readable even on 768px tablet screens.',
          '768px 태블릿 화면에서도 열 합계가 잘 보입니다.',
        ),
        contactEmail: 'minjun@example.test',
        createdAt: STORY_NOW - 5 * HOUR,
      },
    ],
  };
}

function storyOperatorUsers(locale: StoryLocaleCode) {
  return [
    {
      id: STORY_READER_ID,
      username: 'hana',
      email: 'hana@example.test',
      displayName: bi(locale, 'Hana Kim', '김하나'),
      isAdmin: true,
      emailVerifiedAt: STORY_NOW - 180 * DAY,
      createdAt: STORY_NOW - 180 * DAY,
      termsVersion: '2026-10-01',
      privacyVersion: '2026-10-01',
      sharedOrganizations: [
        {
          orgId: STORY_ORG_ID,
          name: bi(locale, 'FVOCI Product Team', 'FVOCI 제품 팀'),
          role: 'admin' as const,
        },
      ],
    },
    {
      id: STORY_MEMBER_MINJUN_ID,
      username: 'minjun',
      email: 'minjun@example.test',
      displayName: bi(locale, 'Minjun Lee', '이민준'),
      isAdmin: false,
      emailVerifiedAt: STORY_NOW - 150 * DAY,
      createdAt: STORY_NOW - 150 * DAY,
      termsVersion: '2026-10-01',
      privacyVersion: '2026-10-01',
      sharedOrganizations: [
        {
          orgId: STORY_ORG_ID,
          name: bi(locale, 'FVOCI Product Team', 'FVOCI 제품 팀'),
          role: 'member' as const,
        },
      ],
    },
  ];
}

export function createStoryOperatorAdminApi(locale: StoryLocaleCode): OperatorAdminApi {
  let overview = storyOperatorOverview();
  const registers = storyOperatorRegisters(locale);
  const users = storyOperatorUsers(locale);
  const unavailable = (): Promise<never> => Promise.reject(new Error('unavailable'));

  return {
    overview: () => Promise.resolve({ ...overview }),
    updatePolicies: (request) => {
      const updated: OperatorPolicies = {
        termsVersion: request.termsVersion,
        privacyVersion: request.privacyVersion,
        policyUpdatedAt: STORY_NOW,
        signupValve: overview.signupValve,
        waitlistCount: overview.waitlistCount,
      };
      overview = { ...overview, ...updated };
      return Promise.resolve(updated);
    },
    searchUsers: () => Promise.resolve({ users }),
    personalDataPackage: unavailable,
    setSuspension: (userId, suspended, reason) =>
      Promise.resolve({
        userId,
        processingSuspendedAt: suspended ? STORY_NOW : null,
        processingSuspendedReason: suspended ? reason : null,
      }),
    verifyEmail: () => Promise.resolve(),
    eraseUser: () => Promise.resolve(),
    releaseOrgSso: () => Promise.resolve(),
    listAudit: () => Promise.resolve({ entries: registers.audit }),
    inspectAudit: () => Promise.resolve({ inspectedCount: 4, inspectedAt: STORY_NOW }),
    listPrivileges: () => Promise.resolve({ entries: registers.privileges }),
    listDestructions: () => Promise.resolve({ entries: registers.destructions }),
    listMailSuppressions: () => Promise.resolve({ entries: [] }),
    lookupMailSuppression: (address) =>
      Promise.resolve({
        addressRef: `hmac-sha256:${address.length}`,
        suppression: null,
        softBounces: 0,
      }),
    suppressMailAddress: unavailable,
    liftMailSuppression: unavailable,
    orgEntitlements: unavailable,
    grantOrgEntitlements: unavailable,
    orgSecretModules: unavailable,
    setOrgSecretModules: unavailable,
    productStats: (days = 30) =>
      Promise.resolve({
        days,
        suppressionThreshold: 5,
        rows: [
          { day: '2026-11-12', metric: 'orgs_by_tier', bucket: 'free', count: 11 },
          { day: '2026-11-12', metric: 'orgs_by_tier', bucket: 'team', count: 8 },
        ],
      }),
    updateSignupValve: (valve) => {
      overview = { ...overview, signupValve: valve };
      return Promise.resolve({ valve, updatedAt: STORY_NOW });
    },
    listWaitlist: () =>
      Promise.resolve({ entries: registers.waitlist, total: registers.waitlist.length }),
    eraseWaitlistEntry: () => Promise.resolve(),
    listFeedback: () => Promise.resolve({ entries: registers.feedback }),
    deleteFeedbackEntry: () => Promise.resolve(),
    listPendingOrgDeletions: () => Promise.resolve({ entries: [], nextCursor: null }),
    purgeOrganization: () => Promise.resolve(),
  };
}
