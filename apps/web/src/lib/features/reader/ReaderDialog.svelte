<!--
  The frame of the dialogs that make something of an article (`ReaderSendDialog`,
  `ReaderFlashcardsDialog`): the whole screen on a phone, its words, and its way out, which
  asks first while `holds` says something would be lost.
-->
<script lang="ts">
  import XIcon from '@lucide/svelte/icons/x';
  import type { Snippet } from 'svelte';

  import { provideCloseGuard } from '$lib/components/close-guard/close-guard.svelte.ts';
  import CloseGuardDialog from '$lib/components/close-guard/CloseGuardDialog.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { page } from '$lib/layout/room.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';
  import * as Dialog from '$lib/ui/dialog/index.js';

  interface Props {
    open: boolean;
    testId: string;
    title: string;
    description: string;
    holds: () => boolean;
    children: Snippet;
    footer: Snippet;
  }

  let { open = $bindable(), testId, title, description, holds, children, footer }: Props = $props();

  const compact = $derived(page.stage === 'compact');

  function close(): void {
    open = false;
  }

  const guard = provideCloseGuard(() => open, close);
  guard.hold(() => (holds() ? 'unsaved' : undefined));
</script>

<Dialog.Root bind:open>
  <Dialog.Content
    data-testid={testId}
    data-compact={compact}
    showCloseButton={false}
    interactOutsideBehavior="ignore"
    onEscapeKeydown={(event: KeyboardEvent) => {
      guard.intercept(event, close);
    }}
    class={[
      'flex flex-col gap-3 p-4',
      compact
        ? 'inset-0 h-[calc(100dvh-var(--keyboard))] max-w-none translate-x-0 translate-y-0 rounded-none pt-[calc(var(--safe-top)+0.75rem)] pr-[calc(var(--safe-right)+0.75rem)] pb-(--safe-bottom) pl-[calc(var(--safe-left)+0.75rem)] ring-0 sm:max-w-none'
        : 'top-[12dvh] max-h-[76dvh] translate-y-0 sm:max-w-2xl',
    ]}
  >
    <div class="flex items-start justify-between gap-2">
      <div class="min-w-0">
        <Dialog.Title class="text-base font-semibold">{title}</Dialog.Title>
        <Dialog.Description class="mt-0.5 text-xs text-muted-foreground">
          {description}
        </Dialog.Description>
      </div>
      <Button
        variant="ghost"
        size="icon"
        class="shrink-0 roomy:size-touch"
        onclick={() => {
          guard.close(close);
        }}
      >
        <XIcon aria-hidden="true" />
        <span class="sr-only">{m.ui_close()}</span>
      </Button>
    </div>
    {@render children()}
    <div
      class={['flex flex-wrap items-center justify-between gap-2 border-t pt-2', compact && 'pb-3']}
    >
      {@render footer()}
    </div>
  </Dialog.Content>
</Dialog.Root>

<CloseGuardDialog {guard} />
