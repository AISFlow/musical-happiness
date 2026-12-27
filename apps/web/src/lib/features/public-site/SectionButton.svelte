<!--
  The button at a heading that copies the link to its section, with its icon and the one it
  has once it did (SiteArticle.svelte shows either). It is drawn once for a page and copied
  for each heading (section-links.ts), so it has neither a name nor a press of its own.
-->
<script lang="ts">
  import CheckIcon from '@lucide/svelte/icons/check';
  import CopyIcon from '@lucide/svelte/icons/copy';

  import { Button } from '$lib/ui/button/index.js';
</script>

<Button variant="ghost" size="icon" data-testid="site-section-copy">
  <CopyIcon class="section-copy" aria-hidden="true" />
  <CheckIcon class="section-copied" aria-hidden="true" />
</Button>
