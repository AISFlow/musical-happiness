<!--
  The link to a section the browser would not copy, selected to be copied by hand: over
  the foot of the window, so that it is seen from whichever heading it was asked at. The
  focus goes to it, which reads out why it is there; `onclose` puts it back.
-->
<script lang="ts">
  import XIcon from '@lucide/svelte/icons/x';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import IconButton from '$lib/components/icon-button/IconButton.svelte';

  let { link, onclose }: { link: string; onclose: () => void } = $props();

  const uid = $props.id();

  /** Another link asked for while this is open is selected in its turn. */
  function select(field: HTMLInputElement): void {
    field.value = link;
    field.focus({ preventScroll: true });
    field.select();
  }
</script>

<div class="refused" data-testid="site-section-refused" data-print-hide>
  <label for="{uid}-link">{m.public_site_section_refused()}</label>
  <div class="row">
    <input
      id="{uid}-link"
      readonly
      data-testid="site-section-link"
      onfocus={(event: FocusEvent) => {
        (event.currentTarget as HTMLInputElement).select();
      }}
      onkeydown={(event: KeyboardEvent) => {
        if (event.key === 'Escape') onclose();
      }}
      {@attach select}
    />
    <IconButton label={m.site_clone_close()} onclick={onclose}><XIcon /></IconButton>
  </div>
</div>

<style>
  .refused {
    position: fixed;
    inset-block-end: calc(1rem + var(--safe-bottom));
    inset-inline: 1rem;
    z-index: 25;
    display: grid;
    gap: 0.5rem;
    max-inline-size: 32rem;
    margin-inline: auto;
    padding: 0.75rem 1rem;
    border: 1px solid var(--border);
    border-radius: 12px;
    background: var(--popover);
    color: var(--popover-foreground);
    font-size: 0.875rem;
  }
  .row {
    display: flex;
    align-items: center;
    gap: 0.5rem;
  }
  input {
    flex: 1;
    min-inline-size: 0;
    min-block-size: 2.75rem;
    padding-inline: 0.75rem;
    border: 1px solid var(--input-border);
    border-radius: 8px;
    background: var(--background);
    color: var(--foreground);
    /* Smaller, and iOS zooms the page in on it. */
    font-size: 1rem;
  }
  input:focus-visible {
    outline: 2px solid var(--ring);
    outline-offset: 2px;
  }
</style>
