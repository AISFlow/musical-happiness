<!--
  Renders a `LazyChunk` once its module arrives, showing the standard loading
  placeholder on first fetch and a retry button if the network dropped.
-->
<script lang="ts" generics="T">
  import { untrack, type Snippet } from 'svelte';

  import { reloadForNewVersion, staleBuild, type LazyChunk } from '$lib/chunk-reload.svelte.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { Button } from '$lib/ui/button/index.js';

  interface Props {
    chunk: LazyChunk<T>;
    /** Full-viewport fallback when rendered directly inside `#app` (`page.attach`). */
    fullPage?: boolean;
    children: Snippet<[T]>;
  }

  let { chunk, fullPage = false, children }: Props = $props();

  $effect.pre(() => {
    const current = chunk;
    untrack(() => {
      current.ensure();
    });
  });
</script>

{#if chunk.value}
  {@render children(chunk.value)}
{:else if chunk.failed}
  <div class={['grid place-items-center p-6 text-center', fullPage ? 'min-h-dvh' : 'h-full']}>
    <div>
      <p class="text-muted-foreground" role="alert">
        {staleBuild.detected ? m.app_new_version() : m.app_problem_load()}
      </p>
      {#if staleBuild.detected}
        <Button
          class="mt-4 roomy:min-h-touch"
          onclick={() => {
            void reloadForNewVersion();
          }}
        >
          {m.app_reload()}
        </Button>
      {:else}
        <Button
          class={['mt-4 roomy:min-h-touch', chunk.loading && 'opacity-60']}
          aria-busy={chunk.loading || undefined}
          aria-disabled={chunk.loading || undefined}
          onclick={() => {
            chunk.retry();
          }}
        >
          {m.app_retry()}
        </Button>
      {/if}
    </div>
  </div>
{:else}
  <div class={['grid place-items-center p-6', fullPage ? 'min-h-dvh' : 'h-full']}>
    <p class="text-muted-foreground" role="status">{m.app_loading()}</p>
  </div>
{/if}
