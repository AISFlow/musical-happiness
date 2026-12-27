<!--
  Opens the passport of a trip (`TripPassportDialog`), whose code is fetched the first time.
  Each opening is of the trip as it is then.
-->
<script lang="ts" module>
  import { LazyChunk } from '$lib/chunk-reload.svelte.ts';

  const passportChunk = new LazyChunk(() => import('./TripPassportDialog.svelte'));
</script>

<script lang="ts">
  import BookOpenIcon from '@lucide/svelte/icons/book-open';

  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import LazyDialog from '$lib/components/lazy-dialog/LazyDialog.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';

  import type { TripFiles } from './trip-files.ts';
  import type { TripShown } from './trip-format.ts';

  interface Props {
    trip: TripShown;
    /** The trip is read by its link. */
    shared: boolean;
    files: TripFiles;
    locale: string;
  }

  let { trip, shared, files, locale }: Props = $props();

  let open = $state(false);
  let opened = $state.raw<{ trip: TripShown }>();
</script>

<IconButton
  label={m.trip_passport()}
  data-testid="trip-passport-open"
  onclick={() => {
    opened = { trip };
    open = true;
  }}
>
  <BookOpenIcon />
</IconButton>

<LazyDialog chunk={passportChunk} bind:open>
  {#snippet children(TripPassportDialog)}
    {#if opened}
      {#key opened}
        <TripPassportDialog bind:open trip={opened.trip} {shared} {files} {locale} />
      {/key}
    {/if}
  {/snippet}
</LazyDialog>
