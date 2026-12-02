<!--
  The viewer's "Open in the editing page" (전용 편집 페이지에서 열기): where the
  file can be edited in the document studio, the viewer closes and the studio
  opens on it. Nothing where it cannot (`onOpen` not given).
-->
<script lang="ts">
  import SquareArrowUpRightIcon from '@lucide/svelte/icons/square-arrow-up-right';

  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';

  interface Props {
    onOpen?: (() => void) | undefined;
  }

  let { onOpen }: Props = $props();
</script>

{#if onOpen}
  <IconButton
    label={m.documentStudio_open_in_studio()}
    data-testid="file-viewer-studio"
    onclick={onOpen}
  >
    <SquareArrowUpRightIcon aria-hidden="true" />
  </IconButton>
{/if}
