<!--
  The entry of a booking page's address (`/book/<token>`): the page of office
  hours, without an account or a workspace, its calls fetched with it.
  Another token in the address is another page, read anew.
-->
<script lang="ts">
  import BookingApp from '$lib/features/booking/BookingApp.svelte';

  import { startPublicBookings } from './backend.ts';
  import type { Router } from './router.svelte.ts';

  let { router }: { router: Router } = $props();
  const bookings = startPublicBookings();
  const token = $derived(router.route.kind === 'book' ? router.route.bookToken : '');
</script>

{#key token}
  <BookingApp {bookings} {token} />
{/key}
