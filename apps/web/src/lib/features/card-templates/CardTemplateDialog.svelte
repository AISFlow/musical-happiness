<!--
  Lazy-loaded database card templates manager sheet (`BoardPage.svelte`).
  Full-width on mobile (390px) and sm:max-w-lg on desktop with safe-area padding.
-->
<script lang="ts">
  import PlusIcon from '@lucide/svelte/icons/plus';
  import RepeatIcon from '@lucide/svelte/icons/repeat';
  import TriangleAlertIcon from '@lucide/svelte/icons/triangle-alert';
  import XIcon from '@lucide/svelte/icons/x';
  import { untrack } from 'svelte';

  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { closeOnBack } from '$lib/layout/back.svelte.ts';
  import { provideDialogFocus } from '$lib/layout/dialog-focus.svelte.ts';
  import { sameRecurrence } from '$lib/logic/card-template-pattern.ts';
  import type {
    BoardCardTemplate,
    NewBoardCardTemplate,
  } from '$lib/state/board-card-template-types.ts';
  import type { BoardStore } from '$lib/state/board.svelte.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';
  import * as Sheet from '$lib/ui/sheet/index.js';

  import { recurrenceBadgeText } from '$lib/components/card-templates/recurrence-label.ts';
  import CardTemplateForm from './CardTemplateForm.svelte';

  const MAX_TEMPLATES = 30;

  interface Props {
    open: boolean;
    workspace: Workspace;
    board: BoardStore;
    onChanged: () => void;
    onInstantiate: (templateId: string) => void;
  }

  let { open = $bindable(), workspace, board, onChanged, onInstantiate }: Props = $props();

  let content = $state<HTMLElement | null>(null);
  const sheetFocus = provideDialogFocus(() => open);
  $effect(() => {
    sheetFocus.bindSurface(content);
  });

  closeOnBack(
    () => open,
    () => {
      open = false;
    },
  );

  let templates = $state.raw<BoardCardTemplate[]>([]);
  let selectedId = $state('new');
  let loading = $state(false);
  let saving = $state(false);
  let seq = 0;

  const selectedTemplate = $derived(
    selectedId === 'new' ? undefined : templates.find((t) => t.id === selectedId),
  );
  const atCap = $derived(templates.length >= MAX_TEMPLATES);

  async function load(): Promise<void> {
    const loader = workspace.backend.boardCardTemplates;
    const wsId = workspace.info?.id;
    if (!loader || !wsId) return;
    const current = ++seq;
    loading = true;
    try {
      const api = await loader();
      const rows = await api.list(wsId, board.boardId);
      if (current !== seq) return;
      templates = rows;
      if (selectedId !== 'new' && !rows.some((r) => r.id === selectedId)) {
        selectedId = rows[0]?.id ?? 'new';
      }
    } catch (error) {
      if (current === seq) workspace.report('load', error);
    } finally {
      if (current === seq) loading = false;
    }
  }

  // Read when the sheet opens, not again as the workspace it reads changes: that would
  // put the form back as the template is stored while it is being edited.
  $effect(() => {
    if (open) untrack(() => void load());
  });

  async function save(draft: NewBoardCardTemplate, clearRecurrence: boolean): Promise<void> {
    const loader = workspace.backend.boardCardTemplates;
    const wsId = workspace.info?.id;
    if (!loader || !wsId || saving) return;
    saving = true;
    try {
      const api = await loader();
      if (selectedId === 'new') {
        const created = await api.create(wsId, board.boardId, draft);
        selectedId = created.id;
      } else {
        await api.update(wsId, board.boardId, selectedId, {
          name: draft.name,
          icon: draft.icon,
          titlePattern: draft.titlePattern,
          defaultProperties: draft.defaultProperties,
          bodyMarkdown: draft.bodyMarkdown,
          isDefault: draft.isDefault,
          // Sent only as it changes: a schedule sent again is counted again from now,
          // which would drop a run that is due, and another editor's schedule.
          ...(sameRecurrence(
            clearRecurrence ? undefined : draft.recurrence,
            selectedTemplate?.recurrence,
          )
            ? {}
            : { recurrence: clearRecurrence ? null : draft.recurrence }),
        });
      }
      await load();
      onChanged();
    } catch (error) {
      workspace.report('save', error);
    } finally {
      saving = false;
    }
  }

  async function remove(templateId: string): Promise<void> {
    const loader = workspace.backend.boardCardTemplates;
    const wsId = workspace.info?.id;
    if (!loader || !wsId || saving) return;
    saving = true;
    try {
      const api = await loader();
      await api.remove(wsId, board.boardId, templateId);
      selectedId = 'new';
      await load();
      onChanged();
    } catch (error) {
      workspace.report('save', error);
    } finally {
      saving = false;
    }
  }
</script>

<Sheet.Root bind:open>
  <Sheet.Content
    bind:ref={content}
    side="right"
    class="w-full gap-0 p-0 data-[side=right]:w-full data-[side=right]:sm:max-w-lg"
    style="height: calc(100dvh - var(--keyboard)); padding: var(--safe-top) var(--safe-right) max(0px, calc(var(--safe-bottom) - var(--keyboard))) var(--safe-left)"
    showCloseButton={false}
    data-testid="card-template-dialog"
    onCloseAutoFocus={(event: Event) => {
      sheetFocus.restore(event, content);
    }}
  >
    <Sheet.Header class="shrink-0 flex-row items-center gap-2 border-b py-2 pr-2 pl-4">
      <Sheet.Title class="min-w-0 flex-1 text-base font-semibold">
        {m.card_template_title()}
      </Sheet.Title>
      <Button
        size="sm"
        variant="secondary"
        disabled={atCap}
        data-testid="card-template-new-button"
        onclick={() => {
          selectedId = 'new';
        }}
      >
        <PlusIcon class="size-3.5" aria-hidden="true" />
        {m.card_template_new()}
      </Button>
      <Sheet.Close>
        {#snippet child({ props }: { props: Record<string, unknown> })}
          <IconButton {...props} label={m.card_template_close()}>
            <XIcon />
          </IconButton>
        {/snippet}
      </Sheet.Close>
    </Sheet.Header>

    <div class="flex min-h-0 flex-1 flex-col overflow-y-auto p-4">
      {#if loading && templates.length === 0}
        <p class="text-sm text-muted-foreground" role="status">{m.app_loading()}</p>
      {:else if templates.length === 0}
        <p class="mb-4 text-sm text-muted-foreground" style="word-break: keep-all">
          {m.card_template_empty()}
        </p>
      {:else}
        <ul class="mb-4 flex flex-col gap-1" data-testid="card-template-list">
          {#each templates as tpl (tpl.id)}
            <li>
              <button
                type="button"
                data-template-row={tpl.id}
                aria-current={selectedId === tpl.id ? 'true' : undefined}
                class={[
                  'flex w-full items-center gap-2 rounded-md border px-2.5 py-2 text-left text-sm transition-colors',
                  selectedId === tpl.id
                    ? 'border-primary bg-muted font-medium'
                    : 'border-border hover:bg-muted',
                ]}
                onclick={() => {
                  selectedId = tpl.id;
                }}
              >
                <span class="shrink-0" aria-hidden="true">{tpl.icon || '📄'}</span>
                <span class="min-w-0 flex-1 truncate">{tpl.name}</span>
                {#if tpl.isDefault}
                  <span
                    class="shrink-0 rounded border border-border bg-background px-1.5 py-0.5 text-xs text-muted-foreground"
                  >
                    {m.card_template_default_badge()}
                  </span>
                {/if}
                {#if tpl.recurrence}
                  <span
                    class="inline-flex shrink-0 items-center gap-1 font-mono text-xs text-muted-foreground"
                  >
                    <RepeatIcon class="size-3" aria-hidden="true" />
                    <span>{recurrenceBadgeText(tpl.recurrence)}</span>
                  </span>
                {/if}
                {#if tpl.skipped}
                  <TriangleAlertIcon
                    class="size-3.5 shrink-0 text-destructive"
                    aria-hidden="true"
                  />
                  <span class="sr-only">{m.card_template_skipped_badge()}</span>
                {/if}
              </button>
            </li>
          {/each}
        </ul>
      {/if}

      {#if templates.length >= 25}
        <p class="mb-3 text-xs text-muted-foreground">
          {m.card_template_cap_hint({ max: MAX_TEMPLATES })}
        </p>
      {/if}

      {#if selectedTemplate?.skipped}
        <p class="mb-3 text-xs text-destructive" role="status">
          {m.card_template_skipped({ reason: selectedTemplate.skipped.reason })}
        </p>
      {/if}

      <div class="border-t pt-4">
        <CardTemplateForm
          template={selectedTemplate}
          cardProperties={board.board?.cardProperties ?? []}
          defaultTimeZone={workspace.regional.timeZone}
          {saving}
          onSave={(draft: NewBoardCardTemplate, clearRecurrence: boolean) =>
            void save(draft, clearRecurrence)}
          onDelete={selectedTemplate ? () => void remove(selectedTemplate.id) : undefined}
          onInstantiate={selectedTemplate
            ? () => {
                const id = selectedTemplate.id;
                open = false;
                onInstantiate(id);
              }
            : undefined}
        />
      </div>
    </div>
  </Sheet.Content>
</Sheet.Root>
