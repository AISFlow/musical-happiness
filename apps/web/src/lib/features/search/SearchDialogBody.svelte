<!--
  The search: a field, where to look (all, boards, wikis, units, in the
  reader's own space diary entries, papers and files; none where bodies are
  not searched), and
  one list: the places to go to at once (`places`, said by who opens it), then
  what the search of bodies found, then the commands what is typed starts.
  With `palette`, `>` at the head of the field (or the button beside it) lists
  the commands alone, and what one makes is made in a form in place of the
  list (`CreateForm`). In the middle of the page; on a compact page it fills
  the screen.
-->
<script lang="ts">
  import RotateCwIcon from '@lucide/svelte/icons/rotate-cw';
  import { tick, untrack, type Snippet } from 'svelte';
  import XIcon from '@lucide/svelte/icons/x';

  import { isComposing, opensWorkspaceAi } from '$lib/keys.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { closeOnBack } from '$lib/layout/back.svelte.ts';
  import { page } from '$lib/layout/room.svelte.ts';
  import type { SearchHit } from '$lib/state/content-search.ts';
  import { Button } from '$lib/ui/button/index.js';
  import * as Dialog from '$lib/ui/dialog/index.js';

  import { CommandPalette } from './command-palette.svelte.ts';
  import CommandList from './CommandList.svelte';
  import CreateForm from './CreateForm.svelte';
  import type { PaletteCommand, PaletteHost } from './palette-host.ts';
  import { listMove } from './search-keys.ts';
  import {
    activeRow,
    placeSections,
    rowKey,
    searchRows,
    type PlaceSection,
    type SearchPlace,
    type SearchRow,
  } from './search-rows.ts';
  import type { SearchChip, SearchSession, SearchStatus } from './search-session.svelte.ts';
  import SearchAskAi from './SearchAskAi.svelte';
  import SearchField from './SearchField.svelte';
  import SearchHitRow from './SearchHitRow.svelte';
  import SearchKinds from './SearchKinds.svelte';
  import SearchPlaceRow from './SearchPlaceRow.svelte';

  interface Props {
    open: boolean;
    session: SearchSession;
    containerOf: (hit: SearchHit) => string;
    hrefOf: (hit: SearchHit) => string;
    onGo: (hit: SearchHit) => void;
    returnTo: () => HTMLElement | undefined;
    withEntries?: boolean;
    locale: string;
    places?: readonly SearchPlace[];
    placesPending?: boolean;
    placeIcon?: Snippet<[SearchPlace]> | undefined;
    onAskAi?: ((query: string) => void) | undefined;
    aiKeys?: string | undefined;
    palette?: PaletteHost | undefined;
  }

  let {
    open = $bindable(),
    session,
    containerOf,
    hrefOf,
    onGo,
    returnTo,
    withEntries = false,
    locale,
    places = [],
    placesPending = false,
    placeIcon,
    onAskAi,
    aiKeys = '',
    palette,
  }: Props = $props();

  const uid = $props.id();
  const listId = `${uid}-list`;
  const optionId = (index: number): string => `${uid}-row-${index}`;

  let field = $state<{ focus: () => void; select: () => void }>();
  let list = $state<HTMLElement | null>(null);
  let chosen = $state<string | undefined>(undefined);
  let went = false;

  /** The commands of this opening: made anew with its session, and only then. */
  const commands = $derived.by(() => {
    const [host, opening] = [palette, session];
    return host && untrack(() => new CommandPalette(host, opening));
  });
  const hits = $derived(
    (session.status === 'found' || session.status === 'searching') && session.hits.length > 0
      ? session.hits
      : [],
  );
  const sections = $derived(commands?.on ? [] : placeSections(places));
  const rows = $derived(
    commands?.on
      ? searchRows([], [], [], commands.listed)
      : searchRows(places, hits, sections, commands?.listed),
  );
  const activeIndex = $derived(activeRow(rows, chosen));
  const listed = $derived(rows.length > 0);
  const compact = $derived(page.stage === 'compact');

  const HEADINGS: Record<PlaceSection, () => string> = {
    favorites: () => m.favorites_search(),
    recent: () => m.favorites_recent(),
    jumps: () => m.search_jumps(),
    more: () => m.search_more_boards(),
  };

  const said = $derived.by(() => {
    if (commands?.on) return listed ? m.search_found({ count: rows.length }) : m.command_none();
    switch (session.status) {
      case 'searching':
        return m.search_searching();
      case 'found':
      case 'none':
        if (listed) return m.search_found({ count: rows.length });
        // Boards of every workspace still on their way: nothing is found yet, as the list says.
        return placesPending ? m.search_searching() : m.search_none();
      case 'limited':
        return m.search_limited();
      case 'stillLimited':
        return m.search_still_limited();
      case 'unavailable':
        return m.search_unavailable();
      case 'failed':
        return m.search_failed();
      default:
        return '';
    }
  });

  closeOnBack(
    () => open,
    () => {
      open = false;
    },
  );

  function choose(index: number): void {
    const row = rows[index];
    if (!row) return;
    chosen = rowKey(row);
    row.place?.warm?.();
    list?.querySelector(`#${CSS.escape(optionId(index))}`)?.scrollIntoView({ block: 'nearest' });
  }

  /** The pointer is over a row: it is the one chosen. */
  function point(index: number): void {
    const row = rows[index];
    if (!row) return;
    chosen = rowKey(row);
    row.place?.warm?.();
  }

  function go(row: SearchRow): void {
    // A command says itself whether the page is left (`PaletteHost`).
    if (row.command) {
      row.command.run();
      return;
    }
    leaving();
    if (row.place) row.place.go();
    else onGo(row.hit);
  }

  /** None for a command that goes nowhere: it opens in no tab. */
  function rowHref(row: SearchRow): string | undefined {
    if (row.command) return row.command.href;
    return row.place ? row.place.href : hrefOf(row.hit);
  }

  function type(text: string): void {
    chosen = undefined;
    if (commands) commands.type(text);
    else session.type(text);
  }

  /** Forgets what was opened last here; its button goes with it, and the focus to the field. */
  function forget(): void {
    palette?.clearRecents();
    field?.focus();
  }

  /** Back to the field of the search, from the form that stood in its place. */
  async function backToField(): Promise<void> {
    commands?.back();
    await tick();
    field?.focus();
  }

  export function leaving(): void {
    went = true;
  }

  export function focusField(): void {
    field?.focus();
    field?.select();
  }

  const RETRIED: SearchStatus[] = ['unavailable', 'failed', 'stillLimited'];

  /**
   * The places are of the words in the field as they are; the hits shown while
   * newer words are searched for are not: Enter on one of those (or on nothing
   * yet) goes to the first of what the newer words find, once found, and
   * ⌘/Ctrl+Enter opens none of them in a new tab.
   */
  function onkeydown(event: KeyboardEvent): void {
    // The key shown beside "Ask workspace AI" asks it from here too, rather than doing
    // the browser's own (Ctrl+J opens its downloads).
    if (onAskAi && opensWorkspaceAi(event)) {
      event.preventDefault();
      if (!event.repeat) onAskAi(session.query.trim());
      return;
    }
    const move = listMove(event);
    const row = rows[activeIndex];
    // A command the reader chose is run at once; one that only came first waits for the hits.
    const settled = row?.place ?? (row?.command && (commands?.on || chosen === rowKey(row)));
    const stale = session.status === 'searching' && !settled;
    if (move === 'goNewTab' && stale) {
      event.preventDefault();
      return;
    }
    if (move === 'go' && stale) {
      event.preventDefault();
      void session.answered().then((found) => {
        if (!found || !open) return;
        const first = found[0];
        const command = rows[activeIndex]?.command;
        if (first) go({ hit: first });
        else if (command) go({ command });
      });
      return;
    }
    if (move === undefined || !row) return;
    event.preventDefault();
    if (move === 'next') choose((activeIndex + 1) % rows.length);
    else if (move === 'previous') choose((activeIndex - 1 + rows.length) % rows.length);
    else if (move === 'first') choose(0);
    else if (move === 'last') choose(rows.length - 1);
    else if (move === 'go') go(row);
    else {
      const href = rowHref(row);
      if (href !== undefined) window.open(href, '_blank', 'noopener');
    }
  }

  /** Escape goes out of a form first, then closes; one that ends a composition does neither. */
  function onEscapeKeydown(event: KeyboardEvent): void {
    const composing = isComposing(event);
    if (!composing && !commands?.form) return;
    event.preventDefault();
    if (!composing) void backToField();
  }
</script>

{#snippet title(text: string)}
  <div class="px-2 pb-0.5 text-xs font-medium text-muted-foreground" aria-hidden="true">
    {text}
  </div>
{/snippet}

<Dialog.Root bind:open>
  <Dialog.Content
    data-testid="search-dialog"
    data-search-dialog
    data-status={session.status}
    data-compact={compact}
    showCloseButton={false}
    class={[
      'flex flex-col gap-3 p-3',
      compact
        ? 'inset-0 h-[calc(100dvh-var(--keyboard))] max-w-none translate-x-0 translate-y-0 rounded-none pt-[calc(var(--safe-top)+0.75rem)] pr-[calc(var(--safe-right)+0.75rem)] pb-(--safe-bottom) pl-[calc(var(--safe-left)+0.75rem)] ring-0 sm:max-w-none'
        : 'top-[12dvh] max-h-[76dvh] translate-y-0 sm:max-w-xl',
    ]}
    {onEscapeKeydown}
    onOpenAutoFocus={(event: Event) => {
      event.preventDefault();
      went = false;
      // An opening chooses afresh: not the row chosen when it was last closed.
      chosen = undefined;
      field?.focus();
    }}
    onCloseAutoFocus={(event: Event) => {
      event.preventDefault();
      if (!went) returnTo()?.focus();
    }}
  >
    <Dialog.Title class="sr-only">{m.search_title()}</Dialog.Title>
    {#if compact}
      <Dialog.Close>
        {#snippet child({ props })}
          <Button
            variant="ghost"
            size="icon"
            class="absolute top-[calc(var(--safe-top)+0.75rem)] right-[calc(var(--safe-right)+0.5rem)] z-10 roomy:size-touch"
            {...props}
          >
            <XIcon aria-hidden="true" />
            <span class="sr-only">{m.ui_close()}</span>
          </Button>
        {/snippet}
      </Dialog.Close>
    {/if}
    <Dialog.Description class="sr-only">{m.search_description()}</Dialog.Description>

    {#if commands?.form}
      <CreateForm
        form={commands.form}
        titleOf={commands.host.titleOf}
        onBack={() => void backToField()}
        onOpen={commands.host.open}
      />
    {:else}
      <div class={[compact && 'pr-10']}>
        <SearchField
          bind:this={field}
          value={commands?.typed ?? session.query}
          searches={session.searches}
          {commands}
          {listId}
          activeId={listed ? optionId(activeIndex) : undefined}
          onType={type}
          onToggle={() => {
            chosen = undefined;
            commands?.toggle();
          }}
          {onkeydown}
        />
      </div>

      {#if session.searches && !commands?.on}
        <SearchKinds
          chip={session.chip}
          {withEntries}
          onChoose={(chip: SearchChip) => {
            chosen = undefined;
            session.choose(chip);
          }}
        />
      {/if}

      <p class="sr-only" aria-live="polite" data-testid="search-said">{said}</p>

      <div class="min-h-0 flex-1 overflow-y-auto overscroll-contain">
        <div
          bind:this={list}
          id={listId}
          role="listbox"
          aria-label={commands?.on ? m.command_mode() : m.search_results()}
          aria-busy={session.status === 'searching' || placesPending}
          hidden={!listed}
          class="grid gap-2"
        >
          {#each sections as each (each.section)}
            {@const heading = HEADINGS[each.section]()}
            <div
              role="group"
              aria-label={heading}
              class="grid gap-0.5"
              data-testid="search-{each.section}"
            >
              {@render title(heading)}
              {#each each.places as place, at (place.id)}
                {@const index = each.start + at}
                <SearchPlaceRow
                  {place}
                  id={optionId(index)}
                  active={index === activeIndex}
                  icon={placeIcon}
                  onGo={() => {
                    go({ place });
                  }}
                  onPoint={() => {
                    point(index);
                  }}
                />
              {/each}
            </div>
          {/each}
          {#if hits.length > 0 && !commands?.on}
            <div
              role="group"
              aria-label={m.search_content()}
              class="grid gap-0.5"
              data-testid="search-hits"
            >
              {#if places.length > 0}{@render title(m.search_content())}{/if}
              {#each hits as hit, at (rowKey({ hit }))}
                {@const index = places.length + at}
                <SearchHitRow
                  {hit}
                  id={optionId(index)}
                  href={hrefOf(hit)}
                  container={containerOf(hit)}
                  {locale}
                  active={index === activeIndex}
                  onGo={() => {
                    go({ hit });
                  }}
                  onPoint={() => {
                    point(index);
                  }}
                />
              {/each}
            </div>
          {/if}
          {#if commands}
            <CommandList
              sections={commands.sections}
              start={rows.length - commands.listed.length}
              active={activeIndex}
              {optionId}
              onRun={(command: PaletteCommand) => {
                go({ command });
              }}
              onPoint={point}
            />
          {/if}
        </div>

        {#if commands?.on}
          {#if !listed}
            <p class="px-2 py-3 text-muted-foreground" aria-hidden="true">{m.command_none()}</p>
          {/if}
        {:else if session.status === 'empty'}
          {#if palette?.hasRecents}
            <button type="button" class="clear" data-testid="search-clear-recent" onclick={forget}>
              {m.command_clear_recent()}
            </button>
          {/if}
          <p class="px-2 py-3 text-muted-foreground" data-testid="search-hint">
            {session.searches ? m.search_hint() : m.search_hint_titles()}
          </p>
        {:else if session.status === 'limited'}
          <p class="px-2 py-3 text-muted-foreground" aria-hidden="true">{m.search_limited()}</p>
        {:else if RETRIED.includes(session.status)}
          <div class="grid justify-items-center gap-2 px-2 py-4 text-center">
            <p aria-hidden="true">{said}</p>
            <Button
              variant="outline"
              class="roomy:min-h-touch"
              data-testid="search-retry"
              onclick={() => {
                session.retry();
                field?.focus();
              }}
            >
              <RotateCwIcon aria-hidden="true" />
              {m.app_retry()}
            </Button>
          </div>
        {:else if !listed && (session.status === 'searching' || placesPending)}
          <p class="px-2 py-3 text-muted-foreground" aria-hidden="true">{m.search_searching()}</p>
        {:else if !listed && session.status === 'none'}
          <p class="px-2 py-3 text-muted-foreground" aria-hidden="true">{m.search_none()}</p>
        {/if}
      </div>

      {#if onAskAi && !commands?.on}
        <SearchAskAi query={session.query.trim()} keys={aiKeys} onAsk={onAskAi} />
      {/if}
    {/if}
  </Dialog.Content>
</Dialog.Root>

<style>
  /* Its own rules, not the utilities': the boot's style sheet stays as it is. */
  .clear {
    padding: 0.5rem;
    border-radius: var(--radius-md);
    color: var(--muted-foreground);
    font-size: var(--text-xs);
    text-decoration: underline;
    text-underline-offset: 2px;
  }

  .clear:focus-visible {
    outline: 2px solid var(--ring);
    outline-offset: 1px;
  }

  @media (pointer: coarse) {
    .clear {
      min-height: 2.75rem;
    }
  }
</style>
