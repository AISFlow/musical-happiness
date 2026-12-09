<!--
  A drawer of the catalog screen: from the right beside a wide page, from the
  bottom on a phone. Modal (the rest of the page is inert and the focus kept
  inside), closed with its button, Escape, a press outside and the back button;
  closed, the focus goes back to what opened it (`returnFocus`).
-->
<script lang="ts">
  import XIcon from '@lucide/svelte/icons/x';
  import type { Snippet } from 'svelte';

  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import { focusRevealed } from '$lib/focus.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { closeOnBack, type StaysOnBack } from '$lib/layout/back.svelte.ts';
  import { page } from '$lib/layout/room.svelte.ts';
  import * as Sheet from '$lib/ui/sheet/index.js';

  interface Props {
    open: boolean;
    title: string;
    returnFocus?: (() => HTMLElement | null | undefined) | undefined;
    stays?: StaysOnBack | undefined;
    testId: string;
    children: Snippet;
    footer?: Snippet | undefined;
  }

  let { open = $bindable(), title, returnFocus, stays, testId, children, footer }: Props = $props();

  const compact = $derived(page.stage === 'compact');

  closeOnBack(
    () => open,
    () => {
      open = false;
    },
    () => stays?.() ?? false,
  );
</script>

<Sheet.Root bind:open>
  <Sheet.Content
    side={compact ? 'bottom' : 'right'}
    showCloseButton={false}
    data-testid={testId}
    class={[
      'gap-0 overflow-hidden p-0 outline-none',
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
    <div class="sheet">
      <Sheet.Header class="sheet-head">
        <Sheet.Title class="pr-0 text-base font-semibold">{title}</Sheet.Title>
        <Sheet.Close>
          {#snippet child({ props }: { props: Record<string, unknown> })}
            <IconButton {...props} label={m.ui_close()} data-testid={`${testId}-close`}>
              <XIcon />
            </IconButton>
          {/snippet}
        </Sheet.Close>
      </Sheet.Header>
      <div class="sheet-body">
        {@render children()}
      </div>
      {#if footer}
        <div class="sheet-foot">{@render footer()}</div>
      {/if}
    </div>
  </Sheet.Content>
</Sheet.Root>

<style>
  .sheet {
    display: flex;
    flex-direction: column;
    width: 100%;
    min-width: 0;
    min-height: 0;
    height: 100%;
  }
  .sheet :global(.sheet-head) {
    display: flex;
    flex-direction: row;
    gap: 0.5rem;
    align-items: center;
    justify-content: space-between;
    min-height: 3.25rem;
    padding: 0.375rem 0.5rem 0.375rem 1rem;
    border-bottom: 1px solid var(--border);
  }
  .sheet-body {
    flex: 1;
    min-width: 0;
    min-height: 0;
    padding: 1rem;
    overflow-x: hidden;
    overflow-y: auto;
    overscroll-behavior: contain;
  }
  .sheet-foot {
    display: flex;
    flex-wrap: wrap;
    gap: 0.5rem;
    align-items: center;
    justify-content: flex-end;
    padding: 0.75rem 1rem;
    border-top: 1px solid var(--border);
  }
  /* What throws away (delete) stands at the start of the footer, apart from what keeps. */
  .sheet-foot :global(.foot-start) {
    margin-inline-end: auto;
  }
  /* The fields of the catalog's forms, as `<Input>` is drawn beside them. */
  .sheet :global(select.choice) {
    width: 100%;
    min-width: 0;
    height: 2.25rem;
    padding-inline: 0.625rem;
    border: 1px solid var(--input-border);
    border-radius: var(--radius-lg);
    background-color: transparent;
    color: var(--foreground);
    font-size: var(--text-base);
  }
  @media (pointer: fine) and (min-width: 48rem) {
    .sheet :global(select.choice) {
      font-size: var(--text-sm);
    }
  }
  .sheet :global(select.choice:focus-visible) {
    outline: none;
    border-color: var(--ring);
    box-shadow: 0 0 0 3px color-mix(in oklab, var(--ring) 50%, transparent);
  }
</style>
