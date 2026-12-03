<!--
  A drawer of the trip screens: from the right beside a wide page, from the
  bottom on a phone. Modal (the rest of the page is inert and the focus kept
  inside), closed with its button, Escape, a press outside, and the back
  button; closed, the focus goes back to what opened it (`returnFocus`).
-->
<script lang="ts">
  import XIcon from '@lucide/svelte/icons/x';
  import type { Snippet } from 'svelte';

  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import { focusRevealed } from '$lib/focus.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { closeOnBack } from '$lib/layout/back.svelte.ts';
  import { page } from '$lib/layout/room.svelte.ts';
  import * as Sheet from '$lib/ui/sheet/index.js';

  interface Props {
    open: boolean;
    title: string;
    description?: string | undefined;
    returnFocus?: (() => HTMLElement | null | undefined) | undefined;
    testId?: string;
    children: Snippet;
    footer?: Snippet | undefined;
  }

  let {
    open = $bindable(),
    title,
    description,
    returnFocus,
    testId = 'trip-drawer',
    children,
    footer,
  }: Props = $props();

  const compact = $derived(page.stage === 'compact');

  closeOnBack(
    () => open,
    () => {
      open = false;
    },
  );
</script>

<Sheet.Root bind:open>
  <Sheet.Content
    side={compact ? 'bottom' : 'right'}
    showCloseButton={false}
    data-testid={testId}
    class={[
      'gap-0 p-0 outline-none',
      compact
        ? 'max-h-[calc(100dvh-var(--safe-top)-var(--keyboard)-3rem)] rounded-t-2xl pb-(--safe-bottom) data-[side=bottom]:bottom-(--keyboard)'
        : 'w-full sm:max-w-md',
    ]}
    onCloseAutoFocus={(event: Event) => {
      const back = returnFocus?.();
      if (!back?.isConnected) return;
      event.preventDefault();
      focusRevealed(back);
    }}
  >
    <div class="drawer">
      <Sheet.Header class="drawer-head">
        <div class="drawer-titles">
          <Sheet.Title class="text-base font-semibold">{title}</Sheet.Title>
          {#if description}
            <Sheet.Description class="text-muted-foreground">{description}</Sheet.Description>
          {/if}
        </div>
        <Sheet.Close>
          {#snippet child({ props }: { props: Record<string, unknown> })}
            <IconButton {...props} label={m.ui_close()} data-testid="trip-drawer-close">
              <XIcon />
            </IconButton>
          {/snippet}
        </Sheet.Close>
      </Sheet.Header>
      <div class="drawer-body">
        {@render children()}
      </div>
      {#if footer}
        <div class="drawer-foot">{@render footer()}</div>
      {/if}
    </div>
  </Sheet.Content>
</Sheet.Root>

<style>
  /* Roomy as the `roomy:` variant is: the density chosen, or a finger where none is. */
  :global([data-density='comfortable'])
    .drawer
    :global(:is(input[data-slot='input'], select, textarea)) {
    min-height: 2.75rem;
  }
  @media (pointer: coarse) {
    :global(html:not([data-density]))
      .drawer
      :global(:is(input[data-slot='input'], select, textarea)) {
      min-height: 2.75rem;
    }
  }
  /*
   * A list to pick from is written as an input is (`text-base fine:md:text-sm`):
   * 16 px, but beside a mouse on a wide screen, so that a phone does not zoom
   * into it when it takes the focus.
   */
  .drawer :global(select) {
    font-size: var(--text-base);
  }
  @media (pointer: fine) and (min-width: 48rem) {
    .drawer :global(select) {
      font-size: var(--text-sm);
    }
  }
  .drawer {
    display: flex;
    flex-direction: column;
    min-height: 0;
    height: 100%;
  }
  .drawer :global(.drawer-head) {
    display: flex;
    flex-direction: row;
    gap: 0.5rem;
    align-items: flex-start;
    padding: 0.5rem 0.5rem 0.5rem 1rem;
    border-bottom: 1px solid var(--border);
  }
  .drawer-titles {
    flex: 1;
    min-width: 0;
    padding-top: 0.25rem;
  }
  .drawer-body {
    flex: 1;
    min-height: 0;
    padding: 1rem;
    overflow-y: auto;
    overscroll-behavior: contain;
  }
  .drawer-foot {
    display: flex;
    flex-wrap: wrap;
    gap: 0.5rem;
    justify-content: flex-end;
    padding: 0.75rem 1rem;
    border-top: 1px solid var(--border);
  }
</style>
