<!--
  Optional typed source-anchor picker (`wiki`, `card`, `unit`, `file`, `paper`)
  for `CreateFsrsCardDialog.svelte`. Lists accessible workspace containers and
  items for wiki pages, board cards, and course units while allowing explicit
  file/paper target IDs, section heading anchors, page numbers, and quotes.
-->
<script lang="ts">
  import { untrack } from 'svelte';

  import { FSRS } from '$lib/api/contract-bounds.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { FsrsSourceAnchor, FsrsSourceKind } from '$lib/state/fsrs-types.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';

  import { sourceKindLabel } from './fsrs-labels.ts';

  interface SourceOption {
    readonly id: string;
    readonly title: string;
  }

  interface Props {
    workspace: Workspace;
    source: FsrsSourceAnchor | null;
    locked?: boolean;
    onChange: (next: FsrsSourceAnchor | null) => void;
  }

  let { workspace, source, locked = false, onChange }: Props = $props();

  const uid = $props.id();
  const SOURCE_KINDS: readonly FsrsSourceKind[] = ['wiki', 'card', 'unit', 'file', 'paper'];

  let items = $state.raw<SourceOption[]>([]);
  let loadingItems = $state(false);
  let loadGen = 0;

  const sourceKind = $derived(source?.kind);
  const sourceContainerId = $derived(source?.containerId ?? '');

  const containers = $derived.by(() => {
    if (!sourceKind) return [];
    const wanted =
      sourceKind === 'wiki'
        ? 'wiki'
        : sourceKind === 'card'
          ? 'board'
          : sourceKind === 'unit'
            ? 'course'
            : undefined;
    return workspace.containers.filter(
      (container) => container.kind !== 'diary' && (!wanted || container.kind === wanted),
    );
  });

  async function loadTargetItems(kind: FsrsSourceKind, containerId: string): Promise<void> {
    const gen = ++loadGen;
    if (!containerId || kind === 'file' || kind === 'paper') {
      items = [];
      loadingItems = false;
      return;
    }
    loadingItems = true;
    try {
      let next: SourceOption[] = [];
      if (kind === 'wiki' && workspace.backend.wiki) {
        const pages = await workspace.backend.wiki.pages(containerId);
        next = pages.map((page) => ({ id: page.id, title: page.title || m.wiki_page_untitled() }));
      } else if (kind === 'unit' && workspace.backend.course) {
        const units = await workspace.backend.course.units(containerId);
        next = units
          .filter((unit) => unit.kind === 'unit')
          .map((unit) => ({ id: unit.id, title: unit.title || m.course_unit_untitled() }));
      } else if (kind === 'card') {
        const cards = await workspace.backend.cards(containerId);
        next = cards.map((card) => ({
          id: card.id,
          title: card.title || m['KanbanCard.untitled'](),
        }));
      }
      if (gen === loadGen) items = next;
    } catch (error) {
      if (gen === loadGen) {
        items = [];
        workspace.report('load', error);
      }
    } finally {
      if (gen === loadGen) loadingItems = false;
    }
  }

  $effect(() => {
    const kind = sourceKind;
    const containerId = sourceContainerId;
    if (!kind || locked) {
      items = [];
      return;
    }
    untrack(() => {
      void loadTargetItems(kind, containerId);
    });
  });

  function setKind(raw: string): void {
    if (raw === '') {
      onChange(null);
      return;
    }
    const kind = raw as FsrsSourceKind;
    onChange({
      kind,
      containerId: kind === 'paper' ? null : (source?.containerId ?? ''),
      targetId: '',
      pageNumber: null,
      sectionAnchor: '',
      quote: '',
    });
  }

  function update(patch: Partial<FsrsSourceAnchor>): void {
    if (!source) return;
    onChange({ ...source, ...patch });
  }
</script>

<fieldset class="flex min-w-0 flex-col gap-2.5 rounded-lg border bg-muted/20 p-3">
  <legend class="px-1 text-xs font-medium text-muted-foreground">
    {m.fsrs_create_source_kind()}
  </legend>

  {#if locked && source}
    <p class="text-xs font-medium text-foreground" data-testid="fsrs-source-locked">
      {sourceKindLabel(source.kind)}
      {#if source.sectionAnchor}· {source.sectionAnchor}{/if}
      {#if source.pageNumber}· {m.fsrs_source_page({ page: source.pageNumber })}{/if}
    </p>
  {:else}
    <select
      id="{uid}-kind"
      value={source?.kind ?? ''}
      aria-label={m.fsrs_create_source_kind()}
      data-testid="fsrs-source-kind-select"
      class="min-h-9 w-full min-w-0 rounded-md border border-input-border bg-background px-2.5 text-base text-foreground focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none fine:md:text-sm roomy:min-h-touch"
      onchange={(event) => {
        setKind(event.currentTarget.value);
      }}
    >
      <option value="">{m.fsrs_create_source_none()}</option>
      {#each SOURCE_KINDS as kind (kind)}
        <option value={kind}>{sourceKindLabel(kind)}</option>
      {/each}
    </select>
  {/if}

  {#if source}
    {#if !locked}
      {#if source.kind !== 'paper'}
        <label class="flex flex-col gap-1 text-xs text-muted-foreground">
          <span>{m.fsrs_create_source_container()}</span>
          <select
            value={source.containerId ?? ''}
            data-testid="fsrs-source-container-select"
            class="min-h-9 w-full min-w-0 rounded-md border border-input-border bg-background px-2.5 text-base text-foreground focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none fine:md:text-sm roomy:min-h-touch"
            onchange={(event) => {
              update({ containerId: event.currentTarget.value || null, targetId: '' });
            }}
          >
            <option value="">—</option>
            {#each containers as container (container.id)}
              <option value={container.id}>{container.title || container.id}</option>
            {/each}
          </select>
        </label>
      {/if}

      {#if source.kind === 'wiki' || source.kind === 'card' || source.kind === 'unit'}
        <label class="flex flex-col gap-1 text-xs text-muted-foreground">
          <span>{m.fsrs_create_source_item()}</span>
          <select
            value={source.targetId}
            disabled={loadingItems || !source.containerId}
            data-testid="fsrs-source-item-select"
            class="min-h-9 w-full min-w-0 rounded-md border border-input-border bg-background px-2.5 text-base text-foreground focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none disabled:opacity-50 fine:md:text-sm roomy:min-h-touch"
            onchange={(event) => {
              update({ targetId: event.currentTarget.value });
            }}
          >
            <option value="">—</option>
            {#each items as item (item.id)}
              <option value={item.id}>{item.title}</option>
            {/each}
          </select>
        </label>
      {:else}
        <label class="flex flex-col gap-1 text-xs text-muted-foreground">
          <span>{m.fsrs_create_source_target_id()}</span>
          <input
            type="text"
            value={source.targetId}
            data-testid="fsrs-source-target-input"
            class="min-h-9 w-full min-w-0 rounded-md border border-input-border bg-background px-2.5 text-base text-foreground focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none fine:md:text-sm roomy:min-h-touch"
            oninput={(event) => {
              update({ targetId: event.currentTarget.value.trim() });
            }}
          />
        </label>
      {/if}
    {/if}

    <div class="grid grid-cols-1 gap-2 sm:grid-cols-2">
      {#if source.kind === 'wiki' || source.kind === 'unit'}
        <label class="flex flex-col gap-1 text-xs text-muted-foreground">
          <span>{m.fsrs_create_source_section()}</span>
          <input
            type="text"
            value={source.sectionAnchor ?? ''}
            maxlength={FSRS.sourceSectionAnchorMaxChars}
            data-testid="fsrs-source-section-input"
            class="min-h-9 w-full min-w-0 rounded-md border border-input-border bg-background px-2.5 text-base text-foreground focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none fine:md:text-sm roomy:min-h-touch"
            oninput={(event) => {
              update({ sectionAnchor: event.currentTarget.value });
            }}
          />
        </label>
      {/if}
      {#if source.kind === 'file' || source.kind === 'paper'}
        <label class="flex flex-col gap-1 text-xs text-muted-foreground">
          <span>{m.fsrs_create_source_page()}</span>
          <input
            type="number"
            min={FSRS.sourcePageMin}
            max={FSRS.sourcePageMax}
            value={source.pageNumber ?? ''}
            data-testid="fsrs-source-page-input"
            class="min-h-9 w-full min-w-0 rounded-md border border-input-border bg-background px-2.5 text-base text-foreground focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none fine:md:text-sm roomy:min-h-touch"
            oninput={(event) => {
              const num = event.currentTarget.valueAsNumber;
              update({
                pageNumber:
                  Number.isSafeInteger(num) &&
                  num >= FSRS.sourcePageMin &&
                  num <= FSRS.sourcePageMax
                    ? num
                    : null,
              });
            }}
          />
        </label>
      {/if}
      <label class="flex flex-col gap-1 text-xs text-muted-foreground">
        <span>{m.fsrs_create_source_quote()}</span>
        <input
          type="text"
          value={source.quote ?? ''}
          maxlength={FSRS.sourceQuoteMaxChars}
          data-testid="fsrs-source-quote-input"
          class="min-h-9 w-full min-w-0 rounded-md border border-input-border bg-background px-2.5 text-base text-foreground focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none fine:md:text-sm roomy:min-h-touch"
          oninput={(event) => {
            update({ quote: event.currentTarget.value });
          }}
        />
      </label>
    </div>
  {/if}
</fieldset>
