/**
 * The terms as a registration is sent: a password changed while the pages are
 * read again, a policy the server does not answer for, and `TermsAgreement` on
 * its own. The forms themselves are in `terms-consent.test.ts`.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { setLocale } from '$lib/i18n/paraglide/runtime.js';
import InvitePage from '$lib/features/account/InvitePage.svelte';
import {
  POLICY_WAIT_MS,
  TermsAgreement,
  type ConsentPolicy,
} from '$lib/features/account/terms-agreement.svelte.ts';
import { legalPolicyOf, type LegalLinks, type PolicyReading } from '$lib/logic/legal-links.ts';
import { BackendError } from '$lib/state/backend.ts';

import { BOTH, AGREE, REQUIRED, fill, registering } from './terms-consent.support.ts';

afterEach(() => {
  cleanup();
  void setLocale('en', { reload: false });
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
