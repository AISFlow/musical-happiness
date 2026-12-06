<!--
  A board's automations, in a sheet from "…" of the view for the board's
  admins (`AutomationsPanel`). What is in it is made as the sheet opens and
  goes as it closes: each opening reads the rules anew. The sheet is the whole
  width of a phone, clear of its notch, home bar and keyboard, and scrolls
  inside while its title stays.
-->
<script lang="ts">
  import XIcon from '@lucide/svelte/icons/x';

  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { closeOnBack } from '$lib/layout/back.svelte.ts';
  import { provideDialogFocus } from '$lib/layout/dialog-focus.svelte.ts';
  import type { BoardStore } from '$lib/state/board.svelte.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';
  import * as Sheet from '$lib/ui/sheet/index.js';

  import AutomationsPanel from './AutomationsPanel.svelte';

  interface Props {
    open: boolean;
    workspace: Workspace;
    board: BoardStore;
  }

  let { open = $bindable(), workspace, board }: Props = $props();

  let content = $state<HTMLElement | null>(null);
  const sheetFocus = provideDialogFocus(() => open);
  $effect(() => {
    sheetFocus.bindSurface(content);
  });

  closeOnBack(
    () => open,
    () => {
      open = false;
    },
  );
</script>

<Sheet.Root bind:open>
  <!-- Inline, so that its sizing adds nothing to the stylesheet every page loads. -->
  <Sheet.Content
    bind:ref={content}
    side="right"
    class="w-full gap-0 p-0 data-[side=right]:w-full data-[side=right]:sm:max-w-lg"
    style="height: calc(100dvh - var(--keyboard)); padding: var(--safe-top) var(--safe-right) max(0px, calc(var(--safe-bottom) - var(--keyboard))) var(--safe-left)"
    showCloseButton={false}
    data-testid="automations"
    onCloseAutoFocus={(event: Event) => {
      sheetFocus.restore(event, content);
    }}
  >
    <Sheet.Header class="shrink-0 flex-row items-center gap-2 border-b py-2 pr-2 pl-4">
      <Sheet.Title class="min-w-0 flex-1 text-base font-semibold">
        {m.automation_title()}
      </Sheet.Title>
      <Sheet.Close>
        {#snippet child({ props }: { props: Record<string, unknown> })}
          <IconButton {...props} label={m.automation_close()}>
            <XIcon />
          </IconButton>
        {/snippet}
      </Sheet.Close>
    </Sheet.Header>
    <div class="flex min-h-0 flex-1 flex-col">
      <AutomationsPanel {workspace} {board} />
    </div>
  </Sheet.Content>
</Sheet.Root>
