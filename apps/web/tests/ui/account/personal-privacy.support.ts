/** An account, and what its archive holds, for the tests of the personal privacy controls. */
import { render } from '@testing-library/svelte';
import type { ComponentProps } from 'svelte';

import PersonalPrivacySection from '$lib/features/account/PersonalPrivacySection.svelte';
import { emptyName } from '$lib/logic/person-names.ts';
import type { PersonalDataPackage, User } from '$lib/state/backend.ts';

export const SAMPLE_ME: User = {
  id: '01930000-0000-7000-8000-000000000010',
  username: 'hana',
  email: 'hana@example.test',
  displayName: '김하나',
  isAdmin: false,
  createdAt: Date.UTC(2026, 0, 15, 3, 0, 0),
  updatedAt: Date.UTC(2026, 3, 1, 0, 0, 0),
  termsVersion: '2026-01-01',
  termsAcceptedAt: Date.UTC(2026, 0, 15, 3, 0, 0),
  privacyVersion: '2026-01-01',
  privacyAcceptedAt: Date.UTC(2026, 0, 15, 3, 0, 0),
};

export const SAMPLE_PACKAGE: PersonalDataPackage = {
  exportedAt: Date.UTC(2026, 3, 2, 1, 0, 0),
  account: {
    ...emptyName(),
    id: SAMPLE_ME.id,
    username: SAMPLE_ME.username,
    email: SAMPLE_ME.email,
    displayName: SAMPLE_ME.displayName,
    isAdmin: false,
    createdAt: Date.UTC(2026, 0, 15, 3, 0, 0),
    updatedAt: Date.UTC(2026, 3, 1, 0, 0, 0),
    termsVersion: '2026-01-01',
    privacyVersion: '2026-01-01',
  },
  identities: [],
  sessions: [],
  apiTokens: [],
  consents: [],
  organizations: [],
  workspaces: [],
  collectionNotice: {
    sources: [{ kind: 'direct', firstAt: Date.UTC(2026, 0, 15) }],
    suspensionRight: { law: 'pipa_article_37', privacyUrl: null, suspendedAt: null },
  },
};

/** Renders the section in English for the account, with what else it is given. */
export const renderSection = (props: Partial<ComponentProps<typeof PersonalPrivacySection>> = {}) =>
  render(PersonalPrivacySection, {
    props: {
      me: SAMPLE_ME,
      locale: 'en',
      timeZone: 'UTC',
      readCollectionNotice: () => Promise.resolve(SAMPLE_PACKAGE.collectionNotice),
      ...props,
    },
  });
