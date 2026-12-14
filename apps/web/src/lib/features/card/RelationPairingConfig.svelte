<!--
  Target board & two-way reciprocal pairing controls shown inside `PropertyMenu`
  when the property type is `relation`.
-->
<script lang="ts">
  import ArrowLeftRightIcon from '@lucide/svelte/icons/arrow-left-right';

  import { CONTAINERS } from '$lib/api/contract-bounds.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { PropertyTemplate } from '$lib/logic/wire.ts';
  import type { BoardStore } from '$lib/state/board.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';
  import { Input } from '$lib/ui/input/index.js';
  import { Switch } from '$lib/ui/switch/index.js';

  import { configureRelationPairing } from './property-actions.ts';

  interface Props {
    board: BoardStore;
    template: PropertyTemplate;
    onApplied?: () => void;
  }

  let { board, template, onApplied }: Props = $props();

  const candidateBoards = $derived(
    board.workspace.containers.filter(
      (container) =>
        container.kind === 'board' && !container.isTemplate && container.id !== board.boardId,
    ),
  );

  let targetBoardId = $derived(template.pairedBoardId ?? '');
  let twoWay = $derived(Boolean(template.pairedBoardId && template.pairedPropertyId));
  let reciprocalName = $derived.by(() => {
    const target = board.workspace.containers.find((c) => c.id === template.pairedBoardId);
    const paired = target?.cardProperties.find((p) => p.id === template.pairedPropertyId);
    if (paired?.name) return paired.name;
    const title = (board.board?.title ?? '').trim();
    return Array.from(title).slice(0, CONTAINERS.propertyNameMaxChars).join('');
  });
  let saving = $state(false);

  const linkedBoard = $derived(
    template.pairedBoardId && template.pairedPropertyId
      ? board.workspace.containers.find((c) => c.id === template.pairedBoardId)
      : undefined,
  );

  const dirty = $derived.by(() => {
    const storedBoard = template.pairedBoardId ?? '';
    const storedTwoWay = Boolean(template.pairedBoardId && template.pairedPropertyId);
    if (targetBoardId !== storedBoard || (targetBoardId !== '' && twoWay !== storedTwoWay)) {
      return true;
    }
    if (twoWay && targetBoardId !== '') {
      const target = board.workspace.containers.find((c) => c.id === targetBoardId);
      const paired = target?.cardProperties.find((p) => p.id === template.pairedPropertyId);
      const currentName = paired?.name ?? '';
      return reciprocalName.trim() !== '' && reciprocalName.trim() !== currentName;
    }
    return false;
  });

  const reciprocalNameValid = $derived(
    !twoWay ||
      targetBoardId === '' ||
      Array.from(reciprocalName.trim()).length <= CONTAINERS.propertyNameMaxChars,
  );

  async function apply(): Promise<void> {
    if (saving || !reciprocalNameValid) return;
    saving = true;
    try {
      const ok = await configureRelationPairing(board, template.id, {
        pairedBoardId: targetBoardId || undefined,
        twoWay: targetBoardId !== '' && twoWay,
        reciprocalName,
      });
      if (ok) onApplied?.();
    } finally {
      saving = false;
    }
  }
</script>

<div class="mt-1 flex flex-col gap-2 border-t px-1 pt-2 text-xs" data-testid="relation-pairing">
  <p class="flex items-center gap-1.5 font-medium text-muted-foreground">
    <ArrowLeftRightIcon class="size-3.5 shrink-0" aria-hidden="true" />
    <span>{m.relation_pairing_section()}</span>
  </p>

  {#if linkedBoard}
    <p
      class="rounded border border-border bg-muted/60 px-2 py-1 text-xs text-foreground"
      data-testid="relation-linked-badge"
    >
      {m.relation_linked_badge({ board: linkedBoard.title || m['Sidebar.untitled-board']() })}
    </p>
  {/if}

  <label class="grid gap-1">
    <span class="text-muted-foreground">{m.relation_target_board()}</span>
    <select
      data-testid="relation-target-board"
      value={targetBoardId}
      class="h-8 w-full min-w-0 rounded-lg border border-input-border bg-transparent pr-8 pl-2 text-base text-foreground group-data-[presentation=sheet]/surface:h-touch focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/50 focus-visible:outline-none dark:bg-input/30 fine:md:text-sm"
      onchange={(event) => {
        targetBoardId = event.currentTarget.value;
        if (!targetBoardId) twoWay = false;
      }}
    >
      <option value="">{m.relation_target_board_same()}</option>
      {#each candidateBoards as candidate (candidate.id)}
        <option value={candidate.id}>
          {candidate.title || m['Sidebar.untitled-board']()}
        </option>
      {/each}
    </select>
  </label>

  {#if targetBoardId !== ''}
    <label class="flex items-center justify-between gap-2 py-0.5">
      <span class="min-w-0 leading-snug text-foreground" style="word-break: keep-all">
        {m.relation_two_way_toggle()}
      </span>
      <Switch
        aria-label={m.relation_two_way_toggle()}
        data-testid="relation-two-way-switch"
        bind:checked={twoWay}
      />
    </label>

    {#if twoWay}
      <label class="grid gap-1">
        <span class="text-muted-foreground">{m.relation_reciprocal_name()}</span>
        <Input
          bind:value={reciprocalName}
          maxlength={CONTAINERS.propertyNameMaxChars}
          aria-invalid={!reciprocalNameValid || undefined}
          data-testid="relation-reciprocal-name"
          placeholder={m.relation_reciprocal_name_placeholder()}
          autocomplete="off"
          class="h-8 text-sm group-data-[presentation=sheet]/surface:h-touch"
        />
      </label>
    {/if}
  {/if}

  {#if dirty}
    <Button
      size="sm"
      class="w-full"
      disabled={saving || !reciprocalNameValid}
      data-testid="relation-apply-pairing"
      onclick={() => void apply()}
    >
      {m.relation_apply()}
    </Button>
  {/if}
</div>
