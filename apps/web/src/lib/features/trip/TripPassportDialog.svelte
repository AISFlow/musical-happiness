<!--
  The passport of a trip: the page as it is printed, in a frame where no script runs, to
  print from there or to save as one HTML file that reads without a connection. On the
  reader's own trip they choose whether the money and the private notes go in; of a trip
  read by its link it has what the link shows now, and there is nothing to choose. The page
  is there at once: the names of the files attached come into it as they are read.
-->
<script lang="ts">
  import DownloadIcon from '@lucide/svelte/icons/download';
  import PrinterIcon from '@lucide/svelte/icons/printer';
  import XIcon from '@lucide/svelte/icons/x';
  import { untrack } from 'svelte';
  import { on } from 'svelte/events';

  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { getLocale } from '$lib/i18n/paraglide/runtime.js';
  import { dateOfInstant } from '$lib/logic/dates.ts';
  import {
    linkLimits,
    passportHtml,
    passportName,
    withinLimits,
  } from '$lib/logic/trip-passport.ts';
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

  let { open = $bindable(), trip, shared, files, locale }: Props = $props();

  /** How many names are asked for at once: the server reads the whole trip for each. */
  const AT_ONCE = 4;
  const uid = $props.id();
  const today = dateOfInstant(Date.now(), browserTimeZone());
  let money = $state(true);
  let privateNotes = $state(true);
  let frame = $state<HTMLIFrameElement | null>(null);
  /** The names of the files attached read so far; the others are called vouchers. */
  let fileNames = $state.raw<ReadonlyMap<string, string>>(new Map());

  const limits = $derived(shared ? linkLimits(trip) : { money, privateNotes });
  const html = $derived(
    passportHtml(tripPassport({ trip, limits, fileNames, language: getLocale(), locale, today })),
  );

  // Closed, the dialog stays on the page behind its button: it follows the trip no more.
  $effect(() => {
    if (!open) return;
    let alive = true;
    const all = attachedFiles(withinLimits(trip, limits)).map((one) => one.fileId);
    const known = untrack(() => fileNames);
    const ids = [...new Set(all)].filter((id) => !known.has(id));
    const readNames = async (): Promise<void> => {
      for (let at = 0; at < ids.length; at += AT_ONCE) {
        const some = ids.slice(at, at + AT_ONCE);
        const read = await Promise.all(
          some.map(async (id) => [id, (await files.details(id)).name] as const),
        );
        if (!alive) return;
        fileNames = new Map([...fileNames, ...read]);
      }
    };
    void readNames();
    return () => {
      alive = false;
    };
  });

  /** The page the frame has drawn: a newer one, which may tell less, takes a moment to come. */
  let drawn: string | undefined;
  /** Print was pressed before the newest page was drawn. */
  let printing = false;
  /** How far down the reader is in the page, which a newer one takes up. */
  let scrolled = 0;
  $effect.pre(() => {
    if (open && html !== drawn && drawn !== undefined && frame?.srcdoc === drawn) {
      scrolled = frame.contentWindow?.scrollY ?? 0;
    }
  });

  function print(): void {
    printing = drawn !== html;
    if (!printing) frame?.contentWindow?.print();
  }

  function onEscape(event: KeyboardEvent): void {
    if (event.key !== 'Escape') return;
    event.preventDefault();
    open = false;
  }

  /** Keys pressed in the page stay in it: Escape is taken there to close the dialog, as beside it. */
  function follow(node: HTMLIFrameElement): () => void {
    let leavePage: (() => void) | undefined;
    const leaveFrame = on(node, 'load', () => {
      leavePage?.();
      const page = node.contentDocument;
      leavePage = page ? on(page, 'keydown', onEscape) : undefined;
      drawn = node.srcdoc;
      if (scrolled > 0) node.contentWindow?.scrollTo(0, scrolled);
      if (printing) print();
    });
    return () => {
      leaveFrame();
      leavePage?.();
    };
  }

  function save(): void {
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
      srcdoc={html}
      data-testid="trip-passport-preview"
      {@attach follow}
    ></iframe>
    <Dialog.Footer>
      <Button
        variant="outline"
        class="roomy:min-h-touch"
        data-testid="trip-passport-save"
        onclick={save}
      >
        <DownloadIcon />
        {m.trip_passport_save()}
      </Button>
      <Button class="roomy:min-h-touch" data-testid="trip-passport-print" onclick={print}>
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
