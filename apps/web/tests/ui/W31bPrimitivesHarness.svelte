<!--
  Integration test harness for Wave 31B-1 UI primitives, overlay focus return,
  sheet menu roving keyboard focus, PageBannerHeader Escape scoping inside a Dialog,
  shared page-chrome components, and form controls.
-->
<script lang="ts">
  import ArrowUpIcon from '@lucide/svelte/icons/arrow-up';

  import ConfirmDialog from '$lib/components/confirm/ConfirmDialog.svelte';
  import FoldHeading from '$lib/components/fold/FoldHeading.svelte';
  import { Fold } from '$lib/components/fold/fold.svelte.ts';
  import ActionMenu from '$lib/components/menu/ActionMenu.svelte';
  import type { MenuAction } from '$lib/components/menu/actions.ts';
  import PageBannerHeader from '$lib/components/page-banner/PageBannerHeader.svelte';
  import {
    EmptyState,
    PageHeaderBar,
    PageLoadingSkeleton,
    ProblemAlert,
  } from '$lib/components/page-chrome/index.ts';
  import SubmitButton from '$lib/components/submit-button/SubmitButton.svelte';
  import type { PageBannerHost } from '$lib/logic/appearance.ts';
  import * as AlertDialog from '$lib/ui/alert-dialog/index.js';
  import { Button } from '$lib/ui/button/index.js';
  import { Checkbox } from '$lib/ui/checkbox/index.js';
  import * as Dialog from '$lib/ui/dialog/index.js';
  import * as Sheet from '$lib/ui/sheet/index.js';
  import { Switch } from '$lib/ui/switch/index.js';
  import * as Tabs from '$lib/ui/tabs/index.js';

  interface Props {
    onConfirm?: () => void | Promise<void>;
    onOverflow?: () => void;
    onRetry?: () => void;
    onDismiss?: () => void;
    onSubmitForm?: () => void;
    confirmWorking?: boolean;
    submitWorking?: boolean;
    headerLiveStatus?: string;
    bannerHost?: PageBannerHost;
    inlineBannerHost?: PageBannerHost;
  }

  let {
    onConfirm = () => undefined,
    onOverflow = () => undefined,
    onRetry = () => undefined,
    onDismiss = () => undefined,
    onSubmitForm = () => undefined,
    confirmWorking = false,
    submitWorking = false,
    headerLiveStatus = '',
    bannerHost,
    inlineBannerHost,
  }: Props = $props();

  let alertOpen = $state(false);
  let sheetOpen = $state(false);
  let dialogOpen = $state(false);
  let bannerDialogOpen = $state(false);
  let confirmOpen = $state(false);
  let activeTab = $state('overview');
  let instantSetting = $state(false);
  let consentChecked = $state(false);
  let consentIndeterminate = $state(true);

  const fold = new Fold(() => false);

  const overflowActions = $derived<MenuAction[]>([
    { id: 'export', label: 'Export JSON', run: onOverflow },
  ]);

  const overlayMenuActions = $derived<MenuAction[]>([
    {
      id: 'menu-alert',
      label: 'Open alert from menu',
      run: () => {
        alertOpen = true;
      },
    },
    {
      id: 'menu-sheet',
      label: 'Open sheet from menu',
      run: () => {
        sheetOpen = true;
      },
    },
  ]);

  const sheetMenuActions = $derived<MenuAction[]>([
    {
      id: 'rename',
      label: 'Rename item',
      run: () => undefined,
      tools: [
        {
          id: 'move-up',
          label: 'Move item up',
          icon: ArrowUpIcon,
          keys: 'Alt+ArrowUp',
          run: () => undefined,
        },
      ],
    },
    { id: 'locked', label: 'Locked action', disabled: true, run: () => undefined },
    { id: 'delete', label: 'Delete item', destructive: true, run: () => undefined },
  ]);
</script>

<main tabindex="-1" data-testid="w31b-main">
  <PageHeaderBar
    testId="sample-header"
    context="Workspace"
    title="Quarterly Plan"
    status="12 items"
    liveStatus
    wide
    sticky
    overflowTitle="Plan actions"
    {overflowActions}
  >
    {#snippet switcher()}
      <Tabs.Root bind:value={activeTab}>
        <Tabs.List variant="line" data-testid="header-tabs">
          <Tabs.Trigger value="overview">Overview</Tabs.Trigger>
          <Tabs.Trigger value="timeline">Timeline</Tabs.Trigger>
        </Tabs.List>
      </Tabs.Root>
    {/snippet}
    {#snippet primaryAction()}
      <Button data-testid="header-primary">New item</Button>
    {/snippet}
    {#snippet trailing()}
      <Button variant="quiet" size="sm" data-testid="header-quiet">Filter</Button>
    {/snippet}
  </PageHeaderBar>

  <PageHeaderBar
    testId="custom-header"
    title="Notes"
    headingLevel={2}
    status={headerLiveStatus}
    liveStatus
    {overflowActions}
  >
    {#snippet titleContent()}
      <span data-testid="custom-title-slot">Editable Notes</span>
    {/snippet}
  </PageHeaderBar>

  <button
    type="button"
    data-testid="open-direct-alert"
    onclick={() => {
      alertOpen = true;
    }}
  >
    Open alert
  </button>

  <button
    type="button"
    data-testid="open-direct-sheet"
    onclick={() => {
      sheetOpen = true;
    }}
  >
    Open sheet
  </button>

  <ActionMenu title="Overlay launchers" actions={overlayMenuActions}>
    {#snippet trigger(props: Record<string, unknown>)}
      <button {...props} type="button" data-testid="open-overlay-menu">Overlay menu</button>
    {/snippet}
  </ActionMenu>

  <button
    type="button"
    data-testid="open-standard-dialog"
    onclick={() => {
      dialogOpen = true;
    }}
  >
    Open dialog
  </button>

  <button
    type="button"
    data-testid="open-banner-dialog"
    onclick={() => {
      bannerDialogOpen = true;
    }}
  >
    Open banner dialog
  </button>

  <button
    type="button"
    data-testid="open-confirm"
    onclick={() => {
      confirmOpen = true;
    }}
  >
    Delete board
  </button>

  <ActionMenu title="Row actions" actions={sheetMenuActions} presentation="sheet">
    {#snippet trigger(props: Record<string, unknown>)}
      <button {...props} type="button" data-testid="open-sheet-menu">Row menu</button>
    {/snippet}
  </ActionMenu>

  <form
    onsubmit={(event) => {
      event.preventDefault();
      onSubmitForm();
    }}
  >
    <Switch bind:checked={instantSetting} aria-label="Instant notifications" />
    <Checkbox
      bind:checked={consentChecked}
      bind:indeterminate={consentIndeterminate}
      aria-label="Select all items"
    />
    <SubmitButton working={submitWorking} workingLabel="Saving changes" testId="guarded-submit">
      Save
    </SubmitButton>
    <Button variant="link" data-testid="inline-link-btn">Learn more</Button>
  </form>

  <FoldHeading
    id="section-fold"
    {fold}
    controls="section-body"
    title="Advanced options"
    count={3}
    level={2}
    testId="fold-h2"
  />
  {#if fold.open}
    <div id="section-body">Details</div>
  {/if}

  <EmptyState
    testId="sample-empty"
    title="Nothing scheduled yet"
    description="Add one milestone to begin tracking."
    bordered
  >
    {#snippet icon()}
      <span data-testid="empty-icon">*</span>
    {/snippet}
    {#snippet action()}
      <Button data-testid="empty-cta">Add milestone</Button>
    {/snippet}
  </EmptyState>

  <PageLoadingSkeleton testId="sample-skeleton" layout="cards" rows={3} label="Loading items" />

  <ProblemAlert
    testId="sample-problem-error"
    tone="error"
    title="Sync failed"
    detail="Could not reach the workspace."
    retryLabel="Retry sync"
    {onRetry}
    {onDismiss}
  />

  <ProblemAlert testId="sample-problem-info" tone="info" detail="Background index is warming up." />

  {#if inlineBannerHost}
    <PageBannerHeader
      host={inlineBannerHost}
      workspaceId="01930000-0000-7000-8000-00000000a001"
      targetKind="block"
      targetId="01930000-0000-7000-8000-00000000a003"
      editable={true}
    />
  {/if}
</main>

<AlertDialog.Root bind:open={alertOpen}>
  <AlertDialog.Content data-testid="direct-alert-content">
    <AlertDialog.Header>
      <AlertDialog.Title>Session notice</AlertDialog.Title>
      <AlertDialog.Description>Your session expires soon.</AlertDialog.Description>
    </AlertDialog.Header>
    <AlertDialog.Footer>
      <AlertDialog.Cancel>Dismiss</AlertDialog.Cancel>
    </AlertDialog.Footer>
  </AlertDialog.Content>
</AlertDialog.Root>

<Sheet.Root bind:open={sheetOpen}>
  <Sheet.Content data-testid="direct-sheet-content">
    <Sheet.Header>
      <Sheet.Title data-testid="direct-sheet-title">Details drawer</Sheet.Title>
    </Sheet.Header>
  </Sheet.Content>
</Sheet.Root>

<Dialog.Root bind:open={dialogOpen}>
  <Dialog.Content data-testid="standard-dialog-content">
    <Dialog.Header>
      <Dialog.Title data-testid="standard-dialog-title">Workspace details</Dialog.Title>
    </Dialog.Header>
    <Dialog.Footer showCloseButton />
  </Dialog.Content>
</Dialog.Root>

{#if bannerHost}
  <Dialog.Root bind:open={bannerDialogOpen}>
    <Dialog.Content data-testid="banner-enclosing-dialog">
      <Dialog.Header>
        <Dialog.Title>Card details</Dialog.Title>
      </Dialog.Header>
      <PageBannerHeader
        host={bannerHost}
        workspaceId="01930000-0000-7000-8000-00000000a001"
        targetKind="block"
        targetId="01930000-0000-7000-8000-00000000a002"
        editable={true}
      />
    </Dialog.Content>
  </Dialog.Root>
{/if}

<ConfirmDialog
  bind:open={confirmOpen}
  title="Delete board?"
  description="Cards on this board will move to trash."
  confirmLabel="Delete board"
  destructive
  working={confirmWorking}
  {onConfirm}
/>
