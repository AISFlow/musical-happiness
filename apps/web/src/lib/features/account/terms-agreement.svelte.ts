/**
 * The agreement a registration gives where the server names the pages of its
 * terms or sets active policy versions (`lib/logic/legal-links.ts`): that its
 * person is 14 or older and agrees to them. A registration on a server that
 * configures neither is sent as it always was.
 *
 * The policy is read as the form opens, and again, of the server itself, as a
 * registration is sent (`check`) and as one is refused for want of agreement
 * (`applyProblem`): an operator may change it while the form is open. None is
 * sent before the policy is known, so that it cannot go out without the
 * agreement because the first reading failed or was slow. The agreement is to
 * the pages and versions on the page as the box was checked: any other policy
 * asks for it anew. The versions are sent with it, so that the server refuses
 * an agreement to one that was replaced as the registration was on its way. A
 * registration without it is not sent; the form says why beside the box
 * (`TermsConsent.svelte`) and moves the focus to it.
 */
import { tick } from 'svelte';

import { m } from '$lib/i18n/paraglide/messages.js';
import {
  agreementTo,
  requiresPrivacy,
  requiresTerms,
  type LegalPolicy,
  type PolicyReading,
} from '$lib/logic/legal-links.ts';
import { BackendError } from '$lib/state/problems.ts';

/** The identifier of the box, which the focus goes to when it is not checked. */
export const CONSENT_ID = 'account-consent';

/** How long a form is held by a reading of the policy it cannot go on without. */
export const POLICY_WAIT_MS = 5_000;

/** What the server configures for registration consent: policy URLs, version tags, or both. */
export type ConsentPolicy = Partial<LegalPolicy>;

/** What a registration, or an account made by an invitation, says of the agreement. */
export interface AccountConsent {
  acceptedTerms?: boolean;
  acceptedPrivacy?: boolean;
  confirmedAge?: boolean;
  /** The version of the terms on the page as the box was checked; empty for none. */
  acceptedTermsVersion?: string;
  /** The version of the privacy policy on the page then; empty for none. */
  acceptedPrivacyVersion?: string;
}

/** Whether the two name the same pages in the same versions: what is agreed to one is to the other. */
function samePolicy(one: ConsentPolicy, other: ConsentPolicy): boolean {
  return (['terms', 'privacy', 'termsVersion', 'privacyVersion'] as const).every(
    (part) => (one[part]?.trim() ?? '') === (other[part]?.trim() ?? ''),
  );
}

/** `reading`, or a failure as of a server that does not answer once `POLICY_WAIT_MS` passed. */
function answeredInTime<T>(reading: Promise<T>): Promise<T> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const late = new Promise<never>((_, reject) => {
    timer = setTimeout(() => {
      reject(new BackendError(0, { detail: 'the policy of the terms: no answer' }));
    }, POLICY_WAIT_MS);
  });
  return Promise.race([reading, late]).finally(() => {
    clearTimeout(timer);
  });
}

export class TermsAgreement {
  /** The pages and versions the server names; none until they are read, or where it names none. */
  policy = $state.raw<ConsentPolicy>({});
  agreed = $state(false);
  /** What is said beside the box, where a registration was not sent without it. */
  problem = $state<string | undefined>(undefined);
  readonly #read: (reading?: PolicyReading) => Promise<ConsentPolicy> | undefined;
  #readings = 0;

  /** `read` gives the active policy (`Account.legalPolicy`); none where it gives nothing. */
  constructor(read: (reading?: PolicyReading) => Promise<ConsentPolicy> | undefined) {
    this.#read = read;
    // dropped: this first reading only warms `policy`: `check` reads again and rejects for the form to tell
    this.#refresh().catch(() => undefined);
  }

  /** Whether the server requires agreement to the terms of service. */
  get requiresTerms(): boolean {
    return requiresTerms(this.policy);
  }

  /** Whether the server requires agreement to the privacy policy. */
  get requiresPrivacy(): boolean {
    return requiresPrivacy(this.policy);
  }

  /** Whether a registration is to agree: the server configures terms or privacy. */
  get asked(): boolean {
    return this.requiresTerms || this.requiresPrivacy;
  }

  /**
   * The consent to send with a registration: empty when the server asks for
   * none (or before the box is checked), else each configured policy with the
   * version of it that was shown, and the 14+ age confirmation.
   */
  get consent(): AccountConsent {
    if (!this.asked || !this.agreed) return {};
    const { termsVersion = '', privacyVersion = '' } = this.policy;
    return {
      ...agreementTo(this.policy),
      ...(this.requiresTerms ? { acceptedTermsVersion: termsVersion.trim() } : {}),
      ...(this.requiresPrivacy ? { acceptedPrivacyVersion: privacyVersion.trim() } : {}),
    };
  }

  /**
   * Reads the policy, and shows it unless a later reading was begun meanwhile.
   * Where it is not the policy that was shown, the box is unchecked, and says
   * why if it was checked: whoever checked it agreed to the other. Gives whether
   * a registration may be sent by it, as the box is at that moment.
   */
  async #refresh(reading?: PolicyReading): Promise<boolean> {
    const mine = ++this.#readings;
    const policy = (await this.#read(reading)) ?? {};
    if (mine === this.#readings) {
      const same = samePolicy(policy, this.policy);
      this.policy = policy;
      if (!same) {
        if (this.agreed && this.asked) this.problem = m.account_consent_required();
        this.agreed = false;
      }
    }
    return !this.asked || this.agreed;
  }

  /**
   * Before a registration is sent: whether it may be, by the policy the server
   * has now, which is the one `consent` then answers. Where it may not, says
   * why beside the box and moves the focus there. Rejects where the policy
   * cannot be read, or not in time, for the form to tell as it tells a refusal.
   */
  async check(): Promise<boolean> {
    this.problem = undefined;
    if (await answeredInTime(this.#refresh({ fresh: true }))) return true;
    this.problem = m.account_consent_required();
    await tick();
    document.getElementById(CONSENT_ID)?.focus();
    return false;
  }

  /**
   * What the form's alert says of a refusal. One for want of agreement, or for
   * an agreement to a version that is no longer in force, is said beside the
   * box instead, unchecked: the policy changed since `check`, so it
   * is read again for the box to ask for what the server has now. A box that is
   * there says it at once, and the reading ends in its own time. Only where none
   * is there is the reading waited for, and the form's alert says it if none comes.
   */
  async applyProblem(
    consentProblem: string | undefined,
    formProblem: string | undefined,
  ): Promise<string | undefined> {
    if (consentProblem === undefined) return formProblem;
    this.agreed = false;
    // dropped: the refusal is told all the same, by the policy known before, and `check` reads again
    const reading = answeredInTime(this.#refresh({ fresh: true })).catch(() => undefined);
    if (!this.asked) await reading;
    if (!this.asked) return formProblem ?? consentProblem;
    this.problem = consentProblem;
    return formProblem;
  }

  /** The box was checked or not: what was said of it goes once it is checked. */
  changed(): void {
    if (this.agreed) this.problem = undefined;
  }
}
