<!--
  What the shell says over the pane, in this order: a dropped connection
  (`OfflineStatus`), the organizations the reader administers that wait to be deleted,
  and the terms and privacy policies that have changed since the reader agreed to them.
-->
<script lang="ts" module>
  import { LazyChunk } from '$lib/chunk-reload.svelte.ts';

  const orgDeletionBannerChunk = new LazyChunk(
    () => import('$lib/features/organization/OrgDeletionBanner.svelte'),
  );
</script>

<script lang="ts">
  import { onMount } from 'svelte';

  import ReconsentBanner from '$lib/features/account/ReconsentBanner.svelte';
  import { paneCovered } from '$lib/layout/over-pane.svelte.ts';
  import { agreementTo, reconsentStatusOf, type LegalPolicy } from '$lib/logic/legal-links.ts';
  import { confirmPassword, recordReconsent } from '$lib/state/account.ts';
  import type { Account, PersonalPrivacy } from '$lib/state/backend.ts';
  import type { OrgDeletion } from '$lib/state/security.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';

  import LazyView from './LazyView.svelte';
  import OfflineStatus from './OfflineStatus.svelte';
  import type { Router } from './router.svelte.ts';

  interface Props {
    workspace: Workspace;
    router: Router;
    account: Account | undefined;
    privacy: PersonalPrivacy | undefined;
    signedIn: <T>(doing: () => Promise<T>) => Promise<T>;
    onProvider: (orgId: string, linkPassword?: string) => Promise<void>;
    /** Goes up as the policies are published anew: they are read again. */
    policyRevision: number;
  }

  let { workspace, router, account, privacy, signedIn, onProvider, policyRevision }: Props =
    $props();

  let legalPolicy = $state.raw<LegalPolicy | undefined>(undefined);
  let policyGen = 0;

  async function refreshLegalPolicy(
    source: PersonalPrivacy | undefined,
    meId: string | undefined,
  ): Promise<void> {
    const gen = ++policyGen;
    if (!source || !meId) {
      legalPolicy = undefined;
      return;
    }
    try {
      const loaded = await source.legalPolicy();
      if (gen === policyGen) legalPolicy = loaded;
    } catch {
      if (gen === policyGen) legalPolicy = undefined;
    }
  }

  $effect(() => {
    const source = privacy;
    const meId = workspace.me?.id;
    if (policyRevision < 0) return;
    void refreshLegalPolicy(source, meId);
    return () => {
      policyGen += 1;
    };
  });

  const reconsentStatus = $derived(reconsentStatusOf(legalPolicy, workspace.me));

  async function agreeToPolicies(): Promise<void> {
    if (!privacy || !legalPolicy) return;
    const activePrivacy = privacy;
    await recordReconsent(
      workspace,
      (request) => signedIn(() => activePrivacy.reconsent(request)),
      agreementTo(legalPolicy),
    );
  }

  /** The organizations the reader administers that wait to be deleted, read as the shell starts. */
  let deletionsWaiting = $state.raw<readonly OrgDeletion[]>([]);
  onMount(() => {
    if (!account || workspace.me?.processingSuspendedAt !== undefined) return;
    let alive = true;
    const currentAccount = account;
    signedIn(() => currentAccount.orgDeletionsWaiting()).then(
      (waiting) => {
        if (alive) deletionsWaiting = waiting;
      },
      () => {
        if (alive) deletionsWaiting = [];
      },
    );
    return () => {
      alive = false;
    };
  });
</script>

<OfflineStatus {workspace} {router} />
{#if account && deletionsWaiting.length > 0}
  {@const accounts = account}
  <LazyView chunk={orgDeletionBannerChunk} quiet>
    {#snippet children(OrgDeletionBanner)}
      <OrgDeletionBanner
        waiting={deletionsWaiting}
        locale={workspace.locale}
        security={() => accounts.security()}
        {signedIn}
        confirmPassword={(password: string) => signedIn(() => confirmPassword(workspace, password))}
        onCancelled={() => {
          location.reload();
        }}
        {onProvider}
        inert={paneCovered()}
      />
    {/snippet}
  </LazyView>
{/if}
{#if legalPolicy && privacy && reconsentStatus.required}
  <ReconsentBanner
    policy={legalPolicy}
    status={reconsentStatus}
    onAgree={agreeToPolicies}
    inert={paneCovered()}
  />
{/if}
