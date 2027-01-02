<!--
  Who the selected user is (`SubjectActionPanel.svelte`): names and badges, the dates and
  consents of the account, and the organizations it shares, each with a button that gives
  its identifier to the release of its SSO.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { OperatorUserSummary } from '$lib/state/backend.ts';
  import { Badge } from '$lib/ui/badge/index.js';
  import { Button } from '$lib/ui/button/index.js';

  import { formatOperatorTimestamp } from './operator-export.ts';

  interface Props {
    user: OperatorUserSummary;
    locale: string;
    timeZone: string;
    isSuspended: boolean;
    isVerified: boolean;
    /** The identifier of the heading, which names the section. */
    headingId: string;
    onUseOrganization: (orgId: string) => void;
  }

  let { user, locale, timeZone, isSuspended, isVerified, headingId, onUseOrganization }: Props =
    $props();
</script>

<div class="flex flex-wrap items-start justify-between gap-2">
  <div class="grid min-w-0 gap-0.5">
    <h3 id={headingId} class="truncate text-base font-semibold">
      {user.displayName} <span class="font-normal text-muted-foreground">@{user.username}</span>
    </h3>
    <p class="truncate text-sm text-muted-foreground">{user.email}</p>
    <p class="font-mono text-xs text-muted-foreground">{user.id}</p>
  </div>
  <div class="flex flex-wrap gap-1.5">
    {#if user.isAdmin}
      <Badge variant="default">{m.operator_badge_admin()}</Badge>
    {/if}
    {#if isSuspended}
      <Badge variant="destructive" data-testid="subject-suspended-badge">
        {m.operator_badge_suspended()}
      </Badge>
    {/if}
    <Badge variant={isVerified ? 'secondary' : 'outline'} data-testid="subject-verified-badge">
      {isVerified ? m.operator_badge_verified() : m.operator_badge_unverified()}
    </Badge>
  </div>
</div>

<dl class="grid gap-2 border-y py-3 text-xs sm:grid-cols-2">
  <div>
    <dt class="text-muted-foreground">{m.operator_subject_created()}</dt>
    <dd class="font-medium">
      {formatOperatorTimestamp(user.createdAt, locale, timeZone, m.operator_never())}
    </dd>
  </div>
  <div>
    <dt class="text-muted-foreground">{m.operator_subject_consents()}</dt>
    <dd class="font-medium">
      {m.operator_subject_consents_value({
        terms: user.termsVersion || m.operator_none(),
        privacy: user.privacyVersion || m.operator_none(),
      })}
    </dd>
  </div>
  {#if isSuspended}
    <div class="sm:col-span-2">
      <dt class="text-destructive">{m.operator_subject_suspended_at()}</dt>
      <dd class="font-medium">
        {formatOperatorTimestamp(user.processingSuspendedAt, locale, timeZone, m.operator_never())}
        {#if user.processingSuspendedReason}
          · {user.processingSuspendedReason}
        {/if}
      </dd>
    </div>
  {/if}
  {#if user.deletedAt !== null && user.deletedAt !== undefined}
    <div class="sm:col-span-2">
      <dt class="text-destructive">{m.operator_subject_pending_deletion()}</dt>
      <dd class="font-medium">
        {formatOperatorTimestamp(user.deleteAfter, locale, timeZone, m.operator_never())}
      </dd>
    </div>
  {/if}
</dl>

{#if user.sharedOrganizations.length > 0}
  <div class="grid gap-2">
    <h4 class="text-xs font-semibold text-muted-foreground uppercase">
      {m.operator_subject_shared_orgs()}
    </h4>
    <ul class="grid gap-1.5 text-xs">
      {#each user.sharedOrganizations as org (org.orgId)}
        <li class="flex flex-wrap items-center justify-between gap-2 rounded-md border px-3 py-2">
          <div class="min-w-0">
            <p class="truncate font-medium">{org.name} ({org.role})</p>
            <p class="truncate font-mono text-muted-foreground">{org.orgId}</p>
          </div>
          <Button
            type="button"
            size="sm"
            variant="outline"
            class="roomy:min-h-touch"
            onclick={() => {
              onUseOrganization(org.orgId);
            }}
          >
            {m.operator_use_org_id()}
          </Button>
        </li>
      {/each}
    </ul>
  </div>
{/if}
