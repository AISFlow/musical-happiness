<!--
  Loads a dialog's module on its first opening (`open === true`) and keeps it
  mounted once arrived so close transitions, `closeOnBack` history cleanup, and
  `onCloseAutoFocus` focus restoration work identically to a static import.
  If the network drops before the module arrives, shows a small retry/close dialog.
-->
<script lang="ts" generics="T">
  import type { Snippet } from 'svelte';

  import type { LazyChunk } from '$lib/chunk-reload.svelte.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { closeOnBack } from '$lib/layout/back.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';
  import * as Dialog from '$lib/ui/dialog/index.js';

  interface Props {
    chunk: LazyChunk<T>;
    open: boolean;
    children: Snippet<[T]>;
  }

  let { chunk, open = $bindable(), children }: Props = $props();

  $effect.pre(() => {
    if (open) chunk.ensure();
  });

  closeOnBack(
    () => open && chunk.failed && !chunk.value,
    () => {
      open = false;
    },
  );
</script>

{#if chunk.value}
  {@render children(chunk.value)}
{:else if open && chunk.failed}
  <Dialog.Root bind:open>
    <Dialog.Content class="max-w-sm">
      <Dialog.Header>
        <Dialog.Title>{m.app_problem_load()}</Dialog.Title>
      </Dialog.Header>
      <Dialog.Footer>
        <Button
          variant="outline"
          class="roomy:min-h-touch"
          onclick={() => {
            open = false;
          }}
        >
          {m.ui_close()}
        </Button>
        <Button
          class="roomy:min-h-touch"
          onclick={() => {
            chunk.ensure();
          }}
        >
          {m.app_retry()}
        </Button>
      </Dialog.Footer>
    </Dialog.Content>
  </Dialog.Root>
{/if}
