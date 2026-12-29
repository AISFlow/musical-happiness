<!--
  Modal dialog for creating a personal Cloze (`{{c1::...}}`) or Q/A FSRS
  flashcard with live lazy KaTeX preview, selection-to-cloze helper, tags,
  and an optional typed source anchor (`wiki`, `card`, `unit`, `file`, `paper`).
-->
<script lang="ts">
  import { untrack } from 'svelte';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { FsrsStore } from '$lib/state/fsrs.svelte.ts';
  import type {
    CreateFsrsCardRequest,
    FsrsCardKind,
    FsrsCardView,
    FsrsSourceAnchor,
  } from '$lib/state/fsrs-types.ts';
  import { isBackendError } from '$lib/state/problems.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';
  import * as Dialog from '$lib/ui/dialog/index.js';

  import { draftProblem, readTags } from './card-draft.ts';
  import FsrsCardFields from './FsrsCardFields.svelte';
  import FsrsSourcePicker from './FsrsSourcePicker.svelte';

  interface Props {
    open?: boolean;
    workspace: Workspace;
    workspaceId: string;
    store?: FsrsStore | undefined;
    deckContainerId?: string | null | undefined;
    initialSource?: FsrsSourceAnchor | null | undefined;
    lockSource?: boolean;
    onCreated?: ((card: FsrsCardView) => void) | undefined;
  }

  let {
    open = $bindable(false),
    workspace,
    workspaceId,
    store,
    deckContainerId = null,
    initialSource = null,
    lockSource = false,
    onCreated,
  }: Props = $props();

  let cardKind = $state<FsrsCardKind>('cloze');
  let front = $state('');
  let back = $state('');
  let tagsRaw = $state('');
  let source = $state<FsrsSourceAnchor | null>(null);
  let showPreview = $state(false);
  let saving = $state(false);
  let errorText = $state('');

  $effect(() => {
    if (!open) return;
    const seed = initialSource;
    untrack(() => {
      cardKind = 'cloze';
      front = '';
      back = '';
      tagsRaw = '';
      source = seed ? { ...seed } : null;
      showPreview = false;
      errorText = '';
    });
  });

  function normalizedSource(): FsrsSourceAnchor | null {
    if (!source || source.targetId.trim() === '') return null;
    if (source.kind !== 'paper' && !(source.containerId ?? '').trim()) return null;
    return {
      kind: source.kind,
      containerId: source.containerId?.trim() || null,
      targetId: source.targetId.trim(),
      pageNumber: source.pageNumber ?? null,
      sectionAnchor: source.sectionAnchor?.trim() ?? '',
      quote: source.quote?.trim() ?? '',
    };
  }

  async function submit(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    if (saving) return;
    const trimmedFront = front.trim();
    const trimmedBack = back.trim();
    const tags = readTags(tagsRaw);
    // The server asks a new cloze card for its first deletion unless it is told another.
    const draft = { cardKind, clozeIndex: 1, front: trimmedFront, back: trimmedBack, tags };
    errorText = draftProblem(draft) ?? '';
    if (errorText !== '') return;
    saving = true;
    try {
      const anchor = normalizedSource();
      const request: CreateFsrsCardRequest = {
        cardKind,
        front: trimmedFront,
        back: trimmedBack,
        deckContainerId: deckContainerId ?? anchor?.containerId ?? null,
        tags,
        source: anchor,
      };
      let created: FsrsCardView | undefined;
      if (store) {
        created = await store.create(workspaceId, request);
        if (!created && store.planBlocked) errorText = m.fsrs_plan_readonly();
      } else {
        const api = await workspace.backend.fsrs?.();
        if (api) created = await api.createCard(workspaceId, request);
      }
      if (created) {
        open = false;
        onCreated?.(created);
      }
    } catch (error) {
      if (isBackendError(error) && error.status === 403 && error.reason === 'plan_limit') {
        errorText = m.fsrs_plan_readonly();
      } else {
        workspace.report('save', error);
      }
    } finally {
      saving = false;
    }
  }
</script>

<Dialog.Root bind:open>
  <Dialog.Content class="max-w-xl" data-testid="fsrs-create-dialog">
    <Dialog.Header>
      <Dialog.Title>{m.fsrs_create_title()}</Dialog.Title>
    </Dialog.Header>

    <form class="flex flex-col gap-3" onsubmit={(event) => void submit(event)}>
      <div class="flex flex-wrap items-center justify-between gap-2">
        <div class="flex items-center gap-1.5" role="group" aria-label={m.fsrs_create_title()}>
          {#each ['cloze', 'qa'] as const as kind (kind)}
            <button
              type="button"
              aria-pressed={cardKind === kind}
              data-testid="fsrs-kind-{kind}"
              class={[
                'min-h-8 rounded-md border px-3 text-xs font-medium transition-colors roomy:min-h-touch',
                cardKind === kind
                  ? 'border-foreground bg-foreground text-background'
                  : 'border-border bg-background text-muted-foreground hover:bg-muted',
              ]}
              onclick={() => {
                cardKind = kind;
                errorText = '';
              }}
            >
              {kind === 'cloze' ? m.fsrs_kind_cloze() : m.fsrs_kind_qa()}
            </button>
          {/each}
        </div>

        <button
          type="button"
          aria-pressed={showPreview}
          data-testid="fsrs-preview-toggle"
          class="min-h-8 rounded-md border border-border px-2.5 text-xs font-medium text-muted-foreground hover:bg-muted roomy:min-h-touch"
          onclick={() => {
            showPreview = !showPreview;
          }}
        >
          {m.fsrs_create_preview()}
        </button>
      </div>

      <FsrsCardFields
        bind:front
        bind:back
        bind:tags={tagsRaw}
        {cardKind}
        {showPreview}
        onEdited={() => {
          errorText = '';
        }}
      />

      <FsrsSourcePicker
        {workspace}
        {source}
        locked={lockSource}
        onChange={(next: FsrsSourceAnchor | null) => {
          source = next;
        }}
      />

      {#if errorText}
        <p class="text-xs text-destructive" role="alert" data-testid="fsrs-create-error">
          {errorText}
        </p>
      {/if}

      <Dialog.Footer>
        <Button
          type="button"
          variant="ghost"
          size="sm"
          class="roomy:min-h-touch"
          onclick={() => {
            open = false;
          }}
        >
          {m.shared_cancel()}
        </Button>
        <Button
          type="submit"
          size="sm"
          disabled={saving}
          class="roomy:min-h-touch"
          data-testid="fsrs-create-submit"
        >
          {m.fsrs_create_submit()}
        </Button>
      </Dialog.Footer>
    </form>
  </Dialog.Content>
</Dialog.Root>
