<!--
  The passport of a trip: the page as it is printed, in a frame where no script runs, to
  print from there or to save as one HTML file that reads without a connection. On the
  reader's own trip they choose whether the money and the private notes go in; of a trip
  read by its link it has what the link shows, and there is nothing to choose. The trip is
  the one there was as this opened: one read again meanwhile does not redraw the page.
-->
<script lang="ts">
  import DownloadIcon from '@lucide/svelte/icons/download';
  import PrinterIcon from '@lucide/svelte/icons/printer';
  import XIcon from '@lucide/svelte/icons/x';
  import { untrack } from 'svelte';

  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { getLocale } from '$lib/i18n/paraglide/runtime.js';
  import { dateOfInstant } from '$lib/logic/dates.ts';
  import { linkLimits, passportHtml, passportName } from '$lib/logic/trip-passport.ts';
  import { browserTimeZone } from '$lib/regional.ts';
  import { fileName, saveBlob } from '$lib/save.ts';
  import { Button } from '$lib/ui/button/index.js';
  import { Checkbox } from '$lib/ui/checkbox/index.js';
  import * as Dialog from '$lib/ui/dialog/index.js';

  import type { TripFiles } from './trip-files.ts';
  import type { TripShown } from './trip-format.ts';
  import { attachedFiles, tripPassport } from './trip-passport-content.ts';

  interface Props {
    open: boolean;
    trip: TripShown;
    /** The trip is read by its link: only what the link shows goes in. */
    shared: boolean;
    files: TripFiles;
    locale: string;
  }

  let { open = $bindable(), trip: given, shared, files, locale }: Props = $props();

  const uid = $props.id();
  const trip = untrack(() => given);
  const today = dateOfInstant(Date.now(), browserTimeZone());
  let money = $state(true);
  let privateNotes = $state(true);
  let frame = $state<HTMLIFrameElement | null>(null);
  /** The names of the files attached, once read; they are not known at first. */
  let fileNames = $state.raw<ReadonlyMap<string, string>>();

  $effect(() => {
    let alive = true;
    const ids = [...new Set(attachedFiles(trip).map((one) => one.fileId))];
    void Promise.all(ids.map(async (id) => [id, (await files.details(id)).name] as const)).then(
      (read) => {
        if (alive) fileNames = new Map(read);
      },
    );
    return () => {
      alive = false;
    };
  });

  const html = $derived(
    fileNames &&
      passportHtml(
        tripPassport({
          trip,
          limits: untrack(() => shared) ? linkLimits(trip) : { money, privateNotes },
          fileNames,
          language: getLocale(),
          locale,
          today,
        }),
      ),
  );

  function save(): void {
    if (html === undefined) return;
    const name = fileName(passportName(trip.container.title), '.html', 'passport');
    saveBlob(new Blob([html], { type: 'text/html;charset=utf-8' }), name);
  }
</script>

<Dialog.Root bind:open>
  <Dialog.Content
    class="flex max-h-[calc(100dvh-2rem-var(--safe-top)-var(--safe-bottom)-var(--keyboard))] flex-col gap-3 overflow-hidden sm:max-w-3xl"
    data-testid="trip-passport"
    showCloseButton={false}
  >
    <Dialog.Header class="flex-row items-start gap-2">
      <div class="grid min-w-0 flex-1 gap-1.5">
        <Dialog.Title>{m.trip_passport()}</Dialog.Title>
        <Dialog.Description>{m.trip_passport_hint()}</Dialog.Description>
      </div>
      <!-- The window's own close is too small for a finger: this one grows to a touch's size. -->
      <Dialog.Close>
        {#snippet child({ props }: { props: Record<string, unknown> })}
          <IconButton {...props} label={m.ui_close()} class="-mt-1 -mr-1 shrink-0">
            <XIcon />
          </IconButton>
        {/snippet}
      </Dialog.Close>
    </Dialog.Header>
    {#if !shared}
      <div class="choices" role="group" aria-label={m.trip_passport_include()}>
        <label for={`${uid}-money`}>
          <Checkbox
            id={`${uid}-money`}
            bind:checked={money}
            data-testid="trip-passport-with-money"
          />
          {m.trip_passport_money()}
        </label>
        <label for={`${uid}-notes`}>
          <Checkbox
            id={`${uid}-notes`}
            bind:checked={privateNotes}
            data-testid="trip-passport-with-notes"
          />
          {m.trip_passport_private()}
        </label>
      </div>
    {/if}
    <iframe
      bind:this={frame}
      title={m.trip_passport_preview()}
      sandbox="allow-same-origin allow-modals allow-popups allow-popups-to-escape-sandbox"
      srcdoc={html ?? ''}
      aria-busy={html === undefined}
      data-testid="trip-passport-preview"
    ></iframe>
    <Dialog.Footer>
      <Button
        variant="outline"
        class="roomy:min-h-touch"
        aria-disabled={html === undefined}
        data-testid="trip-passport-save"
        onclick={save}
      >
        <DownloadIcon />
        {m.trip_passport_save()}
      </Button>
      <Button
        class="roomy:min-h-touch"
        aria-disabled={html === undefined}
        data-testid="trip-passport-print"
        onclick={() => {
          if (html !== undefined) frame?.contentWindow?.print();
        }}
      >
        <PrinterIcon />
        {m.trip_passport_print()}
      </Button>
    </Dialog.Footer>
  </Dialog.Content>
</Dialog.Root>

<style>
  .choices {
    display: flex;
    flex-wrap: wrap;
    gap: 0 1.25rem;
    font-size: var(--text-sm);
  }
  .choices label {
    display: inline-flex;
    gap: 0.5rem;
    align-items: center;
    min-height: 2.75rem;
  }
  /* The page's own colours are the system's (`Canvas`), as they are on paper. */
  iframe {
    flex: 1 1 60dvh;
    width: 100%;
    min-height: 0;
    border: 1px solid var(--border);
    border-radius: var(--radius-md);
    color-scheme: light;
  }
</style>
