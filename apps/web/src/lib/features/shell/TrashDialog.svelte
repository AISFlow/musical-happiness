<!--
  What is in a trash, and bringing one back: the boards and wikis the reader
  was an admin of (from the sidebar; a wiki says so), the cards of the open board (from its top
  bar, for its editors), or the pages of the open wiki (from its head, for its editors: each
  says how many pages below it come back with it). Each row says what it was, who deleted it and when,
  and has its "Restore" button; one that is back leaves the list and shows
  where it was. Nothing is deleted for good here: the server empties its
  trash after the days it keeps one (`trashRetentionDays`), and each row says
  how many of them are left to it.

  The list is read each time the dialog opens, a page at a time ("Show
  more"). A list that could not be read says so, with a button to try again.
  The focus that was on the button of one brought back goes to the row now
  in its place, or, the list empty, to "Close".
-->
<script lang="ts">
  import { tick } from 'svelte';
  import { on } from 'svelte/events';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { closeOnBack } from '$lib/layout/back.svelte.ts';
  import type { DeletedItem } from '$lib/state/backend.ts';
  import type { DavTrash, Trash } from '$lib/state/trash.svelte.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';
  import * as Dialog from '$lib/ui/dialog/index.js';

  import TrashDeletion from './TrashDeletion.svelte';
  import TrashFiles from './TrashFiles.svelte';
  import TrashListEnd from './TrashListEnd.svelte';
  import TrashRowActions from './TrashRowActions.svelte';

  interface Props {
    open: boolean;
    /** Made when the dialog opens: a new reading each time. */
    trash: Trash | undefined;
    /** Optional WebDAV files/folders Trash for workspace Trash dialogs. */
    davTrash?: DavTrash | undefined;
    workspace: Workspace;
    title: string;
    description: string;
    /** The name of one without a title. */
    untitled: string;
    /** Label for the descendant count (defaults to wiki pages). */
    belowLabel?: ((count: number) => string) | undefined;
    /** What a row is called, where its title is not its name (a diary's entry, titled with its day). */
    nameItem?: ((item: DeletedItem) => string) | undefined;
    testId: string;
  }

  let {
    open = $bindable(),
    trash,
    davTrash,
    workspace,
    title,
    description,
    untitled,
    belowLabel = (count: number) => m.shell_trash_below({ count }),
    nameItem,
    testId,
  }: Props = $props();

  /** What a container of every kind but a board in the trash is called without a title, and the word for its kind. */
  const KINDS = {
    wiki: { untitled: m.wiki_untitled, named: m.shell_wiki_kind },
    diary: { untitled: m.diary_untitled, named: m.shell_diary_kind },
    journal: { untitled: m.journal_untitled, named: m.shell_journal_kind },
    course: { untitled: m.course_untitled, named: m.shell_course_kind },
    trip: { untitled: m.shell_trip_untitled, named: m.shell_trip_kind },
  };

  // The back button closes it, as the other dialogs: the page under it stays.
  closeOnBack(
    () => open,
    () => {
      open = false;
    },
  );

  /** The list of the tab shown. */
  let list = $state<HTMLElement>();
  let closer = $state<HTMLElement | null>(null);

  /** One opening: its readings, the tab shown, a question asked, the notice of an emptying. */
  class Opening {
    readonly trash: Trash | undefined;
    readonly files: DavTrash | undefined;
    tab = $state<'items' | 'files'>('items');
    confirmPurgeId = $state<string | undefined>(undefined);
    confirmEmpty = $state(false);
    emptiedNotice = $state(false);

    constructor(trash: Trash | undefined, files: DavTrash | undefined) {
      this.trash = trash;
      this.files = files;
    }

    select(tab: 'items' | 'files'): void {
      this.tab = tab;
      this.confirmPurgeId = undefined;
      if (tab === 'files' && this.files?.status === 'idle') void this.files.read();
    }

    async empty(): Promise<void> {
      this.confirmEmpty = false;
      if (!(await this.trash?.empty())) return;
      if (this.files?.clearsOnEmpty) this.files.clear();
      else if (this.files && this.files.status !== 'idle') void this.files.read();
      this.emptiedNotice = true;
    }
  }

  // Every opener makes new readings for each opening, so nothing the last one asked or
  // showed stays, however it was closed: Escape, "Close", back, or by its page.
  const opening = $derived(new Opening(trash, davTrash));

  /**
   * Brings one back; the focus, lost with its button, goes to the row in its place: to its
   * own again where it could not be brought back.
   */
  async function restore(of: Trash | DavTrash, id: string): Promise<void> {
    const at = of.items.findIndex((item) => item.id === id);
    // Where the reader goes meanwhile, which is while the row is there: as it leaves, the
    // dialog puts a focus lost with it on its first button, and that is no wish of the reader.
    let went = null as EventTarget | null;
    const stop = on(document, 'focusin', ({ target }) => {
      if (of.items.some((item) => item.id === id)) went = target;
    });
    await of.restore(id);
    await tick();
    stop();
    const control = 'button, a[href], input, [tabindex]:not([tabindex="-1"])';
    if (went instanceof Element && went.isConnected && went.matches(control)) return;
    const buttons = list?.querySelectorAll<HTMLElement>('[data-restore]') ?? [];
    (buttons[Math.min(at, buttons.length - 1)] ?? closer)?.focus();
  }

  const hasAnyItems = $derived(
    (trash?.items.length ?? 0) > 0 ||
      (davTrash?.clearsOnEmpty === true && davTrash.items.length > 0),
  );
</script>

<Dialog.Root bind:open>
  <Dialog.Content
    data-testid={testId}
    class="flex max-h-[calc(100dvh-2rem-var(--safe-top)-var(--safe-bottom)-var(--keyboard))] flex-col gap-3"
  >
    <Dialog.Header>
      <Dialog.Title>{title}</Dialog.Title>
      <Dialog.Description>{description}</Dialog.Description>
      {#if trash?.canPurge || davTrash}
        <p class="text-xs text-muted-foreground" data-testid="trash-quota-note">
          {m.shell_trash_quota_note()}
        </p>
      {/if}
    </Dialog.Header>

    {#if davTrash}
      <div class="flex gap-1 border-b pb-2" role="tablist">
        <Button
          type="button"
          role="tab"
          aria-selected={opening.tab === 'items'}
          variant={opening.tab === 'items' ? 'outline' : 'ghost'}
          size="sm"
          class="roomy:min-h-touch"
          data-testid="trash-tab-items"
          onclick={() => {
            opening.select('items');
          }}
        >
          {m.shell_trash_tab_containers()}
        </Button>
        <Button
          type="button"
          role="tab"
          aria-selected={opening.tab === 'files'}
          variant={opening.tab === 'files' ? 'outline' : 'ghost'}
          size="sm"
          class="roomy:min-h-touch"
          data-testid="trash-tab-files"
          onclick={() => {
            opening.select('files');
          }}
        >
          {m.shell_trash_tab_files()}
        </Button>
      </div>
    {/if}

    {#if opening.emptiedNotice}
      <p class="text-xs text-muted-foreground" role="status" data-testid="trash-empty-done">
        {m.shell_trash_empty_done()}
      </p>
    {/if}

    {#if opening.tab === 'files' && davTrash}
      <TrashFiles
        trash={davTrash}
        {workspace}
        bind:confirming={opening.confirmPurgeId}
        bind:list
        onRestore={(id: string) => void restore(davTrash, id)}
      />
    {:else if trash}
      <div class="min-h-0 flex-1 overflow-y-auto overscroll-contain">
        {#if trash.items.length > 0}
          <ul class="grid gap-1" data-testid="trash-items" bind:this={list}>
            {#each trash.items as item (item.id)}
              {@const kind = item.kind && item.kind !== 'board' ? KINDS[item.kind] : undefined}
              {@const name = nameItem?.(item) || item.title || (kind?.untitled() ?? untitled)}
              <li
                class="flex min-h-8 items-center gap-2 roomy:min-h-touch"
                data-trash-item={name}
                data-kind={item.kind}
              >
                <span class="grid min-w-0 flex-1 gap-0.5">
                  <span class="flex min-w-0 items-center gap-1.5">
                    <span class="truncate font-medium">{name}</span>
                    {#if kind}
                      <span
                        class="shrink-0 rounded-sm border px-1 text-xs text-muted-foreground"
                        data-testid="trash-kind"
                      >
                        {kind.named()}
                      </span>
                    {/if}
                  </span>
                  <span class="text-xs text-pretty text-muted-foreground">
                    {#if item.below}
                      <span data-testid="trash-below">{belowLabel(item.below)}</span> ·
                    {/if}
                    <TrashDeletion {workspace} {item} leftTestId="trash-days-left" />
                  </span>
                </span>
                <TrashRowActions
                  {trash}
                  id={item.id}
                  {name}
                  canPurge={trash.canPurge}
                  bind:confirming={opening.confirmPurgeId}
                  onRestore={() => void restore(trash, item.id)}
                />
              </li>
            {/each}
          </ul>
        {:else if trash.status === 'ready'}
          <p class="py-4 text-center text-muted-foreground" data-testid="trash-empty">
            {m.shell_trash_empty()}
          </p>
        {/if}

        <TrashListEnd {trash} />
      </div>
    {/if}

    {#if opening.confirmEmpty && trash}
      <div class="grid gap-2 rounded-md border p-3 text-sm" data-testid="trash-empty-confirm">
        <p class="text-muted-foreground">{m.shell_trash_empty_confirm()}</p>
        <div class="flex flex-wrap justify-end gap-2">
          <Button
            variant="ghost"
            size="sm"
            class="roomy:min-h-touch"
            onclick={() => {
              opening.confirmEmpty = false;
            }}
          >
            {m.shared_cancel()}
          </Button>
          <Button
            variant="destructive"
            size="sm"
            class="roomy:min-h-touch"
            data-testid="trash-empty-confirm-submit"
            disabled={trash.emptying}
            onclick={() => void opening.empty()}
          >
            {m.shell_trash_purge_confirm()}
          </Button>
        </div>
      </div>
    {/if}

    <Dialog.Footer>
      {#if trash?.canEmpty && hasAnyItems && !opening.confirmEmpty}
        <Button
          variant="ghost"
          class="roomy:min-h-touch"
          data-testid="trash-empty-button"
          disabled={trash.emptying}
          onclick={() => {
            opening.confirmEmpty = true;
          }}
        >
          {m.shell_trash_empty_button()}
        </Button>
      {/if}
      <Button
        bind:ref={closer}
        variant="outline"
        class="roomy:min-h-touch"
        onclick={() => {
          open = false;
        }}
      >
        {m.ui_close()}
      </Button>
    </Dialog.Footer>
  </Dialog.Content>
</Dialog.Root>
