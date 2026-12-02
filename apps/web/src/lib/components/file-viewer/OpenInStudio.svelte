<!--
  The viewer's "Open in the editing page" (전용 편집 페이지에서 열기): for a
  file the document studio edits (a Word or Hangul document, here) that the
  reader may write a version of, the viewer closes and the studio opens on
  it. Where the viewer was opened without its versions (a body's file
  block), whether the reader may write is not known here: the studio says
  so when not. Nothing for another file, for one the reader may not write,
  or where the viewer was opened with no place for it (its `place` or
  `onOpen` not given). Decided here, in the viewer's own
  chunk, so that what opens the viewer carries none of it.
-->
<script lang="ts">
  import SquareArrowUpRightIcon from '@lucide/svelte/icons/square-arrow-up-right';

  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import type { FilePlace, ViewedFile } from '$lib/file-viewer/session.svelte.ts';
  import { studioKindOf } from '$lib/file-viewer/studio.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';

  interface Props {
    file: ViewedFile;
    canWrite: boolean | undefined;
    onOpen?: ((place: FilePlace) => void) | undefined;
  }

  let { file, canWrite, onOpen }: Props = $props();

  const place = $derived(canWrite !== false && studioKindOf(file.name) ? file.place : undefined);
</script>

{#if onOpen && place}
  <IconButton
    label={m.documentStudio_open_in_studio()}
    data-testid="file-viewer-studio"
    onclick={() => {
      onOpen(place);
    }}
  >
    <SquareArrowUpRightIcon aria-hidden="true" />
  </IconButton>
{/if}
