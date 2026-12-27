<!--
  Finds a page of a wiki or a paper of the library to show on the canvas, by
  its title. Only what the reader sees themselves is found; nothing of a diary
  is ever among it.
-->
<script lang="ts">
  import LinkIcon from '@lucide/svelte/icons/link';

  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import PickerSurface from '$lib/components/picker-surface/PickerSurface.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { overlayPresentation } from '$lib/layout/presentation.ts';
  import { page } from '$lib/layout/room.svelte.ts';
  import { isReferenceTarget, type ReferenceTarget } from '$lib/logic/canvas-items.ts';
  import { referenceTitles } from '$lib/state/reference-titles.svelte.ts';
  import { Input } from '$lib/ui/input/index.js';

  import { getCanvas } from './canvas-context.ts';
  import { bylineOf } from './cited-papers.svelte.ts';

  interface Props {
    onPick: (kind: ReferenceTarget, id: string) => void;
    disabled?: boolean;
  }

  let { onPick, disabled = false }: Props = $props();

  interface Found {
    readonly id: string;
    readonly title: string;
    readonly more: string;
  }

  const canvas = getCanvas();
  const uid = $props.id();
  let open = $state(false);
  let kind = $state<ReferenceTarget>('wiki');
  let term = $state('');
  let found = $state.raw<readonly Found[]>([]);
  let searched = $state(false);
  /** The most papers found at once, and how long the typing pauses before they are asked for. */
  const MOST = 30;
  const PAUSE = 250;
  /** Each search takes a turn: an answer of an earlier one is dropped. */
  let turn = 0;

  const KINDS: readonly { kind: ReferenceTarget; label: () => string }[] = [
    { kind: 'wiki', label: m.canvas_reference_page },
    { kind: 'paper', label: m.canvas_reference_paper },
  ];

  async function pages(words: string): Promise<Found[]> {
    const linked = await referenceTitles(canvas.board.workspace).search(words);
    return linked
      .filter((one) => one.kind === 'page' && isReferenceTarget('wiki', one.id))
      .map(({ id, title, icon }) => ({
        id,
        title: title || m['KanbanCard.untitled'](),
        more: icon,
      }));
  }

  /** The papers the words find, each once; without any words, the first of the library. */
  async function papers(words: string): Promise<Found[]> {
    const { backend, info } = canvas.board.workspace;
    const library = info && (await backend.library?.());
    if (!library) return [];
    const q = words.trim();
    const answered = q
      ? (await library.searchPapers(info.id, { q, limit: MOST })).hits
      : (await library.listItems(info.id, { limit: MOST })).items;
    const byKey = new Map(answered.map((paper) => [paper.citekey, paper]));
    return [...byKey].flatMap(([key, paper]) =>
      isReferenceTarget('paper', key)
        ? [{ id: key, title: paper.title ?? key, more: bylineOf(paper) }]
        : [],
    );
  }

  async function search(): Promise<void> {
    turn += 1;
    const mine = turn;
    if (kind === 'paper' && term !== '') await new Promise((done) => setTimeout(done, PAUSE));
    if (mine !== turn) return;
    const answer = await (kind === 'wiki' ? pages(term) : papers(term)).catch((error: unknown) => {
      canvas.board.workspace.report('load', error);
      return [];
    });
    if (mine !== turn) return;
    found = answer;
    searched = true;
  }

  function choose(next: ReferenceTarget): void {
    kind = next;
    found = [];
    searched = false;
    void search();
  }

  function pick(id: string): void {
    open = false;
    onPick(kind, id);
  }
</script>

<PickerSurface
  bind:open
  presentation={overlayPresentation(page.stage)}
  title={m.canvas_add_reference()}
  onOpenChange={(next) => {
    if (next) choose(kind);
  }}
>
  {#snippet trigger({ props }: { props: Record<string, unknown> })}
    <IconButton
      {...props}
      label={m.canvas_add_reference()}
      data-testid="canvas-add-reference"
      {disabled}
    >
      <LinkIcon />
    </IconButton>
  {/snippet}
  <div class="flex w-full flex-col gap-2 p-2" data-testid="canvas-reference-picker">
    <div class="flex gap-1" role="radiogroup" aria-label={m.canvas_add_reference()}>
      {#each KINDS as one (one.kind)}
        <label class={['kind text-sm', kind === one.kind && 'bg-accent']}>
          <input
            type="radio"
            name="{uid}-kind"
            class="sr-only"
            value={one.kind}
            checked={kind === one.kind}
            onchange={() => {
              choose(one.kind);
            }}
          />
          {one.label()}
        </label>
      {/each}
    </div>
    <Input
      type="search"
      aria-label={m.canvas_reference_search()}
      placeholder={m.canvas_reference_search()}
      data-testid="canvas-reference-search"
      bind:value={term}
      oninput={() => void search()}
    />
    <ul class="found" aria-live="polite">
      {#each found as one (one.id)}
        <li>
          <button
            type="button"
            class="w-full rounded-md px-2 py-1 text-left text-sm hover:bg-accent focus-visible:ring-2 focus-visible:ring-ring roomy:min-h-touch"
            onclick={() => {
              pick(one.id);
            }}
          >
            <span class="line-clamp-2 font-medium">{one.title}</span>
            {#if one.more}<span class="text-xs text-muted-foreground">{one.more}</span>{/if}
          </button>
        </li>
      {:else}
        {#if searched && (kind === 'paper' || term.trim() !== '')}
          <li class="px-2 py-1 text-sm text-muted-foreground">{m.canvas_reference_none()}</li>
        {/if}
      {/each}
    </ul>
  </div>
</PickerSurface>

<style>
  .kind {
    flex: 1;
    cursor: pointer;
    border-radius: 6px;
    padding: 6px 10px;
    text-align: center;
  }
  .kind:has(:focus-visible) {
    outline: 2px solid var(--ring);
  }
  .found {
    max-height: 40vh;
    overflow-y: auto;
  }
</style>
