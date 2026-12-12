<!--
  A document the studio does not show, in its place: why, and "Try again";
  or, for a Hangul document where the server opens none, what the viewer
  says of it (ViewerNotice.svelte), its newest version offered as a download.
-->
<script lang="ts">
  import DownloadIcon from '@lucide/svelte/icons/download';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { saveBlob } from '$lib/save.ts';
  import { Button } from '$lib/ui/button/index.js';

  import type { StudioDocument } from './studio-document.svelte.ts';
  import type { OpenStatus } from './studio-status.ts';

  interface Props {
    doc: StudioDocument;
    reason: Extract<OpenStatus, { name: 'failed' }>['reason'];
  }

  let { doc, reason }: Props = $props();

  const FAILED = {
    missing: m.documentStudio_failed_missing,
    unreadable: m.documentStudio_failed_unreadable,
    unsupported: m.documentStudio_failed_unsupported,
    encoding: m.documentStudio_failed_encoding,
    'too-large': m.documentStudio_failed_too_large,
    'hangul-off': m.viewer_hangul_off,
  } as const;

  /** Whether the last download found the version's bytes unreadable. */
  let unread = $state(false);

  /** The newest version, saved under the document's name; said so where it cannot be read. */
  async function download(): Promise<void> {
    const { name, source } = doc;
    const current = doc.list?.current;
    if (!current || !source) return;
    unread = false;
    try {
      const blob = await source.bytes(current.version);
      if (blob) saveBlob(blob, name);
      else unread = true;
    } catch {
      unread = true;
    }
  }
</script>

<div
  class="grid h-full place-items-center p-6 text-center"
  role="alert"
  data-testid="studio-failed"
>
  <div class="grid justify-items-center gap-3">
    <p class="font-medium">{FAILED[reason]()}</p>
    {#if reason === 'hangul-off'}
      <p class="text-muted-foreground">{m.viewer_download_instead()}</p>
      <Button
        variant="outline"
        class="roomy:min-h-touch"
        data-testid="studio-download"
        onclick={() => {
          void download();
        }}
      >
        <DownloadIcon data-icon="inline-start" aria-hidden="true" />
        {m.viewer_download()}
      </Button>
      {#if unread}
        <p class="text-muted-foreground" data-testid="studio-download-unread">
          {m.documentStudio_failed_unreadable()}
        </p>
      {/if}
    {:else}
      <Button
        variant="outline"
        class="roomy:min-h-touch"
        onclick={() => {
          void doc.reload();
        }}
      >
        {m.documentStudio_retry()}
      </Button>
    {/if}
  </div>
</div>
