/**
 * The agreement a registration gives where the server names the pages of its
 * terms or sets active policy versions (`lib/logic/legal-links.ts`): that its
 * person is 14 or older and agrees to them. A registration on a server that
 * configures neither is sent as it always was.
 *
 * The policy is read as the form opens, and again as a registration is sent
 * (`check`): one is not sent before it is known, so that it cannot go out
 * without the agreement because the first reading failed or was slow. A
 * registration without it is not sent; the form says why beside the box
 * (`TermsConsent.svelte`) and moves the focus to it.
 */
import { tick } from 'svelte';

import { m } from '$lib/i18n/paraglide/messages.js';
import type { LegalLinks } from '$lib/logic/legal-links.ts';

/** The identifier of the box, which the focus goes to when it is not checked. */
export const CONSENT_ID = 'account-consent';

/** What the server configures for registration consent: policy URLs, version tags, or both. */
export type ConsentPolicy = LegalLinks & {
  termsVersion?: string;
  privacyVersion?: string;
};

/** Consent flags attached to a registration or invitation account creation. */
export interface AccountConsent {
  acceptedTerms?: boolean;
  acceptedPrivacy?: boolean;
  confirmedAge?: boolean;
}

function needsTerms(policy: ConsentPolicy): boolean {
  return Boolean(policy.terms || policy.termsVersion?.trim());
}

function needsPrivacy(policy: ConsentPolicy): boolean {
  return Boolean(policy.privacy || policy.privacyVersion?.trim());
}

export class TermsAgreement {
  /** The pages and versions the server names; none until they are read, or where it names none. */
  links = $state.raw<ConsentPolicy>({});
  agreed = $state(false);
  /** What is said beside the box, where a registration was not sent without it. */
  problem = $state<string | undefined>(undefined);
  readonly #read: () => Promise<ConsentPolicy> | undefined;
  #refreshGen = 0;

  /** `read` gives the active policy (`Account.legalPolicy` / `legalLinks`); none where it gives nothing. */
  constructor(read: () => Promise<ConsentPolicy> | undefined) {
    this.#read = read;
    // dropped: this first reading only warms `links`: `check` reads again and rejects for the form to tell
    this.#refresh().catch(() => undefined);
  }

  /** Whether the server requires agreement to the terms of service. */
  get requiresTerms(): boolean {
    return needsTerms(this.links);
  }

  /** Whether the server requires agreement to the privacy policy. */
  get requiresPrivacy(): boolean {
    return needsPrivacy(this.links);
  }

  /** Whether a registration is to agree: the server configures terms or privacy. */
  get asked(): boolean {
    return this.requiresTerms || this.requiresPrivacy;
  }

  /**
   * The consent flags to send with a registration: empty when the server asks
   * for no consent (or before the box is checked), else each configured policy
   * together with the 14+ age confirmation.
   */
  get consent(): AccountConsent {
    if (!this.asked || !this.agreed) return {};
    return {
      acceptedTerms: this.requiresTerms,
      acceptedPrivacy: this.requiresPrivacy,
      confirmedAge: true,
    };
  }

  async #readLatest(): Promise<{ policy: ConsentPolicy; latest: boolean }> {
    const gen = ++this.#refreshGen;
    const policy = (await this.#read()) ?? {};
    return { policy, latest: gen === this.#refreshGen };
  }

  async #refresh(): Promise<void> {
    const { policy, latest } = await this.#readLatest();
    if (latest) this.links = policy;
  }

  /**
   * Before a registration is sent: whether it may be. Where it may not, says
   * why beside the box and moves the focus there. Rejects where the policy
   * cannot be read, for the form to tell as it tells a refusal.
   */
  async check(): Promise<boolean> {
    this.problem = undefined;
    const hadTerms = this.requiresTerms;
    const hadPrivacy = this.requiresPrivacy;
    const { policy, latest } = await this.#readLatest();
    if (latest) this.links = policy;
    const termsNow = needsTerms(policy);
    const privacyNow = needsPrivacy(policy);
    if (!termsNow && !privacyNow) return true;
    const expanded =
      (hadTerms || hadPrivacy) && ((termsNow && !hadTerms) || (privacyNow && !hadPrivacy));
    if (this.agreed && !expanded) return true;
    if (expanded) this.agreed = false;
    this.problem = m.account_consent_required();
    await tick();
    document.getElementById(CONSENT_ID)?.focus();
    return false;
  }

  /** Places a server-reported consent refusal beside the box when rendered, or returns it for the form alert. */
  applyProblem(
    consentProblem: string | undefined,
    formProblem: string | undefined,
  ): string | undefined {
    this.problem = this.asked ? consentProblem : undefined;
    return this.asked ? formProblem : (formProblem ?? consentProblem);
  }

  /** The box was checked or not: what was said of it goes once it is checked. */
  changed(): void {
    if (this.agreed) this.problem = undefined;
  }
}
