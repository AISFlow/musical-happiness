<!-- The years of a diary's day in outline, while the diary or that day is being read. -->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
</script>

<div class="flex flex-col gap-3 py-4" role="status" data-testid="diary-skeleton">
  <span class="sr-only">{m.app_loading()}</span>
  {#each [0, 1, 2] as slot (slot)}
    <div class="grid animate-pulse gap-2 border-t pt-4 first:border-t-0" aria-hidden="true">
      <div class="h-5 w-24 rounded bg-muted"></div>
      <div class="h-12 w-full rounded bg-muted/60"></div>
    </div>
  {/each}
</div>
