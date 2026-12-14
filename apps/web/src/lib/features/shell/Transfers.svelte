<!--
  Everything on its way between the page and the server (state/transfers.svelte.ts):
  exports, imports, and uploads of the workspace shown. Active, failed, unanswered,
  noted, or F8-reached transfers stay above dialogs (`z-60`); once all shown transfers
  are settled cleanly they drop below other dialogs (`z-45`), while remaining hoverable
  above a standalone open card dialog. On narrow windows (`< 40rem`) it lifts above
  problems, open card composers, and Knowledge Graph's bottom summary (stepping aside
  while typing, while a bottom sheet is open, or while settled over graph-summary).
  F8 reaches the stack from anywhere (including open dialogs) and Escape returns focus
  without closing the dialog. Only starts, ends, and failures are logged for screen readers.
-->
<script lang="ts">
  import ChevronDownIcon from '@lucide/svelte/icons/chevron-down';
  import XIcon from '@lucide/svelte/icons/x';
  import { flushSync, untrack } from 'svelte';
  import type { Attachment } from 'svelte/attachments';
  import { on } from 'svelte/events';
  import { MediaQuery } from 'svelte/reactivity';

  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { inField } from '$lib/keys.ts';
  import type { Transfer } from '$lib/state/transfers.svelte.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';

  import TransferAsk from './TransferAsk.svelte';
  import TransferCard from './TransferCard.svelte';
  import { transferSaying, underWay, uploadsLabel } from './transfer-words.ts';

  let { workspace }: { workspace: Workspace } = $props();

  const uid = $props.id();
  /** More uploads than this at once are one card. */
  const GROUP_OVER = 4;
  /** At the bottom right, rather than across the top bar (Tailwind's `sm`). */
  const wide = new MediaQuery('min-width: 40rem', true);

  const shown = $derived(workspace.transfers.of(workspace.info?.id));
  const archives = $derived(shown.filter((one) => one.kind !== 'upload'));
  const uploads = $derived(shown.filter((one) => one.kind === 'upload'));
  const grouped = $derived(uploads.length > (wide.current ? GROUP_OVER : 1));
  const running = $derived(uploads.filter(underWay));
  /** Not uploaded: one kept is in already (`kept`), and is not counted with them. */
  const failed = $derived(
    uploads.filter((one) => one.failure !== undefined && one.failure !== 'kept'),
  );
  /** Every shown transfer finished cleanly and will auto-dismiss. */
  const allSettled = $derived(
    shown.length > 0 &&
      shown.every((one) => one.finished && !one.failure && !one.unanswered && !one.note),
  );
  /** Pixels needed to clear Knowledge Graph's bottom summary on narrow viewports. */
  let graphSummaryLift = $state(0);

  $effect(() => {
    if (shown.length === 0 || wide.current) {
      graphSummaryLift = 0;
      return;
    }
    let observed: HTMLElement | null = null;
    let resize: ResizeObserver | undefined;
    const measure = (): void => {
      const summary = document.querySelector<HTMLElement>("[data-testid='graph-summary']");
      if (summary !== observed) {
        if (observed) resize?.unobserve(observed);
        observed = summary;
        if (observed) resize?.observe(observed);
      }
      if (!summary) {
        graphSummaryLift = 0;
        return;
      }
      const rect = summary.getBoundingClientRect();
      const height = Math.ceil(rect.height || summary.offsetHeight);
      const clearance =
        height > 0 && rect.top > 0 && rect.bottom > 0 && rect.bottom <= window.innerHeight
          ? Math.ceil(window.innerHeight - rect.top)
          : height;
      graphSummaryLift = height > 0 ? Math.max(height, clearance) : 0;
    };
    if (typeof ResizeObserver !== 'undefined') resize = new ResizeObserver(measure);
    measure();
    const stopResize = on(window, 'resize', measure);
    const mutations = new MutationObserver(measure);
    mutations.observe(document.body, {
      childList: true,
      subtree: true,
      attributes: true,
      attributeFilter: ['data-open', 'data-testid'],
    });
    return () => {
      stopResize();
      mutations.disconnect();
      resize?.disconnect();
      graphSummaryLift = 0;
    };
  });

  /** The transfer, or the group of uploads, the reader is asked about giving up. */
  let asking = $state<number | 'group'>();
  /** The group's list of each upload is shown. */
  let opened = $state(false);

  // The server took the one asked about: its Stop is gone, and the question with it, not
  // to come back (and take the focus) when the server gives it back to wait for room.
  $effect.pre(() => {
    const asked = asking;
    if (typeof asked !== 'number') return;
    if (shown.some((one) => one.id === asked && one.finishing)) asking = undefined;
  });
  let stack = $state<HTMLElement>();
  /** Where the focus was when F8 brought it into the stack. */
  let cameFrom: HTMLElement | undefined;
  /** The focus is in a field: a narrow window keeps its bottom for what is written. */
  let writing = $state(false);
  /** F8 brought the focus in: shown, where an open sheet would have it aside, while it is there. */
  let reached = $state(false);

  /**
   * The last saying as the workspace `_shown` came to be shown, or the page:
   * what it says is not said again. Read again only when another is shown.
   */
  function saidBefore(_shown: string | undefined): number {
    return untrack(() => workspace.transfers.said.at(-1)?.key ?? 0);
  }
  // Of the id: the workspace's info is replaced with the same id too, which shows no other.
  const shownId = $derived(workspace.info?.id);
  const since = $derived(saidBefore(shownId));
  /** The starts, ends and failures of the workspace shown since, for a screen reader. */
  const sayings = $derived.by(() => {
    // Read first: with nothing said yet, the filter would not ask.
    const after = since;
    return workspace.transfers.said.filter(
      ({ key, transfer }) =>
        key > after && (transfer.workspaceId === undefined || transfer.workspaceId === shownId),
    );
  });

  const groupLabel = $derived(uploadsLabel(running.length, failed.length, uploads.length));
  const groupDone = $derived(running.reduce((sum, one) => sum + one.done, 0));
  const groupTotal = $derived(running.reduce((sum, one) => sum + one.total, 0));

  /**
   * Where the focus goes from transfers that go (`leaving`, or gone already): to the
   * next one's close, or back to where F8 brought it from, or into the open dialog:
   * not to the page, from where Escape would close the dialog.
   */
  function refocus(leaving?: Element): void {
    const closes = stack?.querySelectorAll<HTMLElement>('[data-close]') ?? [];
    const next = [...closes].find((one) => !leaving?.contains(one));
    const dialogs = document.querySelectorAll<HTMLElement>('[role="dialog"]');
    const back = next ?? (cameFrom?.isConnected ? cameFrom : [...dialogs].at(-1));
    if (!next) cameFrom = undefined;
    back?.focus();
  }

  // One that goes of itself with the focus in it (an import the server refused once it
  // held it): the focus goes on before its card does, as it would from a dismissal.
  $effect.pre(() => {
    const ids = new Set(shown.map((one) => one.id));
    untrack(() => {
      const card = document.activeElement?.closest<HTMLElement>('[data-id]');
      if (!card || !stack?.contains(card) || ids.has(Number(card.dataset.id))) return;
      refocus(card);
    });
  });

  /** Takes transfers out of sight; where the focus was on one of them, it goes on (`refocus`). */
  function dismiss(ids: readonly number[]): void {
    const had = stack?.contains(document.activeElement) ?? false;
    flushSync(() => {
      for (const id of ids) workspace.transfers.dismiss(id);
    });
    // Moved on already, where its card went before it.
    if (!had || (document.activeElement && document.activeElement !== document.body)) return;
    refocus();
  }

  /** One under way is asked about first; an ended one goes. */
  function close(transfer: Transfer): void {
    if (underWay(transfer)) asking = transfer.id;
    else dismiss([transfer.id]);
  }

  /** Gives up what was asked about, or keeps it going, the focus back on its button. */
  function answer(stop: boolean): void {
    const asked = asking;
    if (stop) {
      asking = undefined;
      if (asked === 'group') dismiss(running.map((one) => one.id));
      else if (asked !== undefined) dismiss([asked]);
      return;
    }
    const at = asked === 'group' ? '[data-transfer-group]' : `[data-id="${String(asked)}"]`;
    stack?.querySelector<HTMLElement>(`${at} [data-close]`)?.focus();
    asking = undefined;
  }

  function closeGroup(): void {
    if (running.length > 0) asking = 'group';
    else dismiss(uploads.map((one) => one.id));
  }

  /**
   * F8 brings the focus into the stack, to its first button, or the line of one the
   * server is finishing, which has none (TransferCard).
   */
  function reach(event: KeyboardEvent): void {
    if (event.key !== 'F8' || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) {
      return;
    }
    const first = stack?.querySelector<HTMLElement>('button, p[tabindex]');
    if (!first) return;
    event.preventDefault();
    const active = document.activeElement;
    if (active instanceof HTMLElement && !stack?.contains(active)) cameFrom = active;
    // Shown again first, where a narrow window had it step aside for a field, or a sheet;
    // `getBoundingClientRect()` updates layout even while stylesheets in `<head>` load (WebKit).
    flushSync(() => {
      writing = false;
      reached = true;
    });
    stack?.getBoundingClientRect();
    first.focus();
  }

  /**
   * The focus in the stack is the stack's: an open dialog does not take it
   * back (Bits UI's trap and its focus outside listen on the document, which a
   * focus stopped on the window does not reach), and Escape there takes it back
   * to where it was, or into the open dialog (TransferAsk answers it first):
   * it does not close the dialog.
   */
  const ownFocus: Attachment<HTMLElement> = (element) => {
    const stops = [
      on(
        window,
        'focusin',
        (event) => {
          if (element.contains(event.target as Node | null)) event.stopImmediatePropagation();
        },
        { capture: true },
      ),
      on(element, 'keydown', (event) => {
        if (event.key !== 'Escape') return;
        const dialogs = element.ownerDocument.querySelectorAll<HTMLElement>('[role="dialog"]');
        const back = cameFrom?.isConnected ? cameFrom : [...dialogs].at(-1);
        cameFrom = undefined;
        // Nothing to go back to: Escape is the page's.
        if (!back) return;
        event.stopPropagation();
        back.focus();
      }),
    ];
    return () => {
      for (const stop of stops) stop();
    };
  };

  /**
   * The finished stay while a mouse is over the stack or the focus in it (asked
   * when one would go: a focused button that goes takes no event with it), and
   * their whole moment once it leaves. A finger's touch rests nowhere.
   */
  const holding: Attachment<HTMLElement> = (element) => {
    const { transfers } = workspace;
    let over = false;
    const stopHolding = transfers.holdWhile(
      () => over || element.contains(element.ownerDocument.activeElement),
    );
    const stops = [
      // A press here is no press outside an open dialog: Bits UI lets a stopped one be.
      on(element, 'pointerdown', (event) => {
        event.stopPropagation();
      }),
      on(element, 'pointerenter', (event) => {
        over = event.pointerType === 'mouse';
      }),
      on(element, 'pointerleave', () => {
        over = false;
        transfers.restart();
      }),
      on(element, 'focusout', (event) => {
        if (!element.contains(event.relatedTarget as Node | null)) transfers.restart();
      }),
    ];
    return () => {
      for (const stop of stops) stop();
      stopHolding();
    };
  };
</script>

<svelte:window onkeydown={reach} />

<svelte:document
  onfocusin={(event: FocusEvent) => {
    writing = inField(event.target) && !stack?.contains(event.target as Node);
    // Outside the stack (a focus inside it does not come here, `ownFocus`): one that went
    // with the last of it took no focusout along.
    reached = false;
  }}
  onfocusout={() => {
    writing = false;
  }}
/>

<!-- In the page from the start: a live region that appears with its words is often not read.
     A line each, added: two said at once are both read, and the same words again are read again. -->
<div class="sr-only" role="log" data-testid="transfers-said">
  {#each sayings as one (one.key)}
    <p>{transferSaying(one.transfer)}</p>
  {/each}
</div>

{#if shown.length > 0}
  <section
    bind:this={stack}
    aria-label={m.shell_transfers_label()}
    class="pointer-events-none fixed right-[calc(0.75rem+var(--safe-right))] bottom-[calc(var(--transfers-lift)+var(--safe-bottom)+var(--keyboard))] left-[calc(0.75rem+var(--safe-left))] data-writing:max-sm:hidden sm:right-[calc(1rem+var(--safe-right))] sm:left-auto sm:w-[22rem]"
    style:--graph-summary-lift={graphSummaryLift > 0 ? `${String(graphSummaryLift)}px` : undefined}
    data-testid="transfers"
    data-transfers
    data-print-hide
    data-settled={allSettled ? '' : undefined}
    data-writing={writing ? '' : undefined}
    data-reached={reached ? '' : undefined}
    onfocusout={(event) => {
      // The window left for another (Alt+Tab): the focus comes back here, shown.
      if (!document.hasFocus()) return;
      if (!stack?.contains(event.relatedTarget as Node | null)) reached = false;
    }}
    {@attach holding}
    {@attach ownFocus}
  >
    <ul
      class="grid max-h-[calc(100dvh-var(--transfers-lift)-var(--safe-bottom)-var(--keyboard)-1rem)] gap-2 overflow-y-auto"
    >
      {#each archives as transfer (transfer.id)}
        <TransferCard
          {transfer}
          asking={asking === transfer.id}
          onClose={() => {
            close(transfer);
          }}
          onAnswer={answer}
        />
      {/each}
      {#if grouped}
        <li
          class="pointer-events-auto grid gap-1.5 rounded-md border bg-popover p-3 text-sm text-popover-foreground shadow-md max-sm:p-2"
          data-transfer-group={uploads.length}
        >
          <div class="flex items-center gap-2">
            <p class="min-w-0 flex-1">
              {groupLabel}
              {#if running.length > 0 && failed.length > 0}
                <span class="text-destructive">
                  · {m.shell_uploads_failed({ count: failed.length })}
                </span>
              {/if}
            </p>
            <Button
              variant="ghost"
              size="sm"
              class="-my-1 roomy:min-h-touch"
              aria-expanded={opened}
              aria-controls="{uid}-each"
              onclick={() => {
                opened = !opened;
              }}
            >
              {m.shell_uploads_each()}
              <ChevronDownIcon
                class={['motion-safe:transition-transform', opened && 'rotate-180']}
                aria-hidden="true"
              />
            </Button>
            <IconButton
              label={running.length > 0
                ? m.shell_uploads_stop_all()
                : m.shell_uploads_dismiss_all()}
              class="-my-1 -mr-1 size-6"
              data-close
              onclick={closeGroup}
            >
              <XIcon />
            </IconButton>
          </div>
          {#if asking === 'group' && running.length > 0}
            <TransferAsk onAnswer={answer} />
          {:else if running.length > 0}
            <progress
              class="h-1.5 w-full accent-primary"
              max={groupTotal || undefined}
              value={groupTotal ? groupDone : undefined}
              aria-label={groupLabel}
            ></progress>
          {/if}
          {#if opened}
            <ul id="{uid}-each" class="max-h-[min(20rem,50dvh)] overflow-y-auto">
              {#each uploads as transfer (transfer.id)}
                <TransferCard
                  {transfer}
                  row
                  asking={asking === transfer.id}
                  onClose={() => {
                    close(transfer);
                  }}
                  onAnswer={answer}
                />
              {/each}
            </ul>
          {/if}
        </li>
      {:else}
        {#each uploads as transfer (transfer.id)}
          <TransferCard
            {transfer}
            asking={asking === transfer.id}
            onClose={() => {
              close(transfer);
            }}
            onAnswer={answer}
          />
        {/each}
      {/if}
    </ul>
  </section>
{/if}

<style>
  /* Clear of a line of problems (app/Problems.svelte), which spans a narrow window.
     Active, failed, unanswered, noted, and F8-reached transfers stay above dialogs (`z-50`). */
  section {
    --transfers-lift: 4.5rem;
    z-index: 60;
  }

  /* Settled auto-dismissing transfers drop below modals until reached by F8. */
  section[data-settled]:not([data-reached]) {
    z-index: 45;
  }

  /* Keep settled upload confirmations hoverable above a standalone open card dialog. */
  :global(:root:has([data-card-dialog]:not([data-state='closed'])))
    section[data-settled]:not([data-reached]) {
    z-index: 60;
  }

  /* Drop below any other modal dialog or alert open on the page or over a card dialog. */
  :global(
      :root:has(
        [role='dialog']:not([data-card-dialog], [data-state='closed']),
        [aria-modal='true']:not([data-card-dialog], [data-state='closed']),
        [role='alertdialog']:not([data-state='closed'])
      )
    )
    section[data-settled]:not([data-reached]) {
    z-index: 45;
  }

  @media (min-width: 40rem) {
    section {
      --transfers-lift: 1rem;
    }
  }

  /* Above the round "New" button of a folded board header (ViewHeader.svelte). */
  :global(:root:has([data-testid='new-card'][data-round])) section {
    --transfers-lift: 5.5rem;
  }

  /* Above the comment field, the last row of an open card. */
  :global(:root:has([data-card-dialog])) section {
    --transfers-lift: 6.5rem;
  }

  /* Clear of Knowledge Graph's bottom summary card on narrow viewports. */
  @media (max-width: 39.99rem) {
    :global(:root:has([data-testid='graph-summary'])) section[data-settled]:not([data-reached]) {
      display: none;
    }

    :global(:root:has([data-testid='graph-summary'])) section {
      --transfers-lift: min(
        calc(var(--graph-summary-lift, 0px) + 1rem),
        calc(100dvh - var(--safe-bottom) - var(--keyboard) - 5.5rem)
      );
    }
  }

  /* Aside while a sheet is open from the bottom (BottomSheet): back when it closes, or reached. */
  :global(:root:has([data-slot='sheet-content'][data-side='bottom'])) section:not([data-reached]) {
    display: none;
  }
</style>
