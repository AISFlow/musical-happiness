<script lang="ts">
  import type { Snippet } from 'svelte';

  import * as Tooltip from '$lib/ui/tooltip/index.js';

  import { provideStoryGlobals } from './story-globals.ts';

  let {
    locale = 'en',
    theme = 'light',
    density = 'compact',
    textSize = '100',
    children,
  }: {
    locale?: 'en' | 'ko';
    theme?: 'light' | 'dark';
    density?: 'compact' | 'comfortable';
    textSize?: string;
    children: Snippet;
  } = $props();

  provideStoryGlobals({
    get locale() {
      return locale;
    },
    get theme() {
      return theme;
    },
    get density() {
      return density;
    },
    get textSize() {
      return textSize;
    },
  });
</script>

<!-- Paraglide's global locale is not a Svelte signal. Recreate locale-dependent
     formatters and screen fixtures cleanly whenever the toolbar toggles locale. -->
{#key locale}
  <Tooltip.Provider>
    {@render children()}
  </Tooltip.Provider>
{/key}
