/**
 * The two forms of the sign-in page (`SignInPage.svelte`), to sign in and to make an account:
 * what is typed in them, what is sent and what came of it, and where the focus goes as one
 * turns into the other or is refused.
 */
import { tick } from 'svelte';

import { m } from '$lib/i18n/paraglide/messages.js';
import type { PasswordConfirmHandle } from '$lib/logic/password-policy.ts';
import type { Registered } from '$lib/state/account-types.ts';
import { isBackendError, type LoginOptions, type Registration } from '$lib/state/backend.ts';

import {
  accountFieldsUnder,
  formProblemsOf,
  problemOf,
  type AccountField,
  type FieldProblems,
} from './problems.ts';
import type { TermsAgreement } from './terms-agreement.svelte.ts';

type FormMode = 'signIn' | 'register';

/** What the page has for its forms to call, and what the server says of itself. */
export interface AccountCalls {
  readonly onSignIn: (email: string, password: string) => Promise<void>;
  readonly onRegister: (registration: Registration) => Promise<Registered>;
  readonly onOidcStart: ((orgId: string) => Promise<void>) | undefined;
  readonly options: Promise<LoginOptions | undefined> | undefined;
}

/**
 * The field of each form that a member of its request is typed into, by the
 * member's JSON Pointer.
 */
const FIELDS: Record<FormMode, Record<string, AccountField>> = {
  signIn: { '/email': 'login', '/password': 'password' },
  register: { ...accountFieldsUnder(''), '/organizationName': 'organizationName' },
};

export class AccountForm {
  mode = $state<FormMode>('signIn');
  login = $state('');
  organizationName = $state('');
  /** The new account starts an organization, named `organizationName`; on its own otherwise. */
  together = $state(false);
  displayName = $state('');
  email = $state('');
  password = $state('');
  accountFields = $state.raw<PasswordConfirmHandle | null>(null);
  working = $state(false);
  problem = $state<string | undefined>(undefined);

  /** The address a registration's link went to, while the page waits for it. */
  waitingFor = $state<string | undefined>(undefined);
  /** The address a sign-in was refused at, as not confirmed yet. */
  unconfirmed = $state<string | undefined>(undefined);

  /** What is wrong with each field, where the server said so of the field. */
  fieldProblems = $state.raw<FieldProblems>({});

  readonly #terms: TermsAgreement;
  readonly #calls: () => AccountCalls;

  /** `calls` are read as each is made; `problem` is what the page opens with. */
  constructor(terms: TermsAgreement, calls: () => AccountCalls, problem: string | undefined) {
    this.#terms = terms;
    this.#calls = calls;
    this.problem = problem;
  }

  /** Starts a sign-in through the organization's provider; says why it did not. */
  async startOidc(orgId: string): Promise<void> {
    const { onOidcStart } = this.#calls();
    if (this.working || !onOidcStart) return;
    this.working = true;
    this.problem = undefined;
    try {
      // Started, the browser is leaving for the provider: the page stays busy,
      // so that a second press starts no second sign-in in place of this one.
      await onOidcStart(orgId);
    } catch (error) {
      this.problem =
        isBackendError(error) && error.reason === 'oidc_unavailable'
          ? m.account_oidc_failed()
          : problemOf(error);
      this.working = false;
    }
  }

  async submit(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    if (this.working) return;
    this.working = true;
    this.#forgetProblems();
    try {
      if (this.mode === 'register') await this.#register();
      else await this.#calls().onSignIn(this.login.trim(), this.password);
    } catch (error) {
      if (this.mode === 'signIn' && isBackendError(error) && error.reason === 'email_unverified') {
        this.unconfirmed = this.login.trim();
      }
      // `mode` is the form the refused request was sent from: the link that
      // turns one form into the other is off while a request is under way.
      const said = formProblemsOf(error, FIELDS[this.mode]);
      this.fieldProblems = said.fields;
      this.problem = await this.#terms.applyProblem(said.fields.consent, said.problem);
      // The first field that is wrong is where to go on.
      if (said.first !== undefined) {
        await tick();
        document.getElementById(`account-${said.first}`)?.focus();
      }
    } finally {
      this.working = false;
    }
  }

  async #register(): Promise<void> {
    const required = (await this.#calls().options)?.organizationRequired === true;
    const named = this.together || required;
    const started = this.organizationName.trim();
    // Blank, the server makes an account on its own: refused here when one chose to start
    // an organization. The server's first account it refuses itself, with all else wrong.
    if (this.together && !required && started === '') {
      this.fieldProblems = { organizationName: m.account_field_required() };
      await tick();
      document.getElementById('account-organizationName')?.focus();
      return;
    }
    if (this.accountFields && !(await this.accountFields.checkConfirm())) return;
    if (!(await this.#terms.check())) return;
    if (this.accountFields && !(await this.accountFields.checkConfirm())) return;
    const registered = await this.#calls().onRegister({
      ...(named ? { organizationName: started } : {}),
      // Trimmed by the server, as it counts white space.
      displayName: this.displayName,
      email: this.email.trim(),
      password: this.password,
      ...this.#terms.consent,
    });
    if (registered === 'waiting') {
      this.password = '';
      this.accountFields?.resetConfirm();
      this.waitingFor = this.email.trim();
      return;
    }
    // The account is there now. Should signing in fail, the form to try
    // again is the one to sign in with, the address filled in.
    this.login = this.email.trim();
    this.mode = 'signIn';
    await this.#calls().onSignIn(this.login, this.password);
  }

  #forgetProblems(): void {
    this.#terms.problem = undefined;
    this.problem = undefined;
    this.unconfirmed = undefined;
    this.fieldProblems = {};
  }

  /** The form turned into the other: the focus goes to its first field to type in. */
  async turnTo(next: FormMode): Promise<void> {
    this.accountFields?.resetConfirm();
    this.mode = next;
    this.#forgetProblems();
    await tick();
    const first =
      next === 'signIn'
        ? document.getElementById('account-login')
        : (document.getElementById('account-organizationName') ??
          document.getElementById('account-email'));
    first?.focus();
  }

  /** Back from waiting to the form, to register with another address: its first field. */
  async signUpAgain(): Promise<void> {
    this.waitingFor = undefined;
    await this.turnTo('register');
  }
}
