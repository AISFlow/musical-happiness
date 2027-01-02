<!--
  Signing in, and making an account, on a backend that has accounts (the
  server). The page the app shows while nobody is signed in. A new account
  starts on its own, in its own space, unless the reader chooses to work
  together and names what they start (`RegisterUse.svelte`); the server's
  first account names one.

  The two forms share the page (`account-form.svelte.ts` holds what is typed and
  sends it): a link turns one into the other. An account
  signs in at its email address; making one asks no handle, which the server
  makes of the address. Making an account does not sign in on the server, so
  the page signs in right after with what was typed; if that fails, the page is
  the sign-in form. A refusal is told as `problems.ts` says.

  Where the server takes nobody without an invitation (it has its organization), the
  page offers no form to make an account, and says what to ask for instead.

  Where the server names the pages of its terms, they are linked under the form.
  Where it names those or a version of its policies, an account is made only with
  the box checked that says its person is 14 or older and agrees to them
  (`TermsConsent.svelte`).

  Where the server confirms addresses, making an account makes nothing yet: the
  page says to check the mail, whose link makes the account and signs in. A
  sign-in to a registration that is not confirmed (its right password) is told
  so, with a button that mails the link again.

  An organization whose people sign in through its provider has a button
  for that above the form: the organization the page's address names
  (`/login?org=…`), or the only one of the server. A sign-in through the
  provider that went wrong comes back to this page with the name of what
  went wrong in `oidc_error`, which is told as a refusal is.
  What the server says of itself that could not be read is said, with "Try
  again", and nothing offered that it has not said it takes (`SignInProvider.svelte`).

  While that organization moves to another provider, a sign-in of somebody the
  new provider does not know yet comes back with `oidc_held`: the page then asks
  whether they had an account before it shows any form (`SignInChoice.svelte`).

  Where the server takes passkeys, a button under the form signs in with one of
  this device (`PasskeySignIn.svelte`).
-->
<script lang="ts">
  import PasswordInput from '$lib/components/password/PasswordInput.svelte';
  import SubmitButton from '$lib/components/submit-button/SubmitButton.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { nameWindow } from '$lib/layout/window-title.svelte.ts';
  import type { Registered } from '$lib/state/account-types.ts';
  import type { LoginOptions, Registration } from '$lib/state/backend.ts';
  import type { JoinWaitlistRequest } from '$lib/state/compliance-types.ts';
  import type { WaitingAccount } from '$lib/state/email-verification.ts';
  import type { PolicyReading } from '$lib/logic/legal-links.ts';
  import { withRecoveryEmail } from '$lib/logic/recovery-links.ts';
  import { Button } from '$lib/ui/button/index.js';
  import { Input } from '$lib/ui/input/index.js';
  import { Label } from '$lib/ui/label/index.js';

  import { AccountForm } from './account-form.svelte.ts';
  import { oidcProblemOf } from './oidc-problems.ts';
  import AccountFields from './AccountFields.svelte';
  import CheckMailPage from './CheckMailPage.svelte';
  import LegalLinks from './LegalLinks.svelte';
  import PasskeySignIn from './PasskeySignIn.svelte';
  import RegisterUse from './RegisterUse.svelte';
  import ResendLink from './ResendLink.svelte';
  import SignInChoice from './SignInChoice.svelte';
  import SignInProvider from './SignInProvider.svelte';
  import TermsConsent from './TermsConsent.svelte';
  import { TermsAgreement, type ConsentPolicy } from './terms-agreement.svelte.ts';

  interface Props {
    /** Signs in at the email address. */
    onSignIn: (email: string, password: string) => Promise<void>;
    /** Signs in with a passkey of this device, where the server takes them. */
    onPasskeySignIn?: () => Promise<void>;
    /** Makes the account, or nothing yet where its address is to be confirmed (`waiting`). */
    onRegister: (registration: Registration) => Promise<Registered>;
    /** Mails a registration that waits for its address a new link (`EmailVerification.resend`). */
    onResend?: (waiting: WaitingAccount) => Promise<void>;
    /** What the page shows of the server (`Account.loginOptions`). */
    optionsOf?: (orgId: string | undefined) => Promise<LoginOptions>;
    /** The pages and versions of the server's terms (`Account.legalPolicy`); none without it. */
    legalOf?: (reading?: PolicyReading) => Promise<ConsentPolicy>;
    /**
     * Starts a sign-in through the provider and sends the browser to it
     * (`Account.startOidc`); a refusal of the start rejects.
     */
    onOidcStart?: (orgId: string) => Promise<void>;
    /**
     * For a sign-in held for this browser: sends the browser to the provider the
     * organization used before (`Account.startOidcCarryOver`); a refusal rejects.
     */
    onCarryOver?: (orgId: string) => Promise<void>;
    /** Ends the held sign-in in a new account, signed in (`Account.finishHeldSignIn`). */
    onStartAnew?: (orgId: string) => Promise<void>;
    /**
     * Where "Forgot your password?" leads, filled in with the address typed to sign in
     * if one was; the link shows only while the server sends mail.
     */
    forgotHref?: string;
    /**
     * The page was started by asking for the account's deletion: the days the
     * account waits, said above the form, for the sign-out is not unexplained.
     */
    leavingDays?: number;
    /** Records an email address on the signup waitlist when the valve restricts open signup. */
    onJoinWaitlist?: ((request: JoinWaitlistRequest) => Promise<void>) | undefined;
  }

  let {
    onSignIn,
    onPasskeySignIn,
    onRegister,
    onResend,
    optionsOf,
    legalOf,
    onOidcStart,
    onCarryOver,
    onStartAnew,
    forgotHref,
    leavingDays,
    onJoinWaitlist,
  }: Props = $props();

  /** What the page's address says: the organization, and what went wrong. */
  const address = new URLSearchParams(location.search);
  // An empty `org` names none: the server's only organization, if it has one.
  const askedOrg = address.get('org') || undefined;

  /** What the server says of itself, once read; undefined if it could not be (said, with "Try again"). */
  const readOptions = () => optionsOf?.(askedOrg).catch(() => undefined); // dropped: unread, the page offers what needs no server's word
  let options = $derived(readOptions());

  const oidcError = address.get('oidc_error');

  /** The organization a sign-in is held for, until the reader goes back to the form. */
  let heldFor = $state(address.has('oidc_held') ? askedOrg : undefined);

  /** The name of the organization a sign-in is held for, once the server has said it. */
  const heldName = $derived(
    options?.then((read) => read?.organization?.name ?? '') ?? Promise.resolve(''),
  );

  /** Back to the form: the address names the organization, and no held sign-in. */
  function leaveChoice(): void {
    if (heldFor === undefined) return;
    const named = new URLSearchParams({ org: heldFor });
    history.replaceState(history.state, '', `${location.pathname}?${named}`);
    heldFor = undefined;
  }

  /** What a registration agrees to, where the server has terms. */
  const terms = new TermsAgreement((reading?: PolicyReading) => legalOf?.(reading));

  const form = new AccountForm(
    terms,
    () => ({ onSignIn, onRegister, onOidcStart, options }),
    oidcError ? oidcProblemOf(oidcError) : undefined,
  );
  const { mode, working, fieldProblems } = $derived(form);
  nameWindow(() => [mode === 'signIn' ? m.account_sign_in_title() : m.account_register_title()]);

  /** Back from the provider by the browser's back button, the page as it was left: no longer busy. */
  function onpageshow(event: PageTransitionEvent): void {
    if (event.persisted) form.working = false;
  }
</script>

<svelte:window {onpageshow} />

{#snippet fieldProblem(field: 'login' | 'password')}
  {#if fieldProblems[field]}
    <p
      id="account-{field}-problem"
      class="text-sm text-destructive"
      role="alert"
      data-testid="problem-{field}"
    >
      {fieldProblems[field]}
    </p>
  {/if}
{/snippet}

{#if form.waitingFor !== undefined}
  {@const address = form.waitingFor}
  <CheckMailPage
    email={address}
    onResend={() => onResend?.({ email: address }) ?? Promise.resolve()}
    onSignUpAgain={() => void form.signUpAgain()}
  />
{:else if heldFor !== undefined && onCarryOver && onStartAnew}
  {@const orgId = heldFor}
  <SignInChoice
    name={heldName}
    onCarryOver={() => onCarryOver(orgId)}
    onStartAnew={() => onStartAnew(orgId)}
    onCancel={leaveChoice}
  />
{:else}
  <main
    class="grid min-h-[calc(100dvh-var(--safe-top))] place-items-center p-4 pb-[calc(1rem+var(--safe-bottom))]"
  >
    <div class="grid w-full max-w-sm gap-4">
      <form
        class="grid gap-4"
        onsubmit={(event) => void form.submit(event)}
        data-testid={mode === 'signIn' ? 'sign-in-form' : 'register-form'}
      >
        <div class="text-center">
          <p class="text-2xl font-semibold tracking-tight" translate="no">{m.app_name()}</p>
          <h1 class="mt-2 text-lg font-medium">
            {mode === 'signIn' ? m.account_sign_in_title() : m.account_register_title()}
          </h1>
        </div>

        {#if mode === 'signIn' && options}
          <SignInProvider
            {options}
            disabled={working}
            onStart={onOidcStart && ((orgId: string) => void form.startOidc(orgId))}
            onRetry={() => (options = readOptions())}
          />
        {/if}

        {#if mode === 'signIn'}
          <div class="grid gap-1.5">
            <Label for="account-login">{m.account_login()}</Label>
            <Input
              id="account-login"
              type="email"
              name="email"
              bind:value={form.login}
              autocomplete="email"
              autocapitalize="none"
              autocorrect="off"
              spellcheck={false}
              required
              aria-invalid={fieldProblems.login ? 'true' : undefined}
              aria-describedby={fieldProblems.login ? 'account-login-problem' : undefined}
              class="roomy:h-touch roomy:text-base"
            />
            {@render fieldProblem('login')}
          </div>
          <div class="grid gap-1.5">
            <Label for="account-password">{m.account_password()}</Label>
            <PasswordInput
              id="account-password"
              name="password"
              bind:value={form.password}
              autocomplete="current-password"
              required
              ariaInvalid={fieldProblems.password ? 'true' : undefined}
              ariaDescribedby={fieldProblems.password ? 'account-password-problem' : undefined}
            />
            {@render fieldProblem('password')}
          </div>
        {:else}
          {#await options then read}
            <RegisterUse
              bind:together={form.together}
              bind:name={form.organizationName}
              required={read?.organizationRequired === true}
              problem={fieldProblems.organizationName}
            />
          {/await}
          <AccountFields
            bind:this={form.accountFields}
            bind:displayName={form.displayName}
            bind:email={form.email}
            bind:password={form.password}
            problems={fieldProblems}
          />
          {#await options then read}
            {#if read?.emailVerification}
              <p class="text-xs text-muted-foreground" data-testid="verify-hint">
                {m.verify_register_hint()}
              </p>
            {/if}
          {/await}
          <TermsConsent {terms} />
        {/if}

        {#if form.problem}
          <p class="text-sm text-destructive" role="alert">{form.problem}</p>
        {:else if leavingDays !== undefined && mode === 'signIn'}
          <p
            class="text-sm text-muted-foreground"
            role="status"
            data-testid="account-leaving-asked"
          >
            {m.account_delete_asked({ days: leavingDays })}
          </p>
        {/if}
        {#if form.unconfirmed !== undefined && onResend}
          {@const named = form.unconfirmed}
          <ResendLink onResend={() => onResend({ email: named })} />
        {/if}

        <SubmitButton {working} testId="account-submit">
          {#if working}
            {m.account_working()}
          {:else}
            {mode === 'signIn' ? m.account_sign_in() : m.account_register()}
          {/if}
        </SubmitButton>
        {#if mode === 'signIn' && onPasskeySignIn}
          <PasskeySignIn {options} disabled={working} onSignIn={onPasskeySignIn} />
        {/if}

        {#if mode === 'signIn' && forgotHref}
          {#await options then read}
            {#if read?.mailEnabled}
              <a
                href={withRecoveryEmail(forgotHref, form.login)}
                class="text-center text-sm underline underline-offset-4"
                data-testid="forgot-password"
              >
                {m.reset_forgot()}
              </a>
            {/if}
          {/await}
        {/if}

        <!-- Until the server has said whether it takes an account, neither is offered. -->
        {#await options then read}
          {#if mode === 'register' || (read ? read.registrationOpen : !optionsOf)}
            <Button
              variant="link"
              class="roomy:min-h-touch"
              disabled={working}
              onclick={() => void form.turnTo(mode === 'signIn' ? 'register' : 'signIn')}
            >
              {mode === 'signIn' ? m.account_to_register() : m.account_to_sign_in()}
            </Button>
          {:else if read && read.signupValve !== 'waitlist'}
            <p class="text-center text-sm text-muted-foreground" data-testid="invitation-needed">
              {m.account_invitation_needed()}
            </p>
          {/if}
        {/await}
      </form>
      {#await options then read}
        {#if onJoinWaitlist && (read?.signupValve === 'waitlist' || read?.signupValve === 'edu_and_invite')}
          {#await import('./WaitlistPanel.svelte') then { default: WaitlistPanel }}
            <WaitlistPanel valve={read.signupValve} onJoin={onJoinWaitlist} />
          {/await}
        {/if}
      {/await}
      <LegalLinks links={terms.policy} class="mt-2" />
    </div>
  </main>
{/if}
