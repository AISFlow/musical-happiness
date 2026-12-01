<!--
  The bell of the top bar: how many notifications the reader has not read,
  and, opened, the newest of them (`NotificationBellPanel.svelte`, loaded on
  first open).
-->
<script lang="ts" module>
  import { LazyChunk } from '$lib/chunk-reload.svelte.ts';

  const panelChunk = new LazyChunk(() => import('./NotificationBellPanel.svelte'));
</script>

<script lang="ts">
  import BellIcon from '@lucide/svelte/icons/bell';

  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import { closeOnBack } from '$lib/layout/back.svelte.ts';
  import { pane } from '$lib/layout/room.svelte.ts';
  import type { NotificationInbox } from '$lib/state/notification-inbox.svelte.ts';
  import type { Notification } from '$lib/state/notification-types.ts';
  import * as Dialog from '$lib/ui/dialog/index.js';
  import * as Popover from '$lib/ui/popover/index.js';

  import { bellLabel, unreadBadge } from './notification-words.ts';

  interface Props {
    inbox: NotificationInbox;
    locale: string;
    hrefOf: (notification: Notification) => string;
    onGo: (notification: Notification) => void;
    sourceOf: (notification: Notification) => string;
  }

  let { inbox, locale, hrefOf, onGo, sourceOf }: Props = $props();

  let sheet = $state(false);
  let open = $state(false);
  let now = $state(Date.now());
  let went = false;

  const label = $derived(bellLabel(inbox.unread));
  const Panel = $derived(panelChunk.value);

  closeOnBack(
    () => sheet && Boolean(Panel),
    () => {
      sheetToggled(false);
    },
  );

  function toggled(next: boolean): void {
    if (next) panelChunk.ensure();
    if (next && pane.measured && !pane.columns) {
      sheetToggled(true);
      return;
    }
    open = next;
    shown(next);
  }

  function sheetToggled(next: boolean): void {
    if (next) panelChunk.ensure();
    sheet = next;
    shown(next);
  }

  function shown(next: boolean): void {
    if (next) {
      went = false;
      now = Date.now();
      void inbox.open();
    } else {
      inbox.close();
    }
  }

  function onItemClick(event: MouseEvent, notification: Notification): void {
    if (event.metaKey || event.ctrlKey || event.shiftKey || event.button !== 0) return;
    event.preventDefault();
    went = true;
    [open, sheet] = [false, false];
    inbox.close();
    onGo(notification);
  }

  function onCloseAutoFocus(event: Event): void {
    if (!went) return;
    went = false;
    event.preventDefault();
  }
</script>

<Popover.Root bind:open={() => open && Boolean(Panel), toggled}>
  <Popover.Trigger>
    {#snippet child({ props }: { props: Record<string, unknown> })}
      <IconButton {...props} {label} data-testid="open-notifications" class="relative">
        <BellIcon />
        {#if inbox.unread > 0}
          <span
            class="absolute top-0.5 right-0.5 min-w-4 rounded-full bg-primary px-1 text-[0.625rem] leading-4 font-semibold text-primary-foreground tabular-nums"
            data-testid="unread-notifications"
            aria-hidden="true"
          >
            {unreadBadge(inbox.unread)}
          </span>
        {/if}
      </IconButton>
    {/snippet}
  </Popover.Trigger>
  {#if Panel}
    <Panel
      mode="popover"
      {inbox}
      {locale}
      {now}
      {hrefOf}
      {sourceOf}
      {onCloseAutoFocus}
      {onItemClick}
    />
  {/if}
</Popover.Root>

{#if Panel}
  <Dialog.Root bind:open={() => sheet, sheetToggled}>
    <Panel
      mode="sheet"
      {inbox}
      {locale}
      {now}
      {hrefOf}
      {sourceOf}
      {onCloseAutoFocus}
      {onItemClick}
    />
  </Dialog.Root>
{/if}
