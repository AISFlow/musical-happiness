<!--
  Above the app, for an administrator of organizations that wait to be deleted
  (`Account.orgDeletionsWaiting`): when each is removed for good, and a button that
  takes the asking back, after a step-up of the session where the server asks for
  one (`StepUpDialog.svelte`). An organization that takes no password asks for a
  session made through its provider: the reader is sent there, and takes it back on
  coming back. Taken back, the app starts again, the organization's workspaces open
  as before. Fetched as its own chunk, only where some wait.
-->
<script lang="ts">
  import StepUpDialog from '$lib/components/step-up/StepUpDialog.svelte';
  import { StepUpPrompt } from '$lib/components/step-up/step-up-prompt.svelte.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { OrgDeletion, Security } from '$lib/state/security.ts';
  import { ssoOrgOf } from '$lib/state/problems.ts';
  import { securityProblem, stepUpAsked } from '$lib/state/security-words.ts';
  import { Button } from '$lib/ui/button/index.js';

  interface Props {
    waiting: readonly OrgDeletion[];
    locale: string;
    security: () => Promise<Security>;
    /** Does it; a session that is over is told, and passed on. */
    signedIn: <T>(doing: () => Promise<T>) => Promise<T>;
    /** Shows the account's password again, to step up. */
    confirmPassword: (password: string) => Promise<void>;
    /** A deletion was taken back. */
    onCancelled: () => void;
    /** Sends the browser through the organization's provider, to come back here. */
    onProvider: (orgId: string) => Promise<void>;
    /** A pane covers the app: the banner is not reached. */
    inert?: boolean;
  }

  let {
    waiting,
    locale,
    security,
    signedIn,
    confirmPassword,
    onCancelled,
    onProvider,
    inert = false,
  }: Props = $props();

  const prompt = new StepUpPrompt();
  const dates = $derived(new Intl.DateTimeFormat(locale, { dateStyle: 'long' }));
  let working = $state(false);
  let problem = $state('');

  async function cancel(orgId: string): Promise<void> {
    if (working) return;
    working = true;
    problem = '';
    try {
      const calls = await security();
      await signedIn(() => prompt.retrying(() => calls.cancelOrgDeletion(orgId), stepUpAsked));
      onCancelled();
    } catch (error) {
      // An organization that takes no password asks for a session made through its
      // provider: there, then back here to take it back.
      const provider = ssoOrgOf(error);
      if (provider === undefined) {
        problem = securityProblem(error);
        return;
      }
      try {
        await onProvider(provider);
      } catch (failed) {
        problem = securityProblem(failed);
      }
    } finally {
      working = false;
    }
  }
</script>

<section
  aria-label={m.org_deletion_banner_label()}
  data-testid="org-deletion-banner"
  inert={inert || undefined}
  class="shrink-0 border-b bg-muted/60 px-4 py-2.5 text-sm"
>
  <ul class="grid gap-2">
    {#each waiting as one (one.orgId)}
      <li class="flex flex-wrap items-center justify-between gap-x-4 gap-y-2">
        <p class="min-w-0 flex-1 font-medium text-foreground">
          {m.org_deletion_banner({
            name: one.name,
            date: one.scheduled ? dates.format(one.scheduled.purgeAfter) : '',
          })}
        </p>
        <Button
          type="button"
          size="sm"
          class="shrink-0 roomy:min-h-touch"
          disabled={working}
          data-testid="org-deletion-cancel"
          onclick={() => void cancel(one.orgId)}
        >
          {m.org_deletion_cancel()}
        </Button>
      </li>
    {/each}
  </ul>
  {#if problem}
    <p class="text-xs text-destructive" role="alert" data-testid="org-deletion-problem">
      {problem}
    </p>
  {/if}
</section>

<StepUpDialog
  {prompt}
  ways={async () => (await security()).stepUpState()}
  onPassword={confirmPassword}
  onPasskey={() => signedIn(async () => (await security()).stepUpWithPasskey())}
  describe={securityProblem}
/>
