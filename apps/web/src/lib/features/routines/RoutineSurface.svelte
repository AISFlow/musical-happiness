<!--
  Where a routine or a day is edited: a sheet from the bottom edge on a
  compact page, a dialog otherwise (layout/presentation.ts). Its content
  carries the routine hues, which the page's own do not reach once moved to
  the end of the document.
-->
<script lang="ts">
  import type { Snippet } from 'svelte';

  import BottomSheet from '$lib/components/sheet/BottomSheet.svelte';
  import { overlayPresentation } from '$lib/layout/presentation.ts';
  import { page } from '$lib/layout/room.svelte.ts';
  import * as Dialog from '$lib/ui/dialog/index.js';

  interface Props {
    open: boolean;
    title: string;
    subtitle?: string;
    hue?: string | undefined;
    testId: string;
    returnFocus?: () => HTMLElement | SVGElement | null | undefined;
    children: Snippet;
  }

  let { open = $bindable(), title, subtitle, hue, testId, returnFocus, children }: Props = $props();

  const sheet = $derived(overlayPresentation(page.stage) === 'sheet');
</script>

{#if sheet}
  <BottomSheet bind:open {title} {subtitle} {returnFocus}>
    <div class="routine-hues body" data-hue={hue} data-testid={testId}>
      {@render children()}
    </div>
  </BottomSheet>
{:else}
  <Dialog.Root bind:open>
    <Dialog.Content
      class="max-h-[calc(100dvh-2rem-var(--safe-top)-var(--safe-bottom)-var(--keyboard))] max-w-xl overflow-y-auto"
      onCloseAutoFocus={(event: Event) => {
        const back = returnFocus?.();
        if (back?.isConnected && !(back instanceof HTMLButtonElement && back.disabled)) {
          event.preventDefault();
          back.getBoundingClientRect();
          back.focus({ preventScroll: true });
        }
      }}
    >
      <Dialog.Header>
        <Dialog.Title>{title}</Dialog.Title>
        {#if subtitle}<Dialog.Description>{subtitle}</Dialog.Description>{/if}
      </Dialog.Header>
      <div class="routine-hues" data-hue={hue} data-testid={testId}>
        {@render children()}
      </div>
    </Dialog.Content>
  </Dialog.Root>
{/if}

<style>
  .body {
    padding: 0.25rem 1rem 1rem;
  }
</style>
