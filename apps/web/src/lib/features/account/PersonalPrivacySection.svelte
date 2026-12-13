<!--
  Data-subject personal privacy controls inside Account Settings:
  - displays accepted Terms of Service & Privacy Policy versions and timestamps;
  - tells where the account's personal data came from and how to have its
    processing stopped (PIPA Articles 20 and 37);
  - warns clearly when PIPA Article 37 processing suspension is active;
  - downloads the PIPA Article 35 portable ZIP archive the server writes (the
    profile's JSON is in it), and where it holds too much to be written whole,
    offers it one space at a time instead of again; where an account without a
    password signed in through its provider too long ago, offers that again
    through each organization that signs in through one, for the reader to choose
    the one their account is connected to; says plainly when none does, and when
    some could not be read, which it reads again without asking for the archive.
-->
<script lang="ts">
  import DownloadIcon from '@lucide/svelte/icons/download';
  import ShieldAlertIcon from '@lucide/svelte/icons/shield-alert';
  import { onDestroy } from 'svelte';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { dateOfInstant } from '$lib/logic/dates.ts';
  import { fileName, saveBlob } from '$lib/save.ts';
  import {
    isBackendError,
    isPasswordConfirmationRequired,
    type CollectionNotice,
    type SignInChoices,
    type SignInOrganization,
    type User,
  } from '$lib/state/backend.ts';
  import { Button } from '$lib/ui/button/index.js';
  import { Input } from '$lib/ui/input/index.js';
  import { Label } from '$lib/ui/label/index.js';

  import CollectionSources from './CollectionSources.svelte';

  /** A space whose part of the archive can be downloaded alone, by the name it is shown by. */
  interface ArchiveSpace {
    id: string;
    name: string;
  }

  interface Props {
    me: User;
    locale: string;
    timeZone: string;
    /** Streams the caller's PIPA Article 35 portable ZIP archive, or its part of one space. */
    exportPersonalArchive?: ((workspaceId?: string) => Promise<Blob>) | undefined;
    /** The spaces the archive can be downloaded one at a time by. */
    archiveSpaces?: readonly ArchiveSpace[];
    /** Confirms the account password for step-up protected ZIP export. */
    confirmPassword?: ((password: string) => Promise<void>) | undefined;
    /**
     * The reader's organizations that sign in through a provider, for an account
     * without a password to sign in again through, which the archive takes within
     * five minutes (403 `sign_in_again`). The account may be connected to the
     * provider of one of them only: the reader chooses. Those whose sign-in could
     * not be read are counted apart.
     */
    signInOrganizations?: ((signal?: AbortSignal) => Promise<SignInChoices>) | undefined;
    /** Sends the browser to the provider of the organization `orgId` to sign in again. */
    onSignInAgain?: ((orgId: string) => Promise<void>) | undefined;
    /** Where the account's personal data came from, read as the section opens. */
    readCollectionNotice: () => Promise<CollectionNotice>;
    /** The section was asked for by name (the yearly notice's link): it comes into view. */
    reveal?: boolean;
  }

  let {
    me,
    locale,
    timeZone,
    exportPersonalArchive,
    archiveSpaces = [],
    confirmPassword,
    signInOrganizations,
    onSignInAgain,
    readCollectionNotice,
    reveal = false,
  }: Props = $props();

  /** Brings the section into view where it was asked for by name. */
  function revealed(section: HTMLElement): void {
    if (reveal) section.scrollIntoView({ block: 'nearest' });
  }

  const uid = $props.id();
  let archiveWorking = $state(false);
  let archiveDone = $state('');
  /** The whole archive held too much to be written: it is offered a space at a time. */
  let archiveTooLong = $state(false);
  /** The space whose part the password is confirmed for; none for the whole archive. */
  let askedSpace: ArchiveSpace | undefined;
  let needStepUp = $state(false);
  /**
   * The account signed in through its provider too long ago for the archive: the
   * organizations it may sign in again through, read when that was answered and
   * again when the reader asks without clearing organizations already found.
   */
  let signInPrompted = $state(false);
  let signInLoading = $state(false);
  let signInReadFailed = $state(false);
  let signInResult = $state.raw<SignInChoices>();
  let signInReadToken = 0;
  let signInAbort: AbortController | undefined;
  let stepUpPassword = $state('');
  let problem = $state('');

  function cancelSignInLookup(clearState: boolean): void {
    signInReadToken += 1;
    signInAbort?.abort();
    signInAbort = undefined;
    signInLoading = false;
    if (clearState) {
      signInPrompted = false;
      signInReadFailed = false;
      signInResult = undefined;
    }
  }

  onDestroy(() => {
    cancelSignInLookup(false);
  });

  const whenFormatter = $derived(
    new Intl.DateTimeFormat(locale, { dateStyle: 'medium', timeStyle: 'short', timeZone }),
  );

  function formatTimestamp(ms: number | undefined): string {
    if (ms === undefined || !Number.isFinite(ms)) return m.account_privacy_not_recorded();
    return whenFormatter.format(ms);
  }

  /** Downloads the whole archive, or the part of `space` alone. */
  async function downloadPersonalArchive(space?: ArchiveSpace): Promise<void> {
    if (archiveWorking || !exportPersonalArchive) return;
    archiveWorking = true;
    archiveDone = '';
    problem = '';
    cancelSignInLookup(true);
    askedSpace = space;
    try {
      const blob = await exportPersonalArchive(space?.id);
      const day = dateOfInstant(Date.now(), timeZone);
      const stem = space ? `fvoci-my-data-${day}-${space.name}` : `fvoci-my-data-${day}`;
      saveBlob(blob, fileName(stem, '.zip', 'fvoci-my-data'));
      needStepUp = false;
      stepUpPassword = '';
      archiveDone = space
        ? m.account_privacy_archive_part_done({ space: space.name })
        : m.account_privacy_archive_done();
    } catch (error) {
      if (isPasswordConfirmationRequired(error) && confirmPassword && me.hasPassword !== false) {
        needStepUp = true;
      } else if (isBackendError(error) && error.reason === 'sign_in_again') {
        problem = m.account_privacy_archive_sign_in_again();
        readSignInChoices();
      } else if (isBackendError(error) && error.status === 429) {
        problem = m.account_privacy_archive_rate_limited();
      } else if (isBackendError(error) && error.reason === 'personal_export_too_long') {
        if (space) problem = m.account_privacy_archive_part_too_long({ space: space.name });
        else archiveTooLong = true;
      } else if (isBackendError(error) && error.reason === 'personal_export_too_large') {
        if (space) problem = m.account_privacy_archive_part_too_large({ space: space.name });
        else archiveTooLong = true;
      } else {
        problem = m.account_privacy_export_failed();
      }
    } finally {
      archiveWorking = false;
    }
  }

  /**
   * Preserves previously confirmed organizations only when they failed again on
   * retry (`next.unreadOrgIds`), removing any organization now confirmed without
   * OIDC immediately and taking a full read (`unread === 0`) as-is.
   */
  function mergeSignInChoices(
    previous: SignInChoices | undefined,
    next: SignInChoices,
  ): SignInChoices {
    if (!previous || next.unread === 0) return next;
    const unreadIds = next.unreadOrgIds;
    const merged: SignInOrganization[] = [];
    for (const org of previous.organizations) {
      const refreshed = next.organizations.find((item) => item.orgId === org.orgId);
      if (refreshed) merged.push(refreshed);
      else if (!unreadIds || unreadIds.includes(org.orgId)) merged.push(org);
    }
    for (const org of next.organizations) {
      if (!merged.some((item) => item.orgId === org.orgId)) merged.push(org);
    }
    return {
      organizations: merged,
      unread: next.unread,
      ...(unreadIds ? { unreadOrgIds: unreadIds } : {}),
    };
  }

  /** Reads the organizations to sign in again through, the archive not asked for again. */
  function readSignInChoices(): void {
    if (!signInOrganizations) return;
    signInAbort?.abort();
    const controller = new AbortController();
    signInAbort = controller;
    const token = ++signInReadToken;
    signInPrompted = true;
    signInLoading = true;
    signInReadFailed = false;
    void signInOrganizations(controller.signal).then(
      (choices) => {
        if (token !== signInReadToken) return;
        signInAbort = undefined;
        signInLoading = false;
        signInResult = mergeSignInChoices(signInResult, choices);
      },
      () => {
        if (token !== signInReadToken) return;
        signInAbort = undefined;
        signInLoading = false;
        signInReadFailed = true;
      },
    );
  }

  async function signInAgain(orgId: string): Promise<void> {
    if (archiveWorking || !onSignInAgain) return;
    cancelSignInLookup(false);
    archiveWorking = true;
    try {
      // Started, the browser is leaving for the provider: the section stays busy.
      await onSignInAgain(orgId);
    } catch {
      problem = m.account_oidc_failed();
      archiveWorking = false;
    }
  }

  async function confirmAndDownloadArchive(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    if (archiveWorking || !confirmPassword || !stepUpPassword) return;
    archiveWorking = true;
    problem = '';
    try {
      await confirmPassword(stepUpPassword);
      stepUpPassword = '';
      needStepUp = false;
    } catch (error) {
      if (isBackendError(error) && error.reason === 'invalid_credentials') {
        problem = m.account_invalid_credentials();
      } else if (isBackendError(error) && error.status === 429) {
        problem = m.account_rate_limited();
      } else {
        problem = m.account_privacy_export_failed();
      }
      archiveWorking = false;
      return;
    }
    archiveWorking = false;
    await downloadPersonalArchive(askedSpace);
  }
</script>

{#snippet unreadProviders(said: string)}
  <div
    class="flex flex-wrap items-center gap-2"
    aria-busy={signInLoading}
    data-testid="export-archive-providers-unread"
  >
    <p class="text-xs text-destructive" role="alert">{said}</p>
    <Button
      type="button"
      variant="outline"
      size="sm"
      class="roomy:min-h-touch"
      disabled={archiveWorking || signInLoading}
      data-testid="export-archive-providers-retry"
      onclick={readSignInChoices}
    >
      {signInLoading ? m.account_working() : m.account_privacy_archive_providers_retry()}
    </Button>
  </div>
{/snippet}

<section {@attach revealed} class="grid gap-3 border-t pt-4" data-testid="personal-privacy-section">
  <h4 class="font-medium">{m.account_privacy_title()}</h4>

  {#if me.processingSuspendedAt !== undefined}
    <div
      class="flex items-start gap-2.5 rounded-md border border-destructive/50 bg-destructive/5 p-3 text-sm"
      role="alert"
      data-testid="processing-suspended-notice"
    >
      <ShieldAlertIcon class="mt-0.5 size-4 shrink-0 text-destructive" aria-hidden="true" />
      <div class="grid gap-1">
        <p class="font-medium text-destructive">{m.account_privacy_suspended_title()}</p>
        <p class="text-muted-foreground">
          {m.account_privacy_suspended_description({
            when: formatTimestamp(me.processingSuspendedAt),
          })}
        </p>
      </div>
    </div>
  {/if}

  <dl class="grid gap-2 text-sm" data-testid="consent-summary">
    <div class="flex flex-wrap items-baseline justify-between gap-x-3 gap-y-0.5">
      <dt class="text-muted-foreground">{m.account_privacy_terms_label()}</dt>
      <dd class="text-right" data-testid="consent-terms-status">
        <span class="font-medium">{me.termsVersion || m.account_privacy_unversioned()}</span>
        <span class="text-xs text-muted-foreground">
          · {formatTimestamp(me.termsAcceptedAt)}
        </span>
      </dd>
    </div>
    <div class="flex flex-wrap items-baseline justify-between gap-x-3 gap-y-0.5">
      <dt class="text-muted-foreground">{m.account_privacy_policy_label()}</dt>
      <dd class="text-right" data-testid="consent-privacy-status">
        <span class="font-medium">{me.privacyVersion || m.account_privacy_unversioned()}</span>
        <span class="text-xs text-muted-foreground">
          · {formatTimestamp(me.privacyAcceptedAt)}
        </span>
      </dd>
    </div>
  </dl>

  <CollectionSources read={readCollectionNotice} {locale} {timeZone} />

  {#if exportPersonalArchive}
    <div class="flex flex-wrap items-center gap-2">
      <Button
        type="button"
        variant="outline"
        class="roomy:min-h-touch"
        disabled={archiveWorking || archiveTooLong}
        aria-describedby="{uid}-archive-contents"
        data-testid="export-personal-archive"
        onclick={() => void downloadPersonalArchive()}
      >
        <DownloadIcon class="size-4" aria-hidden="true" />
        <span>{archiveWorking ? m.account_working() : m.account_privacy_archive_button()}</span>
      </Button>
    </div>
    <p
      id="{uid}-archive-contents"
      class="text-xs text-muted-foreground"
      data-testid="export-personal-archive-contents"
    >
      {m.account_privacy_archive_contents()}
    </p>
  {/if}
  {#if archiveTooLong && exportPersonalArchive}
    <div class="grid gap-2 rounded-md border p-3 text-sm" data-testid="export-archive-parts">
      <p id="{uid}-archive-parts" class="text-muted-foreground" role="alert">
        {m.account_privacy_archive_too_long()}
      </p>
      <ul class="flex flex-wrap gap-2" aria-labelledby="{uid}-archive-parts">
        {#each archiveSpaces as space (space.id)}
          <li>
            <Button
              type="button"
              variant="outline"
              size="sm"
              class="roomy:min-h-touch"
              disabled={archiveWorking}
              data-testid="export-archive-part"
              onclick={() => void downloadPersonalArchive(space)}
            >
              <DownloadIcon class="size-4" aria-hidden="true" />
              <span>{m.account_privacy_archive_part_button({ space: space.name })}</span>
            </Button>
          </li>
        {/each}
      </ul>
    </div>
  {/if}

  {#if needStepUp && confirmPassword}
    <form
      class="grid gap-2 rounded-md border p-3 text-sm"
      onsubmit={(event) => void confirmAndDownloadArchive(event)}
      data-testid="export-archive-step-up"
    >
      <p class="text-muted-foreground">{m.account_privacy_step_up_hint()}</p>
      <div class="grid gap-1.5">
        <Label for="{uid}-step-up">{m.account_password_current()}</Label>
        <Input
          id="{uid}-step-up"
          type="password"
          bind:value={stepUpPassword}
          autocomplete="current-password"
          required
          class="roomy:h-touch roomy:text-base"
        />
      </div>
      <div class="flex flex-wrap gap-2">
        <Button type="submit" size="sm" class="roomy:min-h-touch" disabled={archiveWorking}>
          {archiveWorking ? m.account_working() : m.account_privacy_step_up_submit()}
        </Button>
        <Button
          type="button"
          variant="ghost"
          size="sm"
          class="roomy:min-h-touch"
          onclick={() => {
            needStepUp = false;
            stepUpPassword = '';
          }}
        >
          {m.shared_cancel()}
        </Button>
      </div>
    </form>
  {/if}

  {#if archiveDone}
    <p
      class="text-xs text-muted-foreground"
      role="status"
      data-testid="export-personal-archive-done"
    >
      {archiveDone}
    </p>
  {/if}
  {#if problem}
    <p class="text-xs text-destructive" role="alert" data-testid="export-personal-data-problem">
      {problem}
    </p>
  {/if}
  {#if signInPrompted && onSignInAgain}
    {#if signInResult && signInResult.organizations.length > 0}
      <!-- One way back for each: the reader knows which provider their account is connected to. -->
      <div class="flex flex-wrap gap-2">
        {#each signInResult.organizations as one (one.orgId)}
          <Button
            type="button"
            variant="outline"
            size="sm"
            class="roomy:min-h-touch"
            disabled={archiveWorking}
            data-testid="export-archive-sign-in-again"
            onclick={() => void signInAgain(one.orgId)}
          >
            {signInResult.organizations.length === 1 &&
            signInResult.unread === 0 &&
            !signInReadFailed
              ? m.password_notice_to_provider()
              : m.account_privacy_archive_sign_in_through({ organization: one.name })}
          </Button>
        {/each}
      </div>
    {/if}
    {#if signInReadFailed || (signInResult && signInResult.unread > 0)}
      {@render unreadProviders(
        signInResult && signInResult.organizations.length > 0
          ? m.account_privacy_archive_providers_some_unread()
          : m.account_privacy_archive_providers_unread(),
      )}
    {:else if signInLoading}
      <p
        class="text-xs text-muted-foreground"
        role="status"
        data-testid="export-archive-providers-loading"
      >
        {m.account_privacy_archive_providers_loading()}
      </p>
    {:else if signInResult?.organizations.length === 0}
      <p
        class="text-xs text-muted-foreground"
        role="status"
        data-testid="export-archive-no-provider"
      >
        {m.account_privacy_archive_no_provider()}
      </p>
    {/if}
  {/if}
</section>
