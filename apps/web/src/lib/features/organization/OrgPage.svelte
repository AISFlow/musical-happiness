<!--
  The organization screen (`/org/<organization>`), for its administrators
  only: the workspaces (`OrgWorkspaces.svelte`), its single sign-on
  (`OrgSso.svelte`, one line until it is set up), the members and their roles,
  its policies (`OrgPolicy.svelte`: its name, and the switches of the public
  links, of copying out and, while it takes its single sign-on alone, of
  personal API tokens), its AI assistant (`OrgAi.svelte`), the embeddings of its
  search (`OrgEmbeddings.svelte`), the map service of its
  trips (`OrgGeoSettings.svelte`), the members'
  tokens that reach it (`OrgApiTokens.svelte`), its plan and what it used
  (`OrgUsage.svelte`), its integrations (the webhooks,
  `webhooks/OrgWebhooks.svelte`, fetched when they are opened), what was
  done to the organization, and its danger zone (`OrgDangerZone.svelte`, fetched as
  the screen is read: requiring passkeys, and deleting the organization). Changing
  the secrets of its sign-on, assistant or map service, where the server asks the
  session to step up first, asks the reader for that (`StepUpDialog.svelte`) and
  goes on.
  An administrator manages here; what is in a workspace they read by joining
  it. A refused change is told in a line at the top; the lists show what the
  server has.

  An organization that takes its single sign-on alone, read with a session
  made another way, shows what the app gives it for that (`closed`): the
  way to that sign-in is the app's, not this screen's.
-->
<script module lang="ts">
  import { LazyChunk } from '$lib/chunk-reload.svelte.ts';

  const webhooksChunk = new LazyChunk(() => import('./webhooks/OrgWebhooks.svelte'));
  const dangerChunk = new LazyChunk(() => import('./OrgDangerZone.svelte'));
  const stepUpDialogChunk = new LazyChunk(
    () => import('$lib/components/step-up/StepUpDialog.svelte'),
  );
</script>

<script lang="ts">
  import ArrowLeftIcon from '@lucide/svelte/icons/arrow-left';
  import type { Snippet } from 'svelte';

  import AuditList from '$lib/components/audit/AuditList.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { getLocale } from '$lib/i18n/paraglide/runtime.js';
  import { nameWindow } from '$lib/layout/window-title.svelte.ts';
  import { saveBlob } from '$lib/save.ts';
  import { isBackendError } from '$lib/state/backend.ts';
  import type { OrgAdmin, OrgRefusal } from '$lib/state/org-admin.svelte.ts';
  import type { OrgAiChange, OrgAiTestInput } from '$lib/state/assistant.ts';
  import type { OrgEmbeddingsChange } from '$lib/state/org-embeddings.ts';
  import type { OrgGeoChange } from '$lib/state/trip-types.ts';
  import { safeOidcAuthorizationUrl, type OidcSettings } from '$lib/state/oidc.ts';
  import type { OrgMember } from '$lib/state/organization.ts';
  import type { PlanQuoteRequest } from '$lib/state/plan-types.ts';
  import { Button } from '$lib/ui/button/index.js';
  import ConfirmDialog from '$lib/components/confirm/ConfirmDialog.svelte';
  import LazyDialog from '$lib/components/lazy-dialog/LazyDialog.svelte';
  import { StepUpPrompt } from '$lib/components/step-up/step-up-prompt.svelte.ts';
  import type { Security } from '$lib/state/security.ts';
  import { securityProblem, stepUpAsked } from '$lib/state/security-words.ts';

  import './org-page.css';

  import OrgAi from './OrgAi.svelte';
  import OrgEmbeddings from './OrgEmbeddings.svelte';
  import OrgGeoSettings from './OrgGeoSettings.svelte';
  import OrgApiTokens from './OrgApiTokens.svelte';
  import OrgMembers from './OrgMembers.svelte';
  import OrgPolicy from './OrgPolicy.svelte';
  import OrgSettingsNav from './OrgSettingsNav.svelte';
  import OrgWorkspaces from './OrgWorkspaces.svelte';
  import OrgSso from './OrgSso.svelte';
  import OrgUsage from './OrgUsage.svelte';

  interface Props {
    admin: OrgAdmin;
    locale: string;
    /** The reader: stepping down from administering the organization is asked first. */
    meId: string | undefined;
    homeHref: string;
    workspaceHref: (workspaceId: string) => string;
    onSsoSignIn: () => Promise<void>;
    /** The address, with its origin, that leads the organization's people to its single sign-on. */
    ssoSignInAddress?: string;
    /** What is shown of an organization this session does not open. */
    closed?: Snippet;
    /** Passkeys, the step-up and deleting (`Account.security`); no danger zone without them. */
    security?: (() => Promise<Security>) | undefined;
    /** Shows the account's password again, to step up. */
    confirmPassword?: ((password: string) => Promise<void>) | undefined;
    /** The organization waits to be deleted now. */
    onDeleted?: () => void;
  }

  let {
    admin,
    locale,
    meId,
    homeHref,
    workspaceHref,
    closed,
    onSsoSignIn,
    ssoSignInAddress,
    security,
    confirmPassword,
    onDeleted = () => undefined,
  }: Props = $props();

  const stepUp = new StepUpPrompt();

  /** Does it; where the server asks the session to step up first, asks the reader for that. */
  function guarded<T>(action: () => Promise<T>): Promise<T> {
    return security && confirmPassword ? stepUp.retrying(action, stepUpAsked) : action();
  }

  $effect(() => {
    if (security && admin.status === 'ready') dangerChunk.ensure();
  });

  nameWindow(() => [
    admin.status === 'ready' ? admin.organization?.name : undefined,
    m.org_title(),
  ]);

  const REFUSALS: Record<OrgRefusal, () => string> = {
    name_taken: m.org_refused_name_taken,
    default_workspace: m.org_refused_default_workspace,
    last_org_admin: m.org_refused_last_admin,
    cannot_remove_self: m.org_refused_cannot_remove_self,
    last_instance_admin: m.org_refused_last_instance_admin,
    sole_org_admin: m.org_refused_sole_org_admin,
    alone_in_organization: m.org_refused_alone_in_organization,
    not_found: m.org_refused_not_found,
    failed: m.org_refused_failed,
  };

  let stepDownOpen = $state(false);
  /**
   * The screen of an organization whose webhooks were opened, by a press: they are
   * fetched the first time they are. Each switch of organization makes a new
   * screen, which has them closed and takes no focus to them, coming back too.
   */
  let webhooksOpenFor = $state.raw<OrgAdmin | undefined>(undefined);
  const webhooksOpen = $derived(webhooksOpenFor === admin);
  /** The organization's workspaces, for its webhooks: one in the trash names its endpoints. */
  const webhookWorkspaces = $derived(
    admin.workspaces.map((one) => ({
      id: one.id,
      name: one.name,
      inTrash: one.deletedAt !== undefined,
    })),
  );
  let removing = $state.raw<OrgMember | undefined>(undefined);
  let removeOpen = $state(false);
  let membersHeading: HTMLElement | null = null;

  /** Sends the browser to sign in through the pending settings; it comes back to this page. */
  async function tryPending(): Promise<void> {
    location.assign(safeOidcAuthorizationUrl(await admin.startOidcTrial()));
  }

  /**
   * Downloads the audit log, saves it, then reads the records again: a read that fails
   * is said by the records (`recordsStale`), not as an export that failed.
   */
  async function exportAudit(): Promise<'ok' | 'plan_limit' | 'failed'> {
    try {
      const { bytes, name } = await admin.exportAudit();
      saveBlob(bytes, name);
    } catch (error) {
      return isBackendError(error) && error.reason === 'plan_limit' ? 'plan_limit' : 'failed';
    }
    await admin.reloadRecords();
    return 'ok';
  }

  const named = (member: OrgMember): string =>
    member.displayName ? `${member.displayName} (@${member.username})` : `@${member.username}`;
</script>

<main
  tabindex="-1"
  class="org-page mx-auto flex min-h-[calc(100dvh-var(--safe-top))] w-full flex-col gap-6 px-4 pt-6 pb-[calc(1.5rem+var(--safe-bottom))] outline-none sm:px-6"
  data-testid="org-page"
>
  <header class="flex items-center gap-2 border-b pb-4">
    <a
      href={homeHref}
      class="inline-flex size-9 items-center justify-center rounded-md hover:bg-accent roomy:size-touch"
      aria-label={m.org_back()}
      data-testid="org-back"
    >
      <ArrowLeftIcon class="size-5" aria-hidden="true" />
    </a>
    <div class="min-w-0">
      <h1 class="truncate text-xl font-semibold tracking-tight">{m.org_title()}</h1>
      {#if admin.organization?.name}
        <p class="truncate text-sm text-muted-foreground">{admin.organization.name}</p>
      {/if}
    </div>
  </header>

  {#if admin.status === 'loading'}
    <div class="org-skeleton-layout" role="status" data-testid="org-skeleton">
      <span class="sr-only">{m.app_loading()}</span>
      <div class="flex flex-col gap-2" aria-hidden="true">
        {#each [0, 1, 2, 3, 4] as slot (slot)}
          <div class="h-8 w-full animate-pulse rounded-md bg-muted"></div>
        {/each}
      </div>
      <div class="flex max-w-3xl flex-col gap-5" aria-hidden="true">
        {#each [0, 1, 2] as slot (slot)}
          <div class="grid animate-pulse gap-3 border-t pt-4 first:border-t-0 first:pt-0">
            <div class="h-5 w-40 rounded bg-muted"></div>
            <div class="h-12 w-full rounded-md bg-muted/60"></div>
          </div>
        {/each}
      </div>
    </div>
  {:else if admin.status === 'missing'}
    <!-- Not theirs to administer: never, or no longer (stepped down, or made a member). -->
    <p class="text-muted-foreground" role="alert" data-testid="org-missing">{m.org_missing()}</p>
  {:else if admin.status === 'sso' && closed}
    {@render closed()}
  {:else if admin.status === 'failed' || admin.status === 'sso'}
    <div>
      <p class="text-muted-foreground" role="alert">{m.app_problem_load()}</p>
      <Button class="mt-4 roomy:min-h-touch" onclick={() => void admin.load()}>
        {m.app_retry()}
      </Button>
    </div>
  {:else}
    {#if admin.refusal}
      <p
        class="rounded-md border border-destructive/50 px-3 py-2 text-sm"
        role="alert"
        data-testid="org-refusal"
      >
        {REFUSALS[admin.refusal]()}
      </p>
    {/if}

    <div class="org-layout">
      <OrgSettingsNav showDanger={Boolean(security && dangerChunk.value)} />

      <div class="org-sections">
        <div id="org-sec-workspaces" class="org-section">
          <OrgWorkspaces {admin} {workspaceHref} />
        </div>

        <div id="org-sec-sso" class="org-section">
          {#key admin.orgId}
            <OrgSso
              read={() => admin.oidcProvider()}
              save={(settings: OidcSettings) => guarded(() => admin.saveOidcProvider(settings))}
              remove={() => guarded(() => admin.deleteOidcProvider())}
              onSignIn={onSsoSignIn}
              discard={() => admin.discardOidcPending()}
              endFormer={(createdAt: number) => admin.endOidcFormer(createdAt)}
              onTry={tryPending}
              signInAddress={ssoSignInAddress}
              domains={{
                read: () => admin.oidcDomains(),
                claim: (domain: string) => admin.claimOidcDomain(domain),
                verify: (domainId: string) => admin.verifyOidcDomain(domainId),
                remove: (domainId: string) => admin.deleteOidcDomain(domainId),
              }}
            />
          {/key}
        </div>

        <div id="org-sec-members" class="org-section">
          {#key admin.orgId}
            <OrgMembers
              {admin}
              {locale}
              {meId}
              onHeading={(node: HTMLElement | null) => (membersHeading = node)}
              onStepDown={() => (stepDownOpen = true)}
              onRemove={(member: OrgMember) => {
                removing = member;
                removeOpen = true;
              }}
            />
          {/key}
        </div>

        <div id="org-sec-policy" class="org-section">
          <OrgPolicy {admin} />
        </div>

        <!-- Refresh in place on full reload or member removal without remounting form/calculator state. -->
        <div id="org-sec-usage" class="org-section">
          {#key admin.orgId}
            <OrgUsage
              read={() => admin.usage()}
              quote={(request: PlanQuoteRequest) => admin.quotePlan(request)}
              requestEdu={(email: string) => admin.requestEduVerification(email, getLocale())}
              refreshKey={admin.usageRevision}
            />
          {/key}
        </div>

        <div id="org-sec-ai" class="org-section">
          {#key admin.orgId}
            <OrgAi
              read={() => admin.aiSettings()}
              save={(change: OrgAiChange) => guarded(() => admin.saveAiSettings(change))}
              test={(input?: OrgAiTestInput) => admin.testAi(input)}
            />
          {/key}
        </div>

        <div id="org-sec-embeddings" class="org-section">
          {#key admin.orgId}
            <OrgEmbeddings
              read={() => admin.embeddingsSettings()}
              save={(change: OrgEmbeddingsChange) => guarded(() => admin.saveEmbeddings(change))}
              test={() => admin.testEmbeddings()}
            />
          {/key}
        </div>

        <div id="org-sec-geo" class="org-section">
          {#key admin.orgId}
            <OrgGeoSettings
              read={() => admin.geoSettings()}
              save={(change: OrgGeoChange) => guarded(() => admin.saveGeoSettings(change))}
              remove={() => guarded(() => admin.removeGeoSettings())}
            />
          {/key}
        </div>

        <div id="org-sec-tokens" class="org-section">
          {#key admin.orgId}
            <OrgApiTokens
              read={() => admin.apiTokens()}
              revoke={(tokenId: string) => admin.revokeApiToken(tokenId)}
            />
          {/key}
        </div>

        <section
          id="org-sec-integrations"
          class="org-section flex flex-col gap-3"
          aria-labelledby="org-integrations"
        >
          <h2 id="org-integrations" class="text-base font-semibold">{m.org_integrations()}</h2>
          {#if webhooksOpen && webhooksChunk.value}
            {@const OrgWebhooks = webhooksChunk.value}
            {#key admin.orgId}
              <OrgWebhooks
                api={admin.webhooks}
                orgId={admin.orgId}
                workspaces={webhookWorkspaces}
                guard={guarded}
                focusOnMount
              />
            {/key}
          {:else if webhooksOpen && webhooksChunk.failed}
            <div class="flex items-center gap-3">
              <p class="min-w-0 flex-1 text-sm" role="alert">{m.app_problem_load()}</p>
              <Button
                variant="outline"
                class="roomy:min-h-touch"
                onclick={() => {
                  webhooksChunk.retry();
                }}
              >
                {m.app_retry()}
              </Button>
            </div>
          {:else}
            <Button
              variant="outline"
              class="self-start roomy:min-h-touch"
              aria-expanded={webhooksOpen}
              aria-busy={webhooksOpen}
              onpointerenter={() => {
                webhooksChunk.prefetch();
              }}
              onfocus={() => {
                webhooksChunk.prefetch();
              }}
              onclick={() => {
                webhooksOpenFor = admin;
                webhooksChunk.ensure();
              }}
              data-testid="org-webhooks-open"
            >
              {webhooksOpen ? m.app_loading() : m.org_webhooks_open()}
            </Button>
          {/if}
        </section>

        <section
          id="org-sec-records"
          class="org-section flex flex-col gap-3"
          aria-labelledby="org-records"
        >
          <h2 id="org-records" class="text-base font-semibold">{m.org_records()}</h2>
          {#if admin.recordsStale}
            <div class="flex items-center gap-3">
              <p class="min-w-0 flex-1 text-sm" role="alert">{m.app_problem_load()}</p>
              <Button
                variant="outline"
                class="roomy:min-h-touch"
                onclick={() => void admin.reloadRecords()}
              >
                {m.app_retry()}
              </Button>
            </div>
          {/if}
          <AuditList
            records={admin.records}
            {locale}
            testId="org-records"
            onExport={admin.canExportAuditLog ? exportAudit : undefined}
          />
        </section>

        {#if security && dangerChunk.value}
          {@const OrgDangerZone = dangerChunk.value}
          <div id="org-sec-danger" class="org-section org-section-danger">
            {#key admin.orgId}
              <OrgDangerZone orgId={admin.orgId} {security} {guarded} {onDeleted} />
            {/key}
          </div>
        {/if}
      </div>
    </div>
  {/if}
</main>

{#if security && confirmPassword}
  {@const calls = security}
  {@const confirm = confirmPassword}
  <LazyDialog
    chunk={stepUpDialogChunk}
    bind:open={
      () => stepUp.open,
      (now: boolean) => {
        if (!now) stepUp.closed();
      }
    }
  >
    {#snippet children(StepUpDialog)}
      <StepUpDialog
        prompt={stepUp}
        ways={async () => (await calls()).stepUpState()}
        onPassword={confirm}
        onPasskey={async () => (await calls()).stepUpWithPasskey()}
        describe={securityProblem}
      />
    {/snippet}
  </LazyDialog>
{/if}

<ConfirmDialog
  bind:open={stepDownOpen}
  title={m.org_step_down_title()}
  description={m.org_step_down_info()}
  confirmLabel={m.org_step_down()}
  destructive
  onConfirm={() => {
    if (meId) void admin.setRole(meId, 'member');
  }}
/>

<ConfirmDialog
  bind:open={removeOpen}
  title={m.org_remove_member_title({ name: removing ? named(removing) : '' })}
  description={m.org_remove_member_info()}
  confirmLabel={m.org_remove_member()}
  destructive
  focusAfter={() => membersHeading}
  onConfirm={() => {
    if (removing) void admin.removeMember(removing.userId);
  }}
/>
