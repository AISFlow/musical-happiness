import { cleanup, render, screen } from '@testing-library/svelte';
import { afterEach, expect, it } from 'vitest';
import AuditList from '$lib/components/audit/AuditList.svelte';
import { getLocale, setLocale } from '$lib/i18n/paraglide/runtime.js';
import type { AuditRecord } from '$lib/logic/audit.ts';

afterEach(async () => {
  cleanup();
  await setLocale('en', { reload: false });
});

it('distinguishes a server operator from a person whose account is gone', () => {
  const base = {
    action: 'sso_released',
    targetId: 'org',
    targetName: null,
    subject: null,
    createdAt: 1,
    changes: [],
    issuer: null,
    tokenPrefix: null,
    identity: null,
  } as const;
  const records: AuditRecord[] = [
    { ...base, id: 'operator', changes: [], actor: { kind: 'server_operator' } },
    {
      ...base,
      id: 'person',
      changes: [],
      actor: { kind: 'person', id: 'former', username: '', displayName: '' },
    },
  ];
  render(AuditList, { records, locale: 'en' });
  expect(screen.getByTestId('audit-list')).toHaveTextContent(
    "Server operator released the organization's single sign-on requirement",
  );
  expect(screen.getByTestId('audit-list')).toHaveTextContent(
    "Deleted user released the organization's single sign-on requirement",
  );
});

it('says what became of the previous provider, and whose identity was connected', () => {
  const person = { kind: 'person', id: 'ada', username: 'ada', displayName: '' } as const;
  const base = {
    targetId: 'org',
    targetName: null,
    subject: null,
    createdAt: 1,
    tokenPrefix: null,
    identity: null,
  } as const;
  const issuer = 'https://before.example.test';
  const records: AuditRecord[] = [
    {
      ...base,
      id: 'kept',
      action: 'oidc_former_provider_kept',
      actor: person,
      changes: [],
      issuer,
    },
    {
      ...base,
      id: 'ended',
      action: 'oidc_former_provider_ended',
      actor: person,
      changes: [],
      issuer,
    },
    {
      ...base,
      id: 'lapsed',
      action: 'oidc_former_provider_lapsed',
      actor: { kind: 'server' },
      changes: [],
      issuer,
    },
    {
      ...base,
      id: 'bound',
      action: 'oidc_identity_bound',
      actor: person,
      changes: [],
      issuer,
      identity: 'ada@after.example.test',
    },
    {
      ...base,
      id: 'carried',
      action: 'oidc_identity_carried_over',
      actor: person,
      changes: [],
      issuer,
      identity: 'subject-of-ada',
    },
  ];
  render(AuditList, { records, locale: 'en' });
  const list = screen.getByTestId('audit-list');
  expect(list).toHaveTextContent(
    `@ada moved the sign-in provider; the previous one (${issuer}) is kept for linking`,
  );
  expect(list).toHaveTextContent(
    `@ada ended the linking period of the previous provider (${issuer}) early`,
  );
  expect(list).toHaveTextContent(`The linking period of the previous provider (${issuer}) ran out`);
  expect(list).toHaveTextContent(
    `@ada connected their identity at the new provider (${issuer}) to their account and put its settings in use`,
  );
  expect(list).toHaveTextContent(
    `@ada confirmed their previous sign-in and connected their identity at the new provider (${issuer}) to their account`,
  );
  const identities = screen.getAllByTestId('audit-identity').map((line) => line.textContent);
  expect(identities).toEqual([
    'Identity connected: ada@after.example.test (as the new provider gave it, unchecked)',
    'Identity connected: subject-of-ada (as the new provider gave it, unchecked)',
  ]);
});

it('tells no identity under a record that names none', () => {
  const records: AuditRecord[] = [
    {
      id: 'joined',
      action: 'org_admin_joined',
      actor: { kind: 'person', id: 'ada', username: 'ada', displayName: '' },
      subject: null,
      targetId: 'org',
      targetName: null,
      createdAt: 1,
      changes: [],
      issuer: null,
      tokenPrefix: null,
      identity: null,
    },
  ];
  render(AuditList, { records, locale: 'en' });
  expect(screen.queryByTestId('audit-identity')).toBeNull();
});

it('renders typed setting changes and token prefix directly in en and ko', async () => {
  const actor = { kind: 'person', id: 'ada', username: 'ada', displayName: '' } as const;
  const subject = { id: 'bob', username: 'bob', displayName: 'Bob' } as const;
  const records: AuditRecord[] = [
    {
      id: 'ai',
      action: 'org_ai_updated',
      targetId: 'org',
      targetName: null,
      subject: null,
      createdAt: 1,
      changes: ['enabled', 'provider', 'key_set'],
      issuer: null,
      tokenPrefix: null,
      identity: null,
      actor,
    },
    {
      id: 'embeddings',
      action: 'org_embeddings_updated',
      targetId: 'org',
      targetName: null,
      subject: null,
      createdAt: 2,
      changes: ['provider', 'private_only', 'key_set'],
      issuer: null,
      tokenPrefix: null,
      identity: null,
      actor,
    },
    {
      id: 'geo',
      action: 'org_geo_updated',
      targetId: 'org',
      targetName: null,
      subject: null,
      createdAt: 3,
      changes: ['deleted'],
      issuer: null,
      tokenPrefix: null,
      identity: null,
      actor,
    },
    {
      id: 'token',
      action: 'api_token_revoked',
      targetId: 'org',
      targetName: null,
      subject,
      createdAt: 4,
      changes: [],
      issuer: null,
      tokenPrefix: 'fvoci_ab12',
      identity: null,
      actor,
    },
  ];

  const previous = getLocale();
  await setLocale('en', { reload: false });
  render(AuditList, { records, locale: 'en' });
  const enList = screen.getByTestId('audit-list');
  expect(enList).toHaveTextContent(
    '@ada changed the AI assistant: on or off, the provider, a key stored',
  );
  expect(enList).toHaveTextContent(
    "@ada changed the embeddings of the search: the provider, the platform's service allowed or refused, a key stored",
  );
  expect(enList).toHaveTextContent('@ada changed the map service: its settings removed');
  expect(enList).toHaveTextContent(
    "@ada took Bob (@bob)'s API token fvoci_ab12… out of the organization",
  );

  cleanup();
  await setLocale('ko', { reload: false });
  render(AuditList, { records, locale: 'ko' });
  const koList = screen.getByTestId('audit-list');
  expect(koList).toHaveTextContent('@ada 님이 AI 도우미를 바꿨습니다: 켜기·끄기, 제공자, 키 저장');
  expect(koList).toHaveTextContent(
    '@ada 님이 검색의 임베딩을 바꿨습니다: 공급자, 플랫폼 서비스 허용·거부, 키 저장',
  );
  expect(koList).toHaveTextContent('@ada 님이 지도 서비스를 바꿨습니다: 설정 삭제');
  expect(koList).toHaveTextContent(
    '@ada 님이 Bob (@bob) 님의 API 토큰 fvoci_ab12…을 조직에서 뺐습니다',
  );

  // Unknown future setting change codes from a newer server are omitted instead of throwing.
  cleanup();
  await setLocale('en', { reload: false });
  render(AuditList, {
    records: [
      {
        id: 'future-code',
        action: 'org_ai_updated',
        targetId: 'org',
        targetName: null,
        subject: null,
        createdAt: 5,
        changes: [
          'enabled',
          'future_setting' as AuditRecord['changes'][number],
          'constructor' as AuditRecord['changes'][number],
          'key_set',
        ],
        issuer: null,
        tokenPrefix: null,
        identity: null,
        actor,
      },
    ],
    locale: 'en',
  });
  expect(screen.getByTestId('audit-list')).toHaveTextContent(
    '@ada changed the AI assistant: on or off, a key stored',
  );
  await setLocale(previous, { reload: false });
});
