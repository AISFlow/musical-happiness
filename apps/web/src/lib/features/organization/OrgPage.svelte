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
  import { Button } from '$lib/ui/button/index.js';
  import ConfirmDialog from '$lib/components/confirm/ConfirmDialog.svelte';
  import PersonProfile from '$lib/components/person/PersonProfile.svelte';
  import StepUpDialog from '$lib/components/step-up/StepUpDialog.svelte';
  import { StepUpPrompt } from '$lib/components/step-up/step-up-prompt.svelte.ts';
  import type { Security } from '$lib/state/security.ts';
  import { securityProblem, stepUpAsked } from '$lib/state/security-words.ts';

  import OrgAi from './OrgAi.svelte';
  import OrgEmbeddings from './OrgEmbeddings.svelte';
  import OrgGeoSettings from './OrgGeoSettings.svelte';
  import OrgApiTokens from './OrgApiTokens.svelte';
  import OrgPolicy from './OrgPolicy.svelte';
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

  // Each API token names its owner: looked up, not searched, among the organization's members.
  const membersById = $derived(new Map(admin.members.map((one) => [one.userId, one])));
  const named = (member: OrgMember): string =>
    member.displayName ? `${member.displayName} (@${member.username})` : `@${member.username}`;
</script>

<main
  tabindex="-1"
  class="mx-auto flex min-h-dvh w-full max-w-3xl flex-col gap-6 px-4 py-6 outline-none"
  data-testid="org-page"
>
  <header class="flex items-center gap-2">
    <a
      href={homeHref}
      class="inline-flex size-9 items-center justify-center rounded-md hover:bg-accent"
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
    <p class="text-muted-foreground" role="status">{m.app_loading()}</p>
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

    <OrgWorkspaces {admin} {workspaceHref} />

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

    <section class="flex flex-col gap-3" aria-labelledby="org-members">
      <h2
        id="org-members"
        tabindex="-1"
        class="text-base font-semibold outline-none"
        {@attach (node: HTMLElement) => {
          membersHeading = node;
          return () => {
            membersHeading = null;
          };
        }}
      >
        {m.org_members()}
      </h2>
      <ul class="flex flex-col gap-2" data-testid="org-members">
        {#each admin.members as member (member.userId)}
          <li
            class="flex flex-wrap items-center gap-2 rounded-md border px-3 py-2"
            data-username={member.username}
          >
            <span class="flex min-w-0 flex-1">
              <PersonProfile
                userId={member.userId}
                username={member.username}
                displayName={member.displayName}
                name={member.name}
                {locale}
              />
            </span>
            <span class="text-xs text-muted-foreground">
              {member.role === 'admin' ? m.org_role_admin() : m.org_role_member()}
            </span>
            <Button
              size="sm"
              class="roomy:min-h-touch"
              variant="outline"
              disabled={admin.busy}
              aria-label={member.role === 'admin'
                ? member.userId === meId
                  ? m.org_step_down()
                  : m.org_make_member_named({ name: named(member) })
                : m.org_make_admin_named({ name: named(member) })}
              onclick={() => {
                if (member.userId === meId) stepDownOpen = true;
                else
                  void admin.setRole(member.userId, member.role === 'admin' ? 'member' : 'admin');
              }}
            >
              {member.role === 'admin'
                ? member.userId === meId
                  ? m.org_step_down()
                  : m.org_make_member()
                : m.org_make_admin()}
            </Button>
            {#if meId !== undefined && member.userId !== meId}
              <Button
                size="sm"
                class="roomy:min-h-touch"
                variant="outline"
                disabled={admin.busy}
                aria-label={m.org_remove_member_named({ name: named(member) })}
                onclick={() => {
                  removing = member;
                  removeOpen = true;
                }}
              >
                {m.org_remove_member()}
              </Button>
            {/if}
          </li>
        {/each}
      </ul>
    </section>

    <OrgPolicy {admin} />

    <!-- Read again as a member comes or goes: the plan counts them. -->
    {#key `${admin.orgId}:${String(admin.members.length)}`}
      <OrgUsage
        read={() => admin.usage()}
        requestEdu={(email: string) => admin.requestEduVerification(email, getLocale())}
      />
    {/key}

    {#key admin.orgId}
      <OrgAi
        read={() => admin.aiSettings()}
        save={(change: OrgAiChange) => guarded(() => admin.saveAiSettings(change))}
        test={(input?: OrgAiTestInput) => admin.testAi(input)}
      />
    {/key}

    {#key admin.orgId}
      <OrgEmbeddings
        read={() => admin.embeddingsSettings()}
        save={(change: OrgEmbeddingsChange) => guarded(() => admin.saveEmbeddings(change))}
        test={() => admin.testEmbeddings()}
      />
    {/key}

    {#key admin.orgId}
      <OrgGeoSettings
        read={() => admin.geoSettings()}
        save={(change: OrgGeoChange) => guarded(() => admin.saveGeoSettings(change))}
        remove={() => guarded(() => admin.removeGeoSettings())}
      />
    {/key}

    {#key admin.orgId}
      <OrgApiTokens
        read={() => admin.apiTokens()}
        revoke={(tokenId: string) => admin.revokeApiToken(tokenId)}
        nameOf={(userId: string) => {
          const member = membersById.get(userId);
          return member ? named(member) : m['centerPanel.unknown-user']();
        }}
      />
    {/key}

    <section class="flex flex-col gap-3" aria-labelledby="org-integrations">
      <h2 id="org-integrations" class="text-base font-semibold">{m.org_integrations()}</h2>
      {#if webhooksOpen && webhooksChunk.value}
        {@const OrgWebhooks = webhooksChunk.value}
        {#key admin.orgId}
          <OrgWebhooks
            api={admin.webhooks}
            orgId={admin.orgId}
            workspaces={webhookWorkspaces}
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

    <section class="flex flex-col gap-3" aria-labelledby="org-records">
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
      {#key admin.orgId}
        <OrgDangerZone orgId={admin.orgId} {security} {guarded} {onDeleted} />
      {/key}
    {/if}
  {/if}
</main>

{#if security && confirmPassword}
  {@const calls = security}
  <StepUpDialog
    prompt={stepUp}
    ways={async () => (await calls()).stepUpState()}
    onPassword={confirmPassword}
    onPasskey={async () => (await calls()).stepUpWithPasskey()}
    describe={securityProblem}
  />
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
