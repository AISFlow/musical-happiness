<!--
  The booking pages of office hours the reader hosts on a board, in its share
  dialog: each with whether it offers slots, its link to copy, its settings
  (`BookingPageEditor`), the slots booked through it (`BookedSlots`), a new
  link in one press (the old one opens nothing from then on), and deleting it,
  asked first. A space where nobody hosts pages (a user's own, or the reader a
  guest) shows nothing. The changes of one page are sent one after another,
  each once the one before it is answered, so that its last answer is its
  last change.
-->
<script lang="ts">
  import CalendarClockIcon from '@lucide/svelte/icons/calendar-clock';
  import PencilIcon from '@lucide/svelte/icons/pencil';
  import PlusIcon from '@lucide/svelte/icons/plus';
  import RefreshCwIcon from '@lucide/svelte/icons/refresh-cw';
  import Trash2Icon from '@lucide/svelte/icons/trash-2';
  import { untrack } from 'svelte';

  import ConfirmDialog from '$lib/components/confirm/ConfirmDialog.svelte';
  import CopyButton from '$lib/components/copy-button/CopyButton.svelte';
  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { closeOnBack } from '$lib/layout/back.svelte.ts';
  import type { DisplayContext } from '$lib/logic/format.ts';
  import type { Container } from '$lib/logic/wire.ts';
  import { isBackendError } from '$lib/state/backend.ts';
  import type { BookingPage, BookingPageSettings, Bookings } from '$lib/state/booking-types.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';
  import { Switch } from '$lib/ui/switch/index.js';

  import BookedSlots from './BookedSlots.svelte';
  import BookingPageEditor from './BookingPageEditor.svelte';
  import { hostProblem, newPageSettings } from './booking-host.ts';

  interface Props {
    workspace: Workspace;
    board: Container;
    /** The whole address of a page's address. */
    bookUrl: (token: string) => string;
  }

  let { workspace, board, bookUrl }: Props = $props();
  const uid = $props.id();

  let pages = $state.raw<BookingPage[]>([]);
  /** Whether the space has pages at all: a user's own space and a guest have none. */
  let hosted = $state(false);
  let failure = $state('');
  let told = $state('');
  let editing = $state<string>();
  let showingSlots = $state<string>();
  let creating = $state(false);
  let deleting = $state.raw<BookingPage>();
  let askOpen = $state(false);
  closeOnBack(
    () => askOpen,
    () => {
      askOpen = false;
    },
  );
  /** The last change sent of each page, which its next one waits for. */
  // eslint-disable-next-line svelte/prefer-svelte-reactivity -- consulted, never shown
  const sending = new Map<string, Promise<unknown>>();

  const workspaceId = $derived(workspace.info?.id ?? '');
  const context = $derived<DisplayContext>({
    locale: workspace.locale,
    timeZone: workspace.regional.timeZone,
    hourCycle: workspace.regional.hourCycle,
  });

  async function calls(): Promise<Bookings> {
    const make = workspace.backend.bookings;
    if (!make) throw new Error('the backend has no booking pages');
    return make();
  }

  let loadGen = 0;

  async function load(wsId: string, boardId: string): Promise<void> {
    const gen = ++loadGen;
    if (!wsId) {
      pages = [];
      hosted = false;
      return;
    }
    try {
      const listed = await (await calls()).list(wsId);
      if (gen !== loadGen) return;
      pages = listed.filter((page) => page.boardId === boardId);
      hosted = true;
      failure = '';
    } catch (error) {
      if (gen !== loadGen) return;
      // A space with no pages to host answers as if there were none of it.
      if (!(isBackendError(error) && error.status === 404)) {
        hosted = true;
        failure = m.booking_load_failed();
      } else {
        pages = [];
        hosted = false;
      }
    }
  }

  $effect(() => {
    const wsId = workspaceId;
    const boardId = board.id;
    untrack(() => {
      editing = undefined;
      showingSlots = undefined;
      failure = '';
      told = '';
      void load(wsId, boardId);
    });
    return () => {
      loadGen += 1;
    };
  });

  function inTurn<T>(pageId: string, change: () => Promise<T>): Promise<T> {
    const after = sending.get(pageId) ?? Promise.resolve();
    const sent = after.then(change, change);
    sending.set(pageId, sent);
    const done = () => {
      if (sending.get(pageId) === sent) sending.delete(pageId);
    };
    sent.then(done, done);
    return sent;
  }

  function replace(changed: BookingPage): void {
    pages = pages.some((page) => page.id === changed.id)
      ? pages.map((page) => (page.id === changed.id ? changed : page))
      : [...pages, changed];
  }

  async function act(doing: (calls: Bookings) => Promise<void>): Promise<void> {
    failure = '';
    told = '';
    try {
      await doing(await calls());
    } catch (error) {
      failure = hostProblem(error);
    }
  }

  async function create(): Promise<void> {
    if (creating) return;
    creating = true;
    try {
      await act(async (api) => {
        const made = await api.create(workspaceId, board.id, newPageSettings(context.timeZone));
        replace(made);
        editing = made.id;
      });
    } finally {
      creating = false;
    }
  }

  const toggle = (page: BookingPage, enabled: boolean) =>
    act(async (calls) => {
      replace(await inTurn(page.id, () => calls.update(workspaceId, page.id, { enabled })));
    });

  const rotate = (page: BookingPage) =>
    act(async (calls) => {
      replace(await inTurn(page.id, () => calls.rotate(workspaceId, page.id)));
      told = m.booking_rotated();
    });

  async function save(page: BookingPage, settings: BookingPageSettings): Promise<void> {
    await act(async (calls) => {
      const { enabled: _enabled, ...changed } = settings;
      replace(await inTurn(page.id, () => calls.update(workspaceId, page.id, changed)));
      editing = undefined;
    });
  }

  function confirmed(): void {
    const page = deleting;
    if (!page) return;
    void act(async (calls) => {
      await inTurn(page.id, () => calls.remove(workspaceId, page.id));
      pages = pages.filter((one) => one.id !== page.id);
    });
  }

  const titleOf = (page: BookingPage) => page.title || m.booking_untitled();
</script>

{#if hosted}
  <section
    class="grid gap-3 border-t pt-4"
    aria-labelledby={`${uid}-heading`}
    data-testid="booking-pages"
  >
    <div class="flex items-center justify-between gap-2">
      <h3 id={`${uid}-heading`} class="text-sm font-semibold">{m.booking_title()}</h3>
      <Button
        variant="outline"
        size="sm"
        class="roomy:min-h-touch"
        disabled={creating}
        data-testid="booking-pages-new"
        onclick={() => void create()}
      >
        <PlusIcon aria-hidden="true" />
        {m.booking_new()}
      </Button>
    </div>
    <p class="text-sm text-muted-foreground">{m.booking_lead()}</p>
    {#if pages.length === 0 && !failure}
      <p class="text-sm text-muted-foreground">{m.booking_empty()}</p>
    {/if}
    <ul class="grid gap-2">
      {#each pages as page (page.id)}
        <li class="grid gap-2 rounded-lg border p-3" data-testid="booking-page-item">
          <span class="min-w-0 truncate font-medium">{titleOf(page)}</span>
          <div class="flex flex-wrap items-center gap-1">
            <label class="mr-auto flex min-h-touch items-center gap-2 text-sm">
              <!-- Shows what the server holds: a refused change leaves it as it was. -->
              <Switch
                bind:checked={() => page.enabled, (enabled: boolean) => void toggle(page, enabled)}
                data-testid="booking-page-enabled"
              />
              {m.booking_enabled()}
            </label>
            <CopyButton
              text={bookUrl(page.token)}
              label={m.booking_copy()}
              iconOnly
              variant="ghost"
              testId="booking-page-copy"
            />
            <IconButton
              label={m.booking_slots()}
              aria-expanded={showingSlots === page.id}
              data-testid="booking-page-slots"
              onclick={() => {
                showingSlots = showingSlots === page.id ? undefined : page.id;
              }}
            >
              <CalendarClockIcon aria-hidden="true" />
            </IconButton>
            <IconButton
              label={m.booking_edit()}
              aria-expanded={editing === page.id}
              data-testid="booking-page-edit"
              onclick={() => {
                editing = editing === page.id ? undefined : page.id;
              }}
            >
              <PencilIcon aria-hidden="true" />
            </IconButton>
            <IconButton
              label={m.booking_rotate()}
              data-testid="booking-page-rotate"
              onclick={() => void rotate(page)}
            >
              <RefreshCwIcon aria-hidden="true" />
            </IconButton>
            <IconButton
              label={m.booking_delete()}
              data-testid="booking-page-delete"
              onclick={() => {
                deleting = page;
                askOpen = true;
              }}
            >
              <Trash2Icon aria-hidden="true" />
            </IconButton>
          </div>
          <a
            href={bookUrl(page.token)}
            target="_blank"
            rel="noopener noreferrer"
            class="min-w-0 truncate text-xs text-muted-foreground underline-offset-4 hover:underline"
            data-testid="booking-page-link"
          >
            {bookUrl(page.token)}
          </a>
          {#if editing === page.id}
            <BookingPageEditor
              settings={page}
              locale={workspace.locale}
              onSave={(settings: BookingPageSettings) => save(page, settings)}
              onCancel={() => {
                editing = undefined;
              }}
            />
          {/if}
          {#if showingSlots === page.id}
            <BookedSlots {calls} {workspaceId} pageId={page.id} {context} title={titleOf(page)} />
          {/if}
        </li>
      {/each}
    </ul>
    <p class="text-sm text-muted-foreground empty:hidden" role="status">{told}</p>
    <p class="text-sm text-destructive empty:hidden" role="alert" data-testid="booking-failure">
      {failure}
    </p>
  </section>

  <ConfirmDialog
    bind:open={askOpen}
    title={m.booking_delete_title({ title: deleting ? titleOf(deleting) : '' })}
    description={m.booking_delete_description()}
    confirmLabel={m.booking_delete()}
    destructive
    onConfirm={confirmed}
  />
{/if}
