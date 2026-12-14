<!--
  Split-button for the view's New button: primary action stamps the board's default
  card template (or creates a blank card when none is default), while the attached
  chevron opens the template menu with keyboard navigation (ArrowUp/Down/Home/
  End/Escape) and dismissal by a press outside or by the focus leaving it.
-->
<script lang="ts">
  import ChevronDownIcon from '@lucide/svelte/icons/chevron-down';
  import FilePlusIcon from '@lucide/svelte/icons/file-plus';
  import PlusIcon from '@lucide/svelte/icons/plus';
  import RepeatIcon from '@lucide/svelte/icons/repeat';
  import SlidersHorizontalIcon from '@lucide/svelte/icons/sliders-horizontal';
  import { tick, untrack } from 'svelte';

  import { recurrenceBadgeText } from '$lib/components/card-templates/recurrence-label.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { BoardCardTemplate } from '$lib/state/board-card-template-types.ts';
  import type { BoardStore } from '$lib/state/board.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';

  interface Props {
    board: BoardStore;
    onAddCard: () => void;
    onInstantiateTemplate: (templateId: string) => void;
    onManageTemplates: () => void;
    /** Incremented when the template manager mutates templates so the list refreshes. */
    version?: number;
  }

  let { board, onAddCard, onInstantiateTemplate, onManageTemplates, version = 0 }: Props = $props();

  let open = $state(false);
  let templates = $state.raw<BoardCardTemplate[]>([]);
  /** The board `templates` were listed for: those of another board are never offered here. */
  let templatesOf = $state<string>();
  let loading = $state(false);
  let root = $state<HTMLDivElement>();
  let trigger = $state<HTMLButtonElement>();
  let menu = $state<HTMLDivElement>();
  let fetchSeq = 0;

  const workspaceId = $derived(board.workspace.info?.id);
  const isTemplate = $derived(board.board?.isTemplate ?? false);
  const shown = $derived(templatesOf === board.boardId ? templates : []);
  const defaultTemplate = $derived(shown.find((tpl) => tpl.isDefault));

  async function refresh(wsId: string | undefined, boardId: string): Promise<void> {
    const loader = board.workspace.backend.boardCardTemplates;
    if (!loader || !wsId || !boardId || isTemplate) {
      templates = [];
      return;
    }
    const seq = ++fetchSeq;
    loading = true;
    try {
      const api = await loader();
      const rows = await api.list(wsId, boardId);
      if (seq === fetchSeq) {
        templates = rows;
        templatesOf = boardId;
      }
    } catch (error) {
      // "New" then makes a blank card: said, so that it is not taken for the template's.
      if (seq === fetchSeq) board.workspace.report('load', error);
    } finally {
      if (seq === fetchSeq) loading = false;
    }
  }

  // Listed again as the board, its workspace or the templates change: not as the board's
  // other fields change, which a read of them in `refresh` would make this follow.
  $effect(() => {
    const at = [workspaceId, board.boardId, isTemplate, version] as const;
    untrack(() => void refresh(at[0], at[1]));
  });

  $effect(() => {
    if (!open) return;
    const onPointerDown = (event: PointerEvent): void => {
      if (root && !root.contains(event.target as Node)) open = false;
    };
    window.addEventListener('pointerdown', onPointerDown, true);
    return () => {
      window.removeEventListener('pointerdown', onPointerDown, true);
    };
  });

  function primaryClick(): void {
    if (defaultTemplate) onInstantiateTemplate(defaultTemplate.id);
    else onAddCard();
  }

  async function toggleMenu(): Promise<void> {
    open = !open;
    if (!open) return;
    void refresh(workspaceId, board.boardId);
    await tick();
    menu?.querySelector<HTMLButtonElement>('[role="menuitem"]')?.focus();
  }

  function handleMenuKeydown(event: KeyboardEvent): void {
    const items = [...(menu?.querySelectorAll<HTMLButtonElement>('[role="menuitem"]') ?? [])];
    if (items.length === 0) return;
    const current = items.indexOf(document.activeElement as HTMLButtonElement);
    if (event.key === 'Escape') {
      event.preventDefault();
      open = false;
      trigger?.focus();
    } else if (event.key === 'ArrowDown') {
      event.preventDefault();
      items[(current + 1) % items.length]?.focus();
    } else if (event.key === 'ArrowUp') {
      event.preventDefault();
      items[(current - 1 + items.length) % items.length]?.focus();
    } else if (event.key === 'Home') {
      event.preventDefault();
      items[0]?.focus();
    } else if (event.key === 'End') {
      event.preventDefault();
      items.at(-1)?.focus();
    }
  }
</script>

<div
  bind:this={root}
  class="relative ml-1 inline-flex shrink-0 items-stretch"
  onfocusout={(event) => {
    // Tab out of the menu closes it, as a press outside does. Focus that goes nowhere
    // (WebKit does not focus a button it presses) is left to the press, which would
    // otherwise be lost with the item it was on.
    const to = event.relatedTarget;
    if (open && to instanceof Node && !root?.contains(to)) open = false;
  }}
>
  <Button
    class="shrink-0 rounded-r-none roomy:h-touch"
    data-testid="new-card"
    onclick={primaryClick}
  >
    <PlusIcon data-icon="inline-start" />
    {m['ViewHeader.new']()}
  </Button>
  <button
    bind:this={trigger}
    type="button"
    data-testid="card-template-menu-trigger"
    aria-haspopup="menu"
    aria-expanded={open}
    aria-label={m.card_template_menu_label()}
    title={m.card_template_menu_label()}
    class="inline-flex shrink-0 items-center justify-center rounded-r-md border-l border-border bg-primary px-2 text-primary-foreground transition-colors hover:bg-primary/80 focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none roomy:h-touch roomy:min-w-touch"
    onclick={() => void toggleMenu()}
  >
    <ChevronDownIcon class="size-4" aria-hidden="true" />
  </button>

  {#if open}
    <div
      bind:this={menu}
      role="menu"
      tabindex="-1"
      aria-label={m.card_template_menu_label()}
      data-testid="card-template-menu"
      class="absolute end-0 top-full z-40 mt-1 flex w-64 flex-col rounded-md border border-border bg-popover p-1 text-popover-foreground shadow-md"
      style="max-width: calc(100vw - 1rem)"
      onkeydown={handleMenuKeydown}
    >
      {#if shown.length > 0}
        {#each shown as tpl (tpl.id)}
          <button
            type="button"
            role="menuitem"
            data-template-id={tpl.id}
            class="flex min-h-8 w-full items-center gap-2 rounded-sm px-2 py-1.5 text-left text-sm hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none roomy:min-h-touch"
            onclick={() => {
              open = false;
              onInstantiateTemplate(tpl.id);
            }}
          >
            <span class="shrink-0" aria-hidden="true">{tpl.icon || '📄'}</span>
            <span class="min-w-0 flex-1 truncate">{tpl.name}</span>
            {#if tpl.isDefault}
              <span
                class="shrink-0 rounded border border-border bg-muted px-1 py-0.5 text-xs font-medium text-muted-foreground"
              >
                {m.card_template_default_badge()}
              </span>
            {/if}
            {#if tpl.recurrence}
              <span
                class="inline-flex shrink-0 items-center gap-0.5 font-mono text-xs text-muted-foreground"
                title={recurrenceBadgeText(tpl.recurrence)}
              >
                <RepeatIcon class="size-3" aria-hidden="true" />
                <span>{recurrenceBadgeText(tpl.recurrence)}</span>
              </span>
            {/if}
          </button>
        {/each}
        <div role="separator" class="my-1 h-px bg-border"></div>
      {/if}

      <button
        type="button"
        role="menuitem"
        data-testid="card-template-blank-card"
        class="flex min-h-8 w-full items-center gap-2 rounded-sm px-2 py-1.5 text-left text-sm hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none roomy:min-h-touch"
        onclick={() => {
          open = false;
          onAddCard();
        }}
      >
        <FilePlusIcon class="size-4 shrink-0 text-muted-foreground" aria-hidden="true" />
        <span class="min-w-0 flex-1 truncate">{m.card_template_blank_card()}</span>
      </button>

      <button
        type="button"
        role="menuitem"
        data-testid="card-template-manage"
        class="flex min-h-8 w-full items-center gap-2 rounded-sm px-2 py-1.5 text-left text-sm hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none roomy:min-h-touch"
        onclick={() => {
          open = false;
          onManageTemplates();
        }}
      >
        <SlidersHorizontalIcon class="size-4 shrink-0 text-muted-foreground" aria-hidden="true" />
        <span class="min-w-0 flex-1 truncate">{m.card_template_manage()}</span>
      </button>

      {#if loading && shown.length === 0}
        <p class="px-2 py-1 text-xs text-muted-foreground" role="status">{m.app_loading()}</p>
      {/if}
    </div>
  {/if}
</div>
