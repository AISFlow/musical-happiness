<!--
  `/admin` SaaS Operator Compliance Console (PIPA).
  Lazily split behind `OperatorAdminHost.svelte` so non-administrators never
  download any operator UI code. Always shows the statutory metadata-only notice
  banner at the top and requires step-up password confirmation.
-->
<script lang="ts" module>
  import { LazyChunk } from '$lib/chunk-reload.svelte.ts';

  const subjectRightsTabChunk = new LazyChunk(() => import('./SubjectRightsTab.svelte'));
  const registersTabChunk = new LazyChunk(() => import('./RegistersTab.svelte'));
  const destructionsTabChunk = new LazyChunk(() => import('./DestructionsTab.svelte'));
  const mailSuppressionsTabChunk = new LazyChunk(() => import('./MailSuppressionsTab.svelte'));
  const plansTabChunk = new LazyChunk(() => import('./PlansTab.svelte'));
  const productStatsTabChunk = new LazyChunk(() => import('./ProductStatsTab.svelte'));
  const growthTabChunk = new LazyChunk(() => import('./GrowthTab.svelte'));

  const TAB_CHUNKS: Partial<Record<OperatorTabId, LazyChunk<unknown>>> = {
    subjects: subjectRightsTabChunk,
    registers: registersTabChunk,
    destructions: destructionsTabChunk,
    mail: mailSuppressionsTabChunk,
    plans: plansTabChunk,
    stats: productStatsTabChunk,
    growth: growthTabChunk,
  };
</script>

<script lang="ts">
  import ArrowLeftIcon from '@lucide/svelte/icons/arrow-left';
  import RefreshCwIcon from '@lucide/svelte/icons/refresh-cw';
  import ShieldCheckIcon from '@lucide/svelte/icons/shield-check';
  import { untrack } from 'svelte';
  import { SvelteSet } from 'svelte/reactivity';

  import LazySurface from '$lib/components/lazy-dialog/LazySurface.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { nameWindow } from '$lib/layout/window-title.svelte.ts';
  import type { OperatorAdminStore } from '$lib/state/operator-admin.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';

  import OperatorLoadingSkeleton from './OperatorLoadingSkeleton.svelte';
  import OperatorNav from './OperatorNav.svelte';
  import type { OperatorTabId } from './operator-nav.ts';
  import OperatorStepUpGate from './OperatorStepUpGate.svelte';
  import OverviewTab from './OverviewTab.svelte';
  import './operator-admin.css';

  interface Props {
    store: OperatorAdminStore;
    username: string;
    hasPassword?: boolean | undefined;
    locale: string;
    timeZone: string;
    homeHref: string;
    onGoHome: () => void;
    onConfirmPassword: (password: string) => Promise<void>;
    /** Steps up with a passkey instead; offered only where the account has one. */
    onPasskey?: (() => Promise<void>) | undefined;
  }

  let {
    store,
    username,
    hasPassword,
    locale,
    timeZone,
    homeHref,
    onGoHome,
    onConfirmPassword,
    onPasskey,
  }: Props = $props();

  nameWindow(() => [m.operator_title()]);

  let activeTab = $state<OperatorTabId>('overview');
  // Keep each visited tab mounted behind `hidden` so typed statutory drafts survive tab switches.
  const visitedTabs = new SvelteSet<OperatorTabId>(['overview']);

  function selectTab(tab: OperatorTabId): void {
    activeTab = tab;
    visitedTabs.add(tab);
    TAB_CHUNKS[tab]?.ensure();
  }

  function warmTab(tab: OperatorTabId): void {
    TAB_CHUNKS[tab]?.prefetch();
  }

  $effect(() => {
    const ready = store.status === 'ready';
    const tab = activeTab;
    if (!ready || store.stepUpRevision < 0) return;
    untrack(() => {
      if (tab === 'registers') {
        if (!store.auditLoaded && !store.auditLoading) {
          // dropped: the store keeps the error in `auditError`, which the tab shows
          void store.loadAudit({ reset: true }).catch(() => undefined);
        }
        if (!store.privilegesLoaded && !store.privilegeLoading) {
          // dropped: the store keeps the error in `privilegeError`, which the tab shows
          void store.loadPrivileges({ reset: true }).catch(() => undefined);
        }
      } else if (tab === 'destructions') {
        if (!store.destructionsLoaded && !store.destructionLoading) {
          // dropped: the store keeps the error in `destructionError`, which the tab shows
          void store.loadDestructions({ reset: true }).catch(() => undefined);
        }
        if (!store.pendingDeletions.loaded && !store.pendingDeletions.loading) {
          void store.pendingDeletions.load({ reset: true });
        }
      } else if (tab === 'mail') {
        if (!store.mail.loaded && !store.mail.loading) {
          void store.mail.load({ reset: true });
        }
      } else if (tab === 'stats') {
        if (!store.plans.statsLoaded && !store.plans.statsLoading) {
          void store.plans.loadStats();
        }
      } else if (tab === 'growth') {
        if (!store.growth.loaded && !store.growth.loading) {
          void store.growth.load();
        }
      }
    });
  });

  function goHome(event: MouseEvent): void {
    if (event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) {
      return;
    }
    event.preventDefault();
    onGoHome();
  }
</script>

<main
  tabindex="-1"
  class="operator-page flex min-h-[calc(100dvh-var(--safe-top))] flex-col gap-5 px-4 pt-6 pb-[calc(1.5rem+var(--safe-bottom))] outline-none sm:px-6"
  data-testid="operator-admin-page"
>
  <header class="flex flex-wrap items-center justify-between gap-3 border-b pb-4">
    <div class="flex min-w-0 items-center gap-2">
      <a
        href={homeHref}
        class="inline-flex size-9 shrink-0 items-center justify-center rounded-md hover:bg-accent roomy:size-touch"
        aria-label={m.operator_back()}
        data-testid="operator-back"
        onclick={goHome}
      >
        <ArrowLeftIcon class="size-5" aria-hidden="true" />
      </a>
      <div class="min-w-0">
        <h1 class="truncate text-xl font-semibold tracking-tight">{m.operator_title()}</h1>
        <p class="truncate text-xs text-muted-foreground">{m.operator_subtitle()}</p>
      </div>
    </div>

    {#if store.status === 'ready'}
      <Button
        type="button"
        size="sm"
        variant="outline"
        class="roomy:min-h-touch"
        data-testid="operator-refresh-overview"
        onclick={() => void store.refreshOverview()}
      >
        <RefreshCwIcon class="size-3.5" aria-hidden="true" />
        <span>{m.operator_refresh()}</span>
      </Button>
    {/if}
  </header>

  <section
    class="flex items-start gap-2.5 rounded-lg border bg-muted/60 px-4 py-3 text-sm"
    aria-label={m.operator_scope_notice_label()}
    data-testid="operator-scope-notice"
  >
    <ShieldCheckIcon class="mt-0.5 size-4 shrink-0 text-muted-foreground" aria-hidden="true" />
    <p class="text-foreground">{m.operator_scope_notice()}</p>
  </section>

  {#if store.status === 'loading'}
    <OperatorLoadingSkeleton />
  {:else if store.status === 'stepUp'}
    <OperatorStepUpGate
      mode="inline"
      {username}
      {hasPassword}
      onConfirm={onConfirmPassword}
      {onPasskey}
    />
  {:else if store.status === 'failed'}
    <div class="grid justify-items-start gap-3" data-testid="operator-failed">
      <p class="text-muted-foreground" role="alert">{m.operator_load_failed()}</p>
      <Button class="roomy:min-h-touch" onclick={() => void store.load()}>
        {m.operator_retry()}
      </Button>
    </div>
  {:else if store.status === 'ready'}
    <div class="operator-shell">
      <OperatorNav {activeTab} onSelect={selectTab} onWarm={warmTab} />
      <div class="min-w-0">
        <div
          id="operator-panel-overview"
          role="tabpanel"
          aria-labelledby="operator-tab-btn-overview"
          tabindex="0"
          hidden={activeTab !== 'overview'}
          class="min-w-0"
        >
          <OverviewTab {store} {locale} {timeZone} />
        </div>
        <div
          id="operator-panel-subjects"
          role="tabpanel"
          aria-labelledby="operator-tab-btn-subjects"
          tabindex="0"
          hidden={activeTab !== 'subjects'}
          class="min-w-0"
        >
          {#if visitedTabs.has('subjects')}
            <LazySurface chunk={subjectRightsTabChunk}>
              {#snippet children(SubjectRightsTab)}
                <SubjectRightsTab {store} {locale} {timeZone} />
              {/snippet}
            </LazySurface>
          {/if}
        </div>
        <div
          id="operator-panel-registers"
          role="tabpanel"
          aria-labelledby="operator-tab-btn-registers"
          tabindex="0"
          hidden={activeTab !== 'registers'}
          class="min-w-0"
        >
          {#if visitedTabs.has('registers')}
            <LazySurface chunk={registersTabChunk}>
              {#snippet children(RegistersTab)}
                <RegistersTab {store} {locale} {timeZone} />
              {/snippet}
            </LazySurface>
          {/if}
        </div>
        <div
          id="operator-panel-destructions"
          role="tabpanel"
          aria-labelledby="operator-tab-btn-destructions"
          tabindex="0"
          hidden={activeTab !== 'destructions'}
          class="min-w-0"
        >
          {#if visitedTabs.has('destructions')}
            <LazySurface chunk={destructionsTabChunk}>
              {#snippet children(DestructionsTab)}
                <DestructionsTab {store} {locale} {timeZone} />
              {/snippet}
            </LazySurface>
          {/if}
        </div>
        <div
          id="operator-panel-mail"
          role="tabpanel"
          aria-labelledby="operator-tab-btn-mail"
          tabindex="0"
          hidden={activeTab !== 'mail'}
          class="min-w-0"
        >
          {#if visitedTabs.has('mail')}
            <LazySurface chunk={mailSuppressionsTabChunk}>
              {#snippet children(MailSuppressionsTab)}
                <MailSuppressionsTab {store} {locale} {timeZone} />
              {/snippet}
            </LazySurface>
          {/if}
        </div>
        <div
          id="operator-panel-plans"
          role="tabpanel"
          aria-labelledby="operator-tab-btn-plans"
          tabindex="0"
          hidden={activeTab !== 'plans'}
          class="min-w-0"
        >
          {#if visitedTabs.has('plans')}
            <LazySurface chunk={plansTabChunk}>
              {#snippet children(PlansTab)}
                <PlansTab {store} {locale} {timeZone} />
              {/snippet}
            </LazySurface>
          {/if}
        </div>
        <div
          id="operator-panel-stats"
          role="tabpanel"
          aria-labelledby="operator-tab-btn-stats"
          tabindex="0"
          hidden={activeTab !== 'stats'}
          class="min-w-0"
        >
          {#if visitedTabs.has('stats')}
            <LazySurface chunk={productStatsTabChunk}>
              {#snippet children(ProductStatsTab)}
                <ProductStatsTab {store} {locale} />
              {/snippet}
            </LazySurface>
          {/if}
        </div>
        <div
          id="operator-panel-growth"
          role="tabpanel"
          aria-labelledby="operator-tab-btn-growth"
          tabindex="0"
          hidden={activeTab !== 'growth'}
          class="min-w-0"
        >
          {#if visitedTabs.has('growth')}
            <LazySurface chunk={growthTabChunk}>
              {#snippet children(GrowthTab)}
                <GrowthTab {store} {locale} {timeZone} />
              {/snippet}
            </LazySurface>
          {/if}
        </div>
      </div>
    </div>
  {/if}
</main>

<OperatorStepUpGate
  mode="modal"
  bind:open={store.stepUpModal}
  {username}
  {hasPassword}
  onConfirm={onConfirmPassword}
  {onPasskey}
/>
