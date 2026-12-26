/**
 * The pages of the server's terms on the sign-in page and on the page of an
 * invitation: linked where the server names them, each in a tab of its own
 * that is told nothing of the page; and agreed to by a registration, which is
 * not sent without the box checked that says its person is 14 or older and
 * agrees: the box then says why, and has the focus. The pages are read again
 * as a registration is sent, and a password changed meanwhile is held to its
 * confirmation once more. A server that names none asks for nothing, and its
 * forms are as they were.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { setLocale } from '$lib/i18n/paraglide/runtime.js';
import InvitePage from '$lib/features/account/InvitePage.svelte';
import SignInPage from '$lib/features/account/SignInPage.svelte';
import {
  POLICY_WAIT_MS,
  TermsAgreement,
  type ConsentPolicy,
} from '$lib/features/account/terms-agreement.svelte.ts';
import { legalPolicyOf, type LegalLinks, type PolicyReading } from '$lib/logic/legal-links.ts';
import { BackendError, type NewAccount, type Registration } from '$lib/state/backend.ts';

import { signInWays } from '../../../src/app/sign-in-organizations.ts';
import { serverBackend } from '../../state/support.ts';

afterEach(() => {
  cleanup();
  void setLocale('en', { reload: false });
});

/** What an operator changes while the form is open: each asks for the box to be checked anew. */
const CHANGES: [string, ConsentPolicy, ConsentPolicy][] = [
  [
    'a new version of the terms',
    { terms: '/terms', privacy: '/privacy', termsVersion: 'v1', privacyVersion: 'v1' },
    { terms: '/terms', privacy: '/privacy', termsVersion: 'v2', privacyVersion: 'v1' },
  ],
  [
    'a new version of the privacy policy',
    { terms: '/terms', privacy: '/privacy', termsVersion: 'v1', privacyVersion: 'v1' },
    { terms: '/terms', privacy: '/privacy', termsVersion: 'v1', privacyVersion: 'v2' },
  ],
  [
    'another page of the terms',
    { terms: '/terms', privacy: '/privacy' },
    { terms: '/terms-of-2027', privacy: '/privacy' },
  ],
  [
    'another page of the privacy policy',
    { terms: '/terms', privacy: '/privacy' },
    { terms: '/terms', privacy: '/privacy-of-2027' },
  ],
];

const BOTH: LegalLinks = { terms: 'https://fvoci.example/terms', privacy: '/privacy' };
const AGREE = 'I am 14 or older, and I agree to the Terms of Service and the Privacy Policy.';
const REQUIRED = 'To create an account, confirm that you are 14 or older and that you agree.';

async function fill(label: RegExp, value: string): Promise<void> {
  await fireEvent.input(screen.getByLabelText(label), { target: { value } });
}

/** The sign-in page, its registration form shown and filled in. */
async function registering(legalOf?: (reading?: PolicyReading) => Promise<ConsentPolicy>) {
  const onRegister = vi.fn((_registration: Registration) => Promise.resolve('made' as const));
  const onSignIn = vi.fn(() => Promise.resolve());
  render(SignInPage, {
    props: {
      onSignIn,
      onRegister,
      optionsOf: () => Promise.resolve({ registrationOpen: true }),
      ...(legalOf ? { legalOf } : {}),
    },
  });
  await fireEvent.click(await screen.findByRole('button', { name: 'New here? Create an account' }));
  await fill(/email/i, 'grace@example.test');
  await fill(/^password$/i, 'a long password');
  await fill(/^confirm password$/i, 'a long password');
  return { onRegister, onSignIn };
}

describe('the pages of the terms on the sign-in page', () => {
  it('a server that names none shows no link and no box, and an account is made as before', async () => {
    for (const legalOf of [undefined, () => Promise.resolve({})]) {
      const { onRegister } = await registering(legalOf);
      expect(screen.queryByTestId('terms-consent')).toBeNull();
      expect(screen.queryByTestId('legal-links')).toBeNull();
      await fireEvent.submit(screen.getByTestId('register-form'));
      await waitFor(() => {
        expect(onRegister).toHaveBeenCalledExactlyOnceWith({
          displayName: '',
          email: 'grace@example.test',
          password: 'a long password',
        });
      });
      cleanup();
    }
  });

  it('links each page in a tab of its own, which is told nothing of the page, in either form', async () => {
    render(SignInPage, {
      props: {
        onSignIn: vi.fn(() => Promise.resolve()),
        onRegister: vi.fn(() => Promise.resolve('made' as const)),
        optionsOf: () => Promise.resolve({ registrationOpen: true }),
        legalOf: () => Promise.resolve(BOTH),
      },
    });
    const nav = await screen.findByRole('navigation', { name: 'Terms and policies' });
    const terms = screen.getByRole('link', { name: /Terms of Service/ });
    const privacy = screen.getByRole('link', { name: /Privacy Policy/ });
    expect(nav).toContainElement(terms);
    for (const [link, href] of [
      [terms, BOTH.terms],
      [privacy, BOTH.privacy],
    ] as const) {
      expect(link).toHaveAttribute('href', href);
      expect(link).toHaveAttribute('target', '_blank');
      expect(link).toHaveAttribute('rel', 'noopener noreferrer');
      expect(link).toHaveTextContent('(opens in a new tab)');
    }
    // Signing in agrees to nothing.
    expect(screen.queryByTestId('terms-consent')).toBeNull();
    await fireEvent.click(screen.getByRole('button', { name: 'New here? Create an account' }));
    expect(screen.getByRole('link', { name: /Terms of Service/ })).toBeInTheDocument();
  });

  it('sends no registration without the box checked: says why beside it, and moves the focus there', async () => {
    const { onRegister, onSignIn } = await registering(() => Promise.resolve(BOTH));
    const box = await screen.findByRole('checkbox', { name: AGREE });
    // Required to a screen reader, without the browser's own bubble.
    expect(box).toHaveAttribute('aria-required', 'true');
    expect(box).not.toHaveAttribute('required');
    await fireEvent.submit(screen.getByTestId('register-form'));
    const said = await screen.findByTestId('problem-consent');
    expect(said).toHaveTextContent(REQUIRED);
    expect(said).toHaveAttribute('role', 'alert');
    await waitFor(() => {
      expect(box).toHaveFocus();
    });
    expect(box).toHaveAttribute('aria-invalid', 'true');
    expect(box).toHaveAttribute('aria-describedby', said.id);
    expect(onRegister).not.toHaveBeenCalled();

    await fireEvent.click(box);
    expect(screen.queryByTestId('problem-consent')).toBeNull();
    expect(box).not.toHaveAttribute('aria-invalid');
    await fireEvent.submit(screen.getByTestId('register-form'));
    await waitFor(() => {
      expect(onSignIn).toHaveBeenCalledOnce();
    });
    expect(onRegister).toHaveBeenCalledExactlyOnceWith({
      displayName: '',
      email: 'grace@example.test',
      password: 'a long password',
      acceptedTerms: true,
      acceptedPrivacy: true,
      confirmedAge: true,
      acceptedTermsVersion: '',
      acceptedPrivacyVersion: '',
    });
  });

  it('sends only the configured policy flags alongside confirmedAge on partial or versioned policies', async () => {
    const termsOnly = await registering(() => Promise.resolve({ terms: '/terms' }));
    await fireEvent.click(
      await screen.findByRole('checkbox', {
        name: 'I am 14 or older, and I agree to the Terms of Service.',
      }),
    );
    await fireEvent.submit(screen.getByTestId('register-form'));
    await waitFor(() => {
      expect(termsOnly.onRegister).toHaveBeenCalledExactlyOnceWith({
        displayName: '',
        email: 'grace@example.test',
        password: 'a long password',
        acceptedTerms: true,
        acceptedPrivacy: false,
        confirmedAge: true,
        acceptedTermsVersion: '',
      });
    });
    cleanup();

    const privacyOnly = await registering(() => Promise.resolve({ privacy: '/privacy' }));
    await fireEvent.click(
      await screen.findByRole('checkbox', {
        name: 'I am 14 or older, and I agree to the Privacy Policy.',
      }),
    );
    await fireEvent.submit(screen.getByTestId('register-form'));
    await waitFor(() => {
      expect(privacyOnly.onRegister).toHaveBeenCalledExactlyOnceWith({
        displayName: '',
        email: 'grace@example.test',
        password: 'a long password',
        acceptedTerms: false,
        acceptedPrivacy: true,
        confirmedAge: true,
        acceptedPrivacyVersion: '',
      });
    });
    cleanup();

    const versionOnly = await registering(() =>
      Promise.resolve({ termsVersion: '2026-06', privacyVersion: '2026-06' }),
    );
    expect(screen.queryByTestId('legal-links')).toBeNull();
    await fireEvent.click(await screen.findByRole('checkbox', { name: AGREE }));
    await fireEvent.submit(screen.getByTestId('register-form'));
    await waitFor(() => {
      expect(versionOnly.onRegister).toHaveBeenCalledExactlyOnceWith({
        displayName: '',
        email: 'grace@example.test',
        password: 'a long password',
        acceptedTerms: true,
        acceptedPrivacy: true,
        confirmedAge: true,
        acceptedTermsVersion: '2026-06',
        acceptedPrivacyVersion: '2026-06',
      });
    });
  });

  it('requires re-confirmation when policies expand between form open and submit', async () => {
    const legalOf = vi
      .fn<() => Promise<ConsentPolicy>>()
      .mockResolvedValueOnce({ terms: '/terms' })
      .mockResolvedValue(BOTH);
    const { onRegister } = await registering(legalOf);
    await fireEvent.click(
      await screen.findByRole('checkbox', {
        name: 'I am 14 or older, and I agree to the Terms of Service.',
      }),
    );
    await fireEvent.submit(screen.getByTestId('register-form'));
    const expandedBox = await screen.findByRole('checkbox', { name: AGREE });
    expect(expandedBox).not.toBeChecked();
    expect(await screen.findByTestId('problem-consent')).toHaveTextContent(REQUIRED);
    await waitFor(() => {
      expect(expandedBox).toHaveFocus();
    });
    expect(onRegister).not.toHaveBeenCalled();

    await fireEvent.click(expandedBox);
    await fireEvent.submit(screen.getByTestId('register-form'));
    await waitFor(() => {
      expect(onRegister).toHaveBeenCalledExactlyOnceWith({
        displayName: '',
        email: 'grace@example.test',
        password: 'a long password',
        acceptedTerms: true,
        acceptedPrivacy: true,
        confirmedAge: true,
        acceptedTermsVersion: '',
        acceptedPrivacyVersion: '',
      });
    });
  });

  it('says a refusal for want of consent beside the box, or in the form alert where the server has no policy', async () => {
    const refused = new BackendError(400, {
      detail: 'consent required',
      errors: [{ pointer: '/acceptedTerms', reason: 'required' }],
    });
    render(SignInPage, {
      props: {
        onSignIn: vi.fn(() => Promise.resolve()),
        onRegister: vi.fn(() => Promise.reject(refused)),
        optionsOf: () => Promise.resolve({ registrationOpen: true }),
        legalOf: () => Promise.resolve(BOTH),
      },
    });
    await fireEvent.click(
      await screen.findByRole('button', { name: 'New here? Create an account' }),
    );
    await fill(/email/i, 'grace@example.test');
    await fill(/^password$/i, 'a long password');
    await fill(/^confirm password$/i, 'a long password');
    const box = await screen.findByRole('checkbox', { name: AGREE });
    await fireEvent.click(box);
    await fireEvent.submit(screen.getByTestId('register-form'));
    expect(await screen.findByTestId('problem-consent')).toHaveTextContent(REQUIRED);
    // Asked to agree, the reader has something to check.
    expect(box).not.toBeChecked();
    await waitFor(() => {
      expect(box).toHaveFocus();
    });
    cleanup();

    render(SignInPage, {
      props: {
        onSignIn: vi.fn(() => Promise.resolve()),
        onRegister: vi.fn(() => Promise.reject(refused)),
        optionsOf: () => Promise.resolve({ registrationOpen: true }),
        legalOf: () => Promise.resolve({}),
      },
    });
    await fireEvent.click(
      await screen.findByRole('button', { name: 'New here? Create an account' }),
    );
    await fill(/email/i, 'grace@example.test');
    await fill(/^password$/i, 'a long password');
    await fill(/^confirm password$/i, 'a long password');
    await fireEvent.submit(screen.getByTestId('register-form'));
    expect(await screen.findByRole('alert')).toHaveTextContent(REQUIRED);
  });

  it.each<[string, ConsentPolicy, string | undefined]>([
    ['only terms', { terms: '/terms' }, 'I am 14 or older, and I agree to the Terms of Service.'],
    ['no policy', {}, undefined],
  ])(
    'recovers from a policy published after the check, where the form knew of %s',
    async (_known, before, label) => {
      let policy = before;
      const legalOf = vi.fn((_reading?: PolicyReading) => Promise.resolve(policy));
      const { onRegister } = await registering(legalOf);
      if (label !== undefined) {
        await fireEvent.click(await screen.findByRole('checkbox', { name: label }));
      }
      onRegister.mockImplementationOnce(() => {
        policy = BOTH; // Published between the check and the server's own look at it.
        return Promise.reject(
          new BackendError(400, {
            detail: 'consent required',
            errors: [{ pointer: '/acceptedPrivacy', reason: 'required' }],
          }),
        );
      });
      await fireEvent.submit(screen.getByTestId('register-form'));
      const box = await screen.findByRole('checkbox', { name: AGREE });
      expect(await screen.findByTestId('problem-consent')).toHaveTextContent(REQUIRED);
      expect(box).not.toBeChecked();
      await waitFor(() => {
        expect(box).toHaveFocus();
      });
      // The form opens with what the app has read; the two readings after it ask the server.
      expect(legalOf.mock.calls).toEqual([[undefined], [{ fresh: true }], [{ fresh: true }]]);

      await fireEvent.click(box);
      await fireEvent.submit(screen.getByTestId('register-form'));
      await waitFor(() => {
        expect(onRegister).toHaveBeenLastCalledWith({
          displayName: '',
          email: 'grace@example.test',
          password: 'a long password',
          acceptedTerms: true,
          acceptedPrivacy: true,
          confirmedAge: true,
          acceptedTermsVersion: '',
          acceptedPrivacyVersion: '',
        });
      });
    },
  );

  it.each(CHANGES)('asks again for %s published while the form is open', async (_what, v1, v2) => {
    let policy = v1;
    const { onRegister } = await registering(() => Promise.resolve(policy));
    const box = await screen.findByRole('checkbox', { name: AGREE });
    await fireEvent.click(box);
    policy = v2;
    await fireEvent.submit(screen.getByTestId('register-form'));
    expect(await screen.findByTestId('problem-consent')).toHaveTextContent(REQUIRED);
    expect(box).not.toBeChecked();
    await waitFor(() => {
      expect(box).toHaveFocus();
    });
    expect(onRegister).not.toHaveBeenCalled();
    // What is agreed to now is what the page links to.
    if (v2.terms) {
      expect(screen.getByRole('link', { name: /Terms of Service/ })).toHaveAttribute(
        'href',
        v2.terms,
      );
    }
    await fireEvent.click(box);
    await fireEvent.submit(screen.getByTestId('register-form'));
    await waitFor(() => {
      expect(onRegister).toHaveBeenCalledOnce();
    });
  });

  it('asks again for a policy that was replaced as the registration was on its way', async () => {
    const v1 = { terms: '/terms', privacy: '/privacy', termsVersion: 'v1', privacyVersion: 'v1' };
    const v2 = { ...v1, termsVersion: 'v2' };
    let policy = v1;
    const legalOf = vi.fn((_reading?: PolicyReading) => Promise.resolve(policy));
    const { onRegister } = await registering(legalOf);
    // Replaced after the form read it a last time: the server alone can tell.
    onRegister.mockImplementationOnce(() => {
      policy = v2;
      return Promise.reject(
        new BackendError(400, {
          detail: 'the terms of service changed since the version that was agreed to',
          errors: [{ pointer: '/acceptedTerms', reason: 'invalid' }],
        }),
      );
    });
    const box = await screen.findByRole('checkbox', { name: AGREE });
    await fireEvent.click(box);
    await fireEvent.submit(screen.getByTestId('register-form'));
    expect(await screen.findByTestId('problem-consent')).toHaveTextContent(REQUIRED);
    expect(box).not.toBeChecked();
    expect(onRegister.mock.calls[0]?.[0]).toMatchObject({ acceptedTermsVersion: 'v1' });
    // As the form opened, as it was sent, and as it was refused: the last two of the server itself.
    expect(legalOf.mock.calls).toEqual([[undefined], [{ fresh: true }], [{ fresh: true }]]);

    await fireEvent.click(box);
    await fireEvent.submit(screen.getByTestId('register-form'));
    await waitFor(() => {
      expect(onRegister).toHaveBeenCalledTimes(2);
    });
    expect(onRegister).toHaveBeenLastCalledWith(
      expect.objectContaining({ acceptedTermsVersion: 'v2', acceptedPrivacyVersion: 'v1' }),
    );
  });

  it('frees the form of a refusal at once, though the policy is not read again', async () => {
    const legalOf = vi
      .fn<(reading?: PolicyReading) => Promise<ConsentPolicy>>()
      .mockResolvedValueOnce(BOTH)
      .mockResolvedValueOnce(BOTH)
      .mockReturnValueOnce(new Promise(() => undefined))
      .mockResolvedValue(BOTH);
    const { onRegister } = await registering(legalOf);
    onRegister.mockRejectedValueOnce(
      new BackendError(400, {
        detail: 'consent required',
        errors: [{ pointer: '/acceptedPrivacy', reason: 'required' }],
      }),
    );
    const box = await screen.findByRole('checkbox', { name: AGREE });
    await fireEvent.click(box);
    await fireEvent.submit(screen.getByTestId('register-form'));
    expect(await screen.findByTestId('problem-consent')).toHaveTextContent(REQUIRED);
    expect(legalOf).toHaveBeenCalledTimes(3);
    expect(box).not.toBeChecked();
    await waitFor(() => {
      expect(box).toHaveFocus();
    });
    // The form is not held by the reading that never ends: it is sent again.
    await fireEvent.click(box);
    await fireEvent.submit(screen.getByTestId('register-form'));
    await waitFor(() => {
      expect(onRegister).toHaveBeenCalledTimes(2);
    });
  });

  it('asks the server itself for the policy as a registration is sent and as it is refused', async () => {
    const policies = [
      { termsUrl: '/terms', termsVersion: 'v1', privacyVersion: '' },
      { termsUrl: '/terms', termsVersion: 'v2', privacyVersion: '' },
      { termsUrl: '/terms', termsVersion: 'v2', privacyVersion: '' },
      { termsUrl: '/terms', privacyUrl: '/privacy', termsVersion: 'v2', privacyVersion: '' },
    ];
    const asked: string[] = [];
    vi.stubGlobal('fetch', (request: string | URL) => {
      asked.push(new URL(request, 'https://fvoci.example').pathname);
      const policy = policies[asked.length - 1];
      return policy
        ? Promise.resolve(Response.json(policy))
        : Promise.reject(new TypeError('Failed to fetch'));
    });
    try {
      // As the app hands the backend's account to the page (`App.svelte`).
      const { legalOf } = signInWays(serverBackend(''), () => Promise.resolve(), '/');
      const { onRegister } = await registering(legalOf);
      const terms = 'I am 14 or older, and I agree to the Terms of Service.';
      await fireEvent.click(await screen.findByRole('checkbox', { name: terms }));
      await fireEvent.submit(screen.getByTestId('register-form'));
      await screen.findByTestId('problem-consent');
      // The focus moves there last: the form takes another go from then on.
      await waitFor(() => {
        expect(screen.getByRole('checkbox', { name: terms })).toHaveFocus();
      });
      expect(asked).toHaveLength(2);
      expect(onRegister).not.toHaveBeenCalled();

      onRegister.mockRejectedValueOnce(
        new BackendError(400, {
          detail: 'consent required',
          errors: [{ pointer: '/acceptedPrivacy', reason: 'required' }],
        }),
      );
      await fireEvent.click(screen.getByRole('checkbox', { name: terms }));
      await fireEvent.submit(screen.getByTestId('register-form'));
      expect(await screen.findByRole('checkbox', { name: AGREE })).not.toBeChecked();
      expect(asked).toEqual(Array(4).fill('/api/v1/client-config'));
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it('names only the page the server names, in either language', async () => {
    await registering(() => Promise.resolve({ terms: '/terms' }));
    expect(
      await screen.findByRole('checkbox', {
        name: 'I am 14 or older, and I agree to the Terms of Service.',
      }),
    ).toBeInTheDocument();
    expect(screen.queryByRole('link', { name: /Privacy Policy/ })).toBeNull();
    cleanup();

    void setLocale('ko', { reload: false });
    await registeringKo(() => Promise.resolve({ privacy: '/privacy' }));
    expect(
      await screen.findByRole('checkbox', {
        name: '만 14세 이상이며 개인정보 처리방침에 동의합니다.',
      }),
    ).toBeInTheDocument();
    expect(screen.getByRole('link', { name: /개인정보 처리방침/ })).toBeInTheDocument();
    cleanup();
    await registeringKo(() => Promise.resolve(BOTH));
    expect(
      await screen.findByRole('checkbox', {
        name: '만 14세 이상이며 이용약관 및 개인정보 처리방침에 동의합니다.',
      }),
    ).toBeInTheDocument();
    await fireEvent.submit(screen.getByTestId('register-form'));
    expect(await screen.findByTestId('problem-consent')).toHaveTextContent(
      '계정을 만들려면 만 14세 이상인지 확인하고 동의해 주세요.',
    );
  });

  it('reads the pages again as a registration is sent: none is sent while they cannot be read', async () => {
    const legalOf = vi
      .fn<() => Promise<LegalLinks>>()
      .mockRejectedValueOnce(new BackendError(0, { detail: 'offline' }))
      .mockRejectedValueOnce(new BackendError(0, { detail: 'offline' }))
      .mockResolvedValue(BOTH);
    const { onRegister } = await registering(legalOf);
    // Read as the form opened, and failed: no box yet.
    expect(screen.queryByTestId('terms-consent')).toBeNull();
    await fireEvent.submit(screen.getByTestId('register-form'));
    expect(await screen.findByRole('alert')).toBeInTheDocument();
    expect(onRegister).not.toHaveBeenCalled();
    // Read now: the box, which the registration waits for.
    await fireEvent.submit(screen.getByTestId('register-form'));
    const box = await screen.findByRole('checkbox', { name: AGREE });
    await waitFor(() => {
      expect(box).toHaveFocus();
    });
    expect(onRegister).not.toHaveBeenCalled();
    expect(legalOf).toHaveBeenCalledTimes(3);
  });
});

/** As `registering`, with the labels of the Korean form. */
async function registeringKo(legalOf: () => Promise<LegalLinks>) {
  render(SignInPage, {
    props: {
      onSignIn: vi.fn(() => Promise.resolve()),
      onRegister: vi.fn(() => Promise.resolve('made' as const)),
      optionsOf: () => Promise.resolve({ registrationOpen: true }),
      legalOf,
    },
  });
  await fireEvent.click(await screen.findByRole('button', { name: '처음인가요? 계정 만들기' }));
}

describe('the pages of the terms on the page of an invitation', () => {
  function invited(
    legalOf: (reading?: PolicyReading) => Promise<ConsentPolicy>,
    acceptImpl?: (token: string, account?: NewAccount) => Promise<{ workspaceId: string }>,
  ) {
    const accept = vi.fn(acceptImpl ?? (() => Promise.resolve({ workspaceId: 'w1' })));
    const onJoined = vi.fn();
    render(InvitePage, {
      props: {
        token: 'the-token',
        signedInAs: undefined,
        preview: () =>
          Promise.resolve({ workspaceName: 'Acme', inviterName: 'Ada', ssoRequired: false }),
        accept,
        onSignIn: vi.fn(() => Promise.resolve()),
        onJoined,
        onSessionEnded: vi.fn(),
        onSso: vi.fn(() => Promise.resolve()),
        homeHref: '/',
        legalOf,
      },
    });
    return { accept, onJoined };
  }

  it('makes no account without the box checked, sends consent flags once checked, and links the pages', async () => {
    const { accept, onJoined } = invited(() => Promise.resolve(BOTH));
    await screen.findByTestId('invite-summary');
    expect(await screen.findByRole('link', { name: /Terms of Service/ })).toHaveAttribute(
      'target',
      '_blank',
    );
    await fill(/email/i, 'grace@example.test');
    await fill(/^password$/i, 'a long password');
    await fill(/^confirm password$/i, 'a long password');
    await fireEvent.click(screen.getByRole('button', { name: 'Create account and join' }));
    expect(await screen.findByTestId('problem-consent')).toHaveTextContent(REQUIRED);
    const box = screen.getByRole('checkbox', { name: AGREE });
    await waitFor(() => {
      expect(box).toHaveFocus();
    });
    expect(accept).not.toHaveBeenCalled();

    await fireEvent.click(box);
    await fireEvent.click(screen.getByRole('button', { name: 'Create account and join' }));
    await waitFor(() => {
      expect(onJoined).toHaveBeenCalledOnce();
    });
    expect(accept).toHaveBeenCalledExactlyOnceWith('the-token', {
      displayName: '',
      email: 'grace@example.test',
      password: 'a long password',
      acceptedTerms: true,
      acceptedPrivacy: true,
      confirmedAge: true,
      acceptedTermsVersion: '',
      acceptedPrivacyVersion: '',
    });
  });

  it('sends partial consent flags and maps /account consent refusals on the invitation page', async () => {
    const refused = new BackendError(400, {
      detail: 'consent required',
      errors: [{ pointer: '/account/acceptedPrivacy', reason: 'required' }],
    });
    const { accept, onJoined } = invited(
      () => Promise.resolve({ privacy: '/privacy' }),
      vi
        .fn<(token: string, account?: NewAccount) => Promise<{ workspaceId: string }>>()
        .mockRejectedValueOnce(refused)
        .mockResolvedValue({ workspaceId: 'w1' }),
    );
    await screen.findByTestId('invite-summary');
    await fill(/email/i, 'grace@example.test');
    await fill(/^password$/i, 'a long password');
    await fill(/^confirm password$/i, 'a long password');
    const box = await screen.findByRole('checkbox', {
      name: 'I am 14 or older, and I agree to the Privacy Policy.',
    });
    await fireEvent.click(box);
    await fireEvent.click(screen.getByRole('button', { name: 'Create account and join' }));
    expect(await screen.findByTestId('problem-consent')).toHaveTextContent(REQUIRED);
    await waitFor(() => {
      expect(box).toHaveFocus();
    });
    const sent = {
      displayName: '',
      email: 'grace@example.test',
      password: 'a long password',
      acceptedTerms: false,
      acceptedPrivacy: true,
      confirmedAge: true,
      acceptedPrivacyVersion: '',
    };
    expect(accept).toHaveBeenCalledExactlyOnceWith('the-token', sent);

    // Agreed again, the same form goes through.
    await fireEvent.click(box);
    await fireEvent.click(screen.getByRole('button', { name: 'Create account and join' }));
    await waitFor(() => {
      expect(onJoined).toHaveBeenCalledOnce();
    });
    expect(accept).toHaveBeenLastCalledWith('the-token', sent);
  });

  it.each(CHANGES)('makes no account for %s until it is agreed to', async (_what, v1, v2) => {
    let policy = v1;
    const legalOf = vi.fn((_reading?: PolicyReading) => Promise.resolve(policy));
    const { accept, onJoined } = invited(legalOf);
    await screen.findByTestId('invite-summary');
    await fill(/email/i, 'grace@example.test');
    await fill(/^password$/i, 'a long password');
    await fill(/^confirm password$/i, 'a long password');
    const box = await screen.findByRole('checkbox', { name: AGREE });
    await fireEvent.click(box);
    policy = v2;
    await fireEvent.click(screen.getByRole('button', { name: 'Create account and join' }));
    expect(await screen.findByTestId('problem-consent')).toHaveTextContent(REQUIRED);
    expect(box).not.toBeChecked();
    expect(accept).not.toHaveBeenCalled();
    expect(legalOf.mock.calls).toEqual([[undefined], [{ fresh: true }]]);
    await fireEvent.click(box);
    await fireEvent.click(await screen.findByRole('button', { name: 'Create account and join' }));
    await waitFor(() => {
      expect(onJoined).toHaveBeenCalledOnce();
    });
  });

  it('reserves iOS top and bottom safe-area clearance on the sign-in and invitation pages', async () => {
    await registering(() => Promise.resolve(BOTH));
    const signInMain = screen.getByRole('main');
    expect(signInMain.className).toContain('min-h-[calc(100dvh-var(--safe-top))]');
    expect(signInMain.className).toContain('pb-[calc(1rem+var(--safe-bottom))]');
    cleanup();

    invited(() => Promise.resolve(BOTH));
    await screen.findByTestId('invite-summary');
    const inviteMain = screen.getByRole('main');
    expect(inviteMain.className).toContain('min-h-[calc(100dvh-var(--safe-top))]');
    expect(inviteMain.className).toContain('pb-[calc(1rem+var(--safe-bottom))]');
  });

  it('asks for no agreement to sign in with an account one has', async () => {
    invited(() => Promise.resolve(BOTH));
    await screen.findByTestId('terms-consent');
    await fireEvent.click(screen.getByRole('button', { name: 'Have an account? Sign in' }));
    expect(screen.queryByTestId('terms-consent')).toBeNull();
    expect(screen.getByRole('link', { name: /Privacy Policy/ })).toBeInTheDocument();
  });
});

describe('a password changed while the pages are read again as a registration is sent', () => {
  /** Reads the pages as the form opens; the second reading waits for `release`. */
  function slowSecondReading() {
    let release: (links: LegalLinks) => void = () => undefined;
    const legalOf = vi
      .fn<() => Promise<LegalLinks>>()
      .mockResolvedValueOnce(BOTH)
      .mockImplementationOnce(
        () =>
          new Promise<LegalLinks>((resolve) => {
            release = resolve;
          }),
      )
      .mockResolvedValue(BOTH);
    return {
      legalOf,
      release: () => {
        release(BOTH);
      },
    };
  }

  /** Changes the password once the reading is under way, then lets it end. */
  async function changedMeanwhile(legalOf: () => unknown, release: () => void): Promise<void> {
    await waitFor(() => {
      expect(legalOf).toHaveBeenCalledTimes(2);
    });
    await fill(/^password$/i, 'another long password');
    // Told while it is typed, and not yet as what stops the registration.
    const mismatch = screen.getByTestId('problem-password-confirm');
    expect(mismatch).toHaveTextContent('Passwords do not match.');
    expect(mismatch).not.toHaveAttribute('role');
    release();
    await waitFor(() => {
      expect(screen.getByTestId('problem-password-confirm')).toHaveAttribute('role', 'alert');
    });
    await waitFor(() => {
      expect(screen.getByLabelText(/^confirm password$/i)).toHaveFocus();
    });
  }

  it('sends no registration from the sign-in page', async () => {
    const { legalOf, release } = slowSecondReading();
    const { onRegister } = await registering(legalOf);
    await fireEvent.click(await screen.findByRole('checkbox', { name: AGREE }));
    await fireEvent.submit(screen.getByTestId('register-form'));
    await changedMeanwhile(legalOf, release);
    expect(onRegister).not.toHaveBeenCalled();
  });

  it('makes no account from the page of an invitation', async () => {
    const { legalOf, release } = slowSecondReading();
    const accept = vi.fn(() => Promise.resolve({ workspaceId: 'w1' }));
    render(InvitePage, {
      props: {
        token: 'the-token',
        signedInAs: undefined,
        preview: () =>
          Promise.resolve({ workspaceName: 'Acme', inviterName: 'Ada', ssoRequired: false }),
        accept,
        onSignIn: vi.fn(() => Promise.resolve()),
        onJoined: vi.fn(),
        onSessionEnded: vi.fn(),
        onSso: vi.fn(() => Promise.resolve()),
        homeHref: '/',
        legalOf,
      },
    });
    await screen.findByTestId('invite-summary');
    await fill(/email/i, 'grace@example.test');
    await fill(/^password$/i, 'a long password');
    await fill(/^confirm password$/i, 'a long password');
    await fireEvent.click(await screen.findByRole('checkbox', { name: AGREE }));
    await fireEvent.click(screen.getByRole('button', { name: 'Create account and join' }));
    await changedMeanwhile(legalOf, release);
    expect(accept).not.toHaveBeenCalled();
  });
});

describe('TermsAgreement unit behavior', () => {
  it('ignores an out-of-order warm-up reading that resolves after check()', async () => {
    let resolveInitial: (policy: ConsentPolicy) => void = () => undefined;
    const read = vi
      .fn<() => Promise<ConsentPolicy>>()
      .mockImplementationOnce(
        () =>
          new Promise<ConsentPolicy>((resolve) => {
            resolveInitial = resolve;
          }),
      )
      .mockResolvedValueOnce(BOTH);
    const terms = new TermsAgreement(read);
    expect(await terms.check()).toBe(false);
    terms.agreed = true;
    // Late stale empty warm-up response must not clobber the newer policy.
    resolveInitial({});
    // A whole task: the late response is several microtasks from what it would write.
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(terms.asked).toBe(true);
    expect(terms.consent).toEqual({
      acceptedTerms: true,
      acceptedPrivacy: true,
      confirmedAge: true,
      acceptedTermsVersion: '',
      acceptedPrivacyVersion: '',
    });
  });

  it('sends the versions back as the server wrote them', async () => {
    const versions = { termsVersion: 'v2\u{feff}', privacyVersion: '\u{feff}v1' };
    const terms = new TermsAgreement(() => Promise.resolve(legalPolicyOf(versions)));
    await terms.check();
    terms.agreed = true;
    expect(await terms.check()).toBe(true);
    expect(terms.consent).toMatchObject({
      acceptedTermsVersion: versions.termsVersion,
      acceptedPrivacyVersion: versions.privacyVersion,
    });
  });

  it('forgets the agreement to a policy that went away, though the same one comes back', async () => {
    let policy: ConsentPolicy = BOTH;
    const terms = new TermsAgreement(() => Promise.resolve(policy));
    expect(await terms.check()).toBe(false);
    terms.agreed = true;
    expect(await terms.check()).toBe(true);
    policy = {};
    expect(await terms.check()).toBe(true);
    expect(terms.consent).toEqual({});
    policy = BOTH;
    expect(await terms.check()).toBe(false);
    expect(terms.consent).toEqual({});
  });

  it('keeps the agreement to a policy that is read again as it was', async () => {
    const wire = { terms: '/terms', termsVersion: 'v1', privacyVersion: '' };
    const terms = new TermsAgreement(() => Promise.resolve({ ...wire }));
    expect(await terms.check()).toBe(false);
    terms.agreed = true;
    expect(await terms.check()).toBe(true);
    expect(terms.agreed).toBe(true);
  });

  it('tells a refusal by the policy it knows where the policy cannot be read again', async () => {
    const read = vi
      .fn<(reading?: PolicyReading) => Promise<ConsentPolicy>>()
      .mockResolvedValueOnce(BOTH)
      .mockRejectedValue(new BackendError(0, { detail: 'offline' }));
    const terms = new TermsAgreement(read);
    await vi.waitFor(() => {
      expect(terms.asked).toBe(true);
    });
    terms.agreed = true;
    expect(await terms.applyProblem('agree first', undefined)).toBeUndefined();
    expect(terms.problem).toBe('agree first');
    expect(terms.agreed).toBe(false);
    // Any other refusal reads nothing and leaves the box as it was.
    terms.agreed = true;
    expect(await terms.applyProblem(undefined, 'not now')).toBe('not now');
    expect(terms.agreed).toBe(true);
    expect(read).toHaveBeenCalledTimes(2);
  });

  it('returns empty consent before agreement or when no policy is configured', async () => {
    const none = new TermsAgreement(() => Promise.resolve({}));
    expect(await none.check()).toBe(true);
    expect(none.consent).toEqual({});

    const configured = new TermsAgreement(() => Promise.resolve({ termsVersion: '2026-06' }));
    expect(await configured.check()).toBe(false);
    expect(configured.consent).toEqual({});
    configured.agreed = true;
    expect(await configured.check()).toBe(true);
    expect(configured.consent).toEqual({
      acceptedTerms: true,
      acceptedPrivacy: false,
      confirmedAge: true,
      acceptedTermsVersion: '2026-06',
    });
  });
});

describe('a policy the server does not answer for', () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  /** An agreement that has read `known`, its next reading held until `answer`. */
  async function held(known: ConsentPolicy) {
    let answer: (policy: ConsentPolicy) => void = () => undefined;
    const terms = new TermsAgreement(
      vi
        .fn<(reading?: PolicyReading) => Promise<ConsentPolicy>>()
        .mockResolvedValueOnce(known)
        .mockReturnValueOnce(
          new Promise((resolve) => {
            answer = resolve;
          }),
        ),
    );
    await vi.advanceTimersByTimeAsync(0);
    return {
      terms,
      answer: (policy: ConsentPolicy) => {
        answer(policy);
      },
    };
  }

  it('says a refusal beside the box that is there without waiting, and follows a late answer', async () => {
    const { terms, answer } = await held(BOTH);
    terms.agreed = true;
    expect(await terms.applyProblem('agree first', undefined)).toBeUndefined();
    expect(terms.agreed).toBe(false);
    expect(terms.problem).toBe('agree first');

    // Checked again before the answer, which is another policy: asked anew, and told.
    terms.agreed = true;
    terms.changed();
    answer({ ...BOTH, termsVersion: 'v2' });
    await vi.advanceTimersByTimeAsync(0);
    expect(terms.agreed).toBe(false);
    expect(terms.problem).toBe(REQUIRED);
  });

  it('gives a refusal to the form where no box comes in time, and shows a late one', async () => {
    const { terms, answer } = await held({});
    const told = terms.applyProblem('agree first', undefined);
    await vi.advanceTimersByTimeAsync(POLICY_WAIT_MS);
    expect(await told).toBe('agree first');
    answer(BOTH);
    await vi.advanceTimersByTimeAsync(0);
    expect(terms.asked).toBe(true);
    expect(terms.agreed).toBe(false);
  });

  it('sends no registration, and fails for the form to tell', async () => {
    const { terms } = await held(BOTH);
    terms.agreed = true;
    const checked = expect(terms.check()).rejects.toMatchObject({ status: 0 });
    await vi.advanceTimersByTimeAsync(POLICY_WAIT_MS);
    await checked;
  });
});
