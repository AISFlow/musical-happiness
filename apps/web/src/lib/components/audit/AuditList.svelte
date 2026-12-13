<!--
  Records of an audit log, the newest first: who did what, to what and whom,
  and when. A person is named "display name (@login)"; one whose account is
  gone as such. A board the reader does not see is "a board", not its title.
  An identity a provider's move tied is told under its record.
-->
<script lang="ts">
  import DownloadIcon from '@lucide/svelte/icons/download';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import type {
    AuditAction,
    AuditPerson,
    AuditRecord,
    AuditSettingChange,
  } from '$lib/logic/audit.ts';
  import { Button } from '$lib/ui/button/index.js';

  interface Props {
    records: readonly AuditRecord[];
    locale: string;
    /** Omitted in the app: the reader's zone. A fixed zone is useful for examples. */
    timeZone?: string;
    testId?: string;
    /** Present when the organization's plan allows streaming the audit log as JSON Lines. */
    onExport?: () => Promise<'ok' | 'plan_limit' | 'failed'>;
  }

  let { records, locale, timeZone, testId = 'audit-list', onExport }: Props = $props();
  let exporting = $state(false);
  let exportProblem = $state('');

  async function runExport(): Promise<void> {
    if (!onExport || exporting) return;
    exporting = true;
    exportProblem = '';
    try {
      const outcome = await onExport();
      if (outcome === 'plan_limit') exportProblem = m.audit_export_plan_limit();
      else if (outcome === 'failed') exportProblem = m.audit_export_failed();
    } catch {
      exportProblem = m.audit_export_failed();
    } finally {
      exporting = false;
    }
  }

  function named(person: AuditPerson | null): string {
    // An account that was deleted keeps its records, under no name.
    if (!person || person.username === '') return m.people_deleted_user();
    return person.displayName
      ? `${person.displayName} (@${person.username})`
      : `@${person.username}`;
  }

  /** Localized label for every typed setting change code. */
  const changeLabels: Record<AuditSettingChange, () => string> = {
    enabled: m.audit_ai_enabled,
    provider: m.audit_ai_provider,
    base_url: m.audit_ai_base_url,
    opencode_plan: m.audit_ai_opencode_plan,
    model: m.audit_ai_model,
    endpoint: m.audit_embeddings_endpoint,
    private_only: m.audit_embeddings_private_only,
    key_set: m.audit_ai_key_set,
    key_cleared: m.audit_ai_key_cleared,
    deleted: m.audit_geo_deleted,
  };

  /** Embeddings localize `provider` separately from AI assistant providers. */
  const embeddingOverrides: Partial<Record<AuditSettingChange, () => string>> = {
    provider: m.audit_embeddings_provider,
  };

  function labelFor(
    map: Readonly<Partial<Record<AuditSettingChange, () => string>>> | undefined,
    change: AuditSettingChange,
  ): (() => string) | undefined {
    return map && Object.hasOwn(map, change) ? map[change] : undefined;
  }

  /** Formats the typed setting changes in order for the active locale, skipping unknown codes. */
  function formatChanges(
    list: readonly AuditSettingChange[],
    overrides?: Partial<Record<AuditSettingChange, () => string>>,
  ): string {
    return list
      .flatMap((change) => {
        const label = labelFor(overrides, change) ?? labelFor(changeLabels, change);
        return label ? [label()] : [];
      })
      .join(', ');
  }

  /** What a record of an action that names its actor alone says. */
  const actorOnly = {
    org_admin_joined: m.audit_org_admin_joined,
    org_admin_left: m.audit_org_admin_left,
    public_links_disabled: m.audit_public_links_disabled,
    public_links_enabled: m.audit_public_links_enabled,
    oidc_provider_configured: m.audit_oidc_configured,
    oidc_provider_removed: m.audit_oidc_removed,
    sso_required: m.audit_sso_required,
    sso_released: m.audit_sso_released,
    oidc_provider_pending_saved: m.audit_oidc_pending_saved,
    oidc_provider_pending_applied: m.audit_oidc_pending_applied,
    oidc_provider_pending_discarded: m.audit_oidc_pending_discarded,
    copy_out_disabled: m.audit_copy_out_disabled,
    copy_out_enabled: m.audit_copy_out_enabled,
    api_tokens_enabled: m.audit_api_tokens_enabled,
    api_tokens_disabled: m.audit_api_tokens_disabled,
    org_audit_exported: m.audit_org_audit_exported,
    edu_verified: m.audit_edu_verified,
    form_badge_hidden: m.audit_form_badge_hidden,
    form_badge_shown: m.audit_form_badge_shown,
    org_deletion_scheduled: m.audit_org_deletion_scheduled,
    org_deletion_cancelled: m.audit_org_deletion_cancelled,
    passkey_required: m.audit_passkey_required,
    passkey_released: m.audit_passkey_released,
  } satisfies Partial<Record<AuditAction, (inputs: { actor: string }) => string>>;

  function isActorOnly(action: AuditAction): action is keyof typeof actorOnly {
    return action in actorOnly;
  }

  function said(record: AuditRecord): string {
    const actor =
      record.actor.kind === 'person'
        ? named(record.actor)
        : record.actor.kind === 'server'
          ? m.audit_server()
          : m.audit_server_operator();
    const issuer = record.issuer ?? '';
    const subject = named(record.subject);
    const board = record.targetName ?? m.audit_a_board();
    const workspace = record.targetName ?? '';
    if (isActorOnly(record.action)) return actorOnly[record.action]({ actor });
    switch (record.action) {
      case 'self_added_to_container':
        return m.audit_self_added_to_board({ actor, board });
      case 'added_to_container':
        return m.audit_added_to_board({ actor, subject, board });
      case 'org_admin_revoked':
        return m.audit_org_admin_revoked({ actor, subject });
      case 'org_admin_granted':
        return m.audit_org_admin_granted({ actor, subject });
      case 'org_admin_removed':
        return m.audit_org_admin_removed({ actor, subject });
      case 'org_member_removed':
        return m.audit_org_member_removed({ actor, subject });
      case 'workspace_created':
        return m.audit_workspace_created({ actor, workspace });
      case 'workspace_renamed':
        return m.audit_workspace_renamed({ actor, workspace });
      case 'workspace_deleted':
        return m.audit_workspace_deleted({ actor, workspace });
      case 'workspace_restored':
        return m.audit_workspace_restored({ actor, workspace });
      case 'password_reset_link_made':
        return m.audit_password_reset_link_made({ actor, subject });
      case 'password_set_by_operator':
        return m.audit_password_set_by_operator({ actor, subject });
      case 'oidc_former_provider_kept':
        return m.audit_oidc_former_kept({ actor, issuer });
      case 'oidc_former_provider_ended':
        return m.audit_oidc_former_ended({ actor, issuer });
      case 'oidc_former_provider_lapsed':
        return m.audit_oidc_former_lapsed({ issuer });
      case 'oidc_identity_bound':
        return m.audit_oidc_identity_bound({ actor, issuer });
      case 'oidc_identity_carried_over':
        return m.audit_oidc_identity_carried_over({ actor, issuer });
      case 'email_verified_by_operator':
        return m.audit_email_verified_by_operator({ actor, subject });
      case 'container_copied_out':
        return m.audit_container_copied_out({ actor, board });
      case 'api_token_revoked':
        return m.audit_api_token_revoked({ actor, subject, prefix: record.tokenPrefix ?? '' });
      case 'org_ai_updated':
        return m.audit_org_ai_updated({ actor, changes: formatChanges(record.changes) });
      case 'org_embeddings_updated':
        return m.audit_org_embeddings_updated({
          actor,
          changes: formatChanges(record.changes, embeddingOverrides),
        });
      case 'org_geo_updated':
        return m.audit_org_geo_updated({ actor, changes: formatChanges(record.changes) });
    }
  }

  const when = $derived(
    new Intl.DateTimeFormat(locale, { dateStyle: 'medium', timeStyle: 'short', timeZone }),
  );
</script>

{#if onExport}
  <div class="flex flex-wrap items-center gap-2">
    <Button
      type="button"
      size="sm"
      variant="outline"
      class="roomy:min-h-touch"
      disabled={exporting}
      data-testid="org-audit-export"
      onclick={() => void runExport()}
    >
      <DownloadIcon class="size-3.5" aria-hidden="true" />
      <span>{exporting ? m.audit_exporting() : m.audit_export()}</span>
    </Button>
    {#if exportProblem}
      <p class="text-xs text-destructive" role="alert" data-testid="org-audit-export-problem">
        {exportProblem}
      </p>
    {/if}
  </div>
{/if}

{#if records.length === 0}
  <p class="text-sm text-muted-foreground" data-testid={testId}>{m.audit_none()}</p>
{:else}
  <ol class="flex flex-col gap-2" data-testid={testId}>
    {#each records as record (record.id)}
      <li class="flex flex-col gap-0.5 rounded-md border px-3 py-2" data-action={record.action}>
        <span class="text-sm">{said(record)}</span>
        {#if record.identity}
          <span class="text-xs break-all" data-testid="audit-identity">
            {m.audit_identity({ identity: record.identity })}
          </span>
        {/if}
        <time
          class="text-xs text-muted-foreground"
          datetime={new Date(record.createdAt).toISOString()}
        >
          {when.format(record.createdAt)}
        </time>
      </li>
    {/each}
  </ol>
{/if}
