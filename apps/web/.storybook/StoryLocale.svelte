<script lang="ts">
  import type { Snippet } from 'svelte';

  import * as Tooltip from '$lib/ui/tooltip/index.js';

  let { locale, children }: { locale: string; children: Snippet } = $props();
</script>

<!-- Paraglide's global locale is not a Svelte signal. Recreate locale-dependent
     formatters when the toolbar changes it, including in the existing stories. -->
{#key locale}
  <Tooltip.Provider>
    {@render children()}
  </Tooltip.Provider>
{/key}
