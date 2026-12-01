<!--
  Organization administration route (`/org/<orgId>`): wires `OrgAdmin`,
  `OrgPage`, and the `SsoRequired` fallback when the session is closed to it.
-->
<script lang="ts" module>
  import { LazyChunk } from '$lib/chunk-reload.svelte.ts';

  const orgPageChunk = new LazyChunk(() => import('$lib/features/organization/OrgPage.svelte'));
</script>

<script lang="ts">
  import SsoRequired from '$lib/features/account/SsoRequired.svelte';
  import type { Workspace, WorkspaceInfo } from '$lib/state/index.ts';
  import { OrgAdmin } from '$lib/state/org-admin.svelte.ts';
  import { organizationNames } from '$lib/state/organization-names.svelte.ts';
  import type { Organizations } from '$lib/state/organization.ts';

  import LazyView from './LazyView.svelte';
  import NotFound from './NotFound.svelte';
  import type { Router } from './router.svelte.ts';

  interface Props {
    workspace: Workspace;
    organizations: Organizations | undefined;
    orgId: string;
    router: Router;
    openWorkspaces: readonly (WorkspaceInfo & { href: string })[];
    onSso: (orgId: string) => Promise<void>;
    onOpenLinked: () => void;
  }

  let { workspace, organizations, orgId, router, openWorkspaces, onSso, onOpenLinked }: Props =
    $props();

  /** The workspace, told what the screen changed; a new name too, for the names the app shows. */
  const orgAdmin = $derived(
    organizations
      ? new OrgAdmin(organizations, orgId, {
          report: (action, error) => {
            workspace.report(action, error);
          },
          evictWorkspace: (workspaceId) => {
            workspace.evictWorkspace(workspaceId);
          },
          evictOrg: (id) => {
            workspace.evictOrg(id);
          },
          reloadWorkspaces: () => workspace.reloadWorkspaces(),
          renamedOrganization: (id, name) => {
            organizationNames(workspace).renamed(id, name);
          },
        })
      : undefined,
  );

  $effect(() => {
    if (workspace.status === 'ready') void orgAdmin?.load();
  });
</script>

{#if orgAdmin}
  {@const currentAdmin = orgAdmin}
  {@const closedOrgId = currentAdmin.orgId}
  <LazyView chunk={orgPageChunk} fullPage>
    {#snippet children(OrgPage)}
      <OrgPage
        admin={currentAdmin}
        onSsoSignIn={() => onSso(closedOrgId)}
        ssoSignInAddress={`${location.origin}${router.href({}).replace(/\/$/, '')}/login?${new URLSearchParams({ org: closedOrgId })}`}
        locale={workspace.locale}
        meId={workspace.me?.id}
        homeHref={router.href({})}
        workspaceHref={(workspaceId: string) => router.href({ workspaceId })}
      >
        {#snippet closed()}
          <SsoRequired
            name=""
            others={openWorkspaces}
            onContinue={() => onSso(closedOrgId)}
            onOpenLinked={() => {
              router.go({});
              onOpenLinked();
            }}
            onGo={(workspaceId: string) => {
              router.go({ workspaceId });
            }}
          />
        {/snippet}
      </OrgPage>
    {/snippet}
  </LazyView>
{:else}
  <NotFound {router} />
{/if}
