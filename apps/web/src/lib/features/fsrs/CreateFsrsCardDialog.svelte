<!--
  Modal dialog for creating a personal Cloze (`{{c1::...}}`) or Q/A FSRS
  flashcard with live lazy KaTeX preview, selection-to-cloze helper, tags,
  and an optional typed source anchor (`wiki`, `card`, `unit`, `file`, `paper`).
-->
<script lang="ts">
  import { untrack } from 'svelte';

  import { FSRS } from '$lib/api/contract-bounds.ts';
  import MathText from '$lib/components/math/MathText.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { hasClozeSyntax, wrapSelectionAsCloze } from '$lib/logic/fsrs-cloze.ts';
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

  import FsrsClozeText from './FsrsClozeText.svelte';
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

  const uid = $props.id();
  let cardKind = $state<FsrsCardKind>('cloze');
  let front = $state('');
  let back = $state('');
  let tagsRaw = $state('');
  let source = $state<FsrsSourceAnchor | null>(null);
  let showPreview = $state(false);
  let saving = $state(false);
  let errorText = $state('');
  let frontInput = $state<HTMLTextAreaElement | undefined>(undefined);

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

  function wrapCloze(): void {
    const start = frontInput?.selectionStart ?? front.length;
    const end = frontInput?.selectionEnd ?? front.length;
    const next = wrapSelectionAsCloze(front, start, end, 1);
    front = next.text;
    errorText = '';
    requestAnimationFrame(() => {
      frontInput?.focus();
      frontInput?.setSelectionRange(next.caret, next.caret);
    });
  }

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
    if (trimmedFront === '') {
      errorText = m.fsrs_create_error_front();
      return;
    }
    if (cardKind === 'cloze' && !hasClozeSyntax(trimmedFront)) {
      errorText = m.fsrs_create_error_cloze({ syntax: '{{c1::…}}' });
      return;
    }
    if (cardKind === 'qa' && trimmedBack === '') {
      errorText = m.fsrs_create_error_back();
      return;
    }
    errorText = '';
    saving = true;
    try {
      const tags = tagsRaw
        .split(/[\s,]+/)
        .map((tag) => tag.trim().replace(/^#/, ''))
        .filter(Boolean);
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
  <Dialog.Content
    class="max-h-[calc(100dvh-2rem-var(--safe-top)-var(--safe-bottom)-var(--keyboard))] max-w-xl overflow-y-auto"
    data-testid="fsrs-create-dialog"
  >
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

      <div class="flex flex-col gap-1.5">
        <div class="flex flex-wrap items-center justify-between gap-2">
          <label for="{uid}-front" class="text-xs font-medium text-foreground">
            {m.fsrs_create_front()}
          </label>
          {#if cardKind === 'cloze'}
            <button
              type="button"
              data-testid="fsrs-wrap-cloze"
              class="rounded border border-border bg-muted/50 px-2 py-0.5 text-xs text-foreground hover:bg-muted"
              onclick={wrapCloze}
            >
              {m.fsrs_create_wrap_cloze({ syntax: '{{c1::…}}' })}
            </button>
          {/if}
        </div>
        <textarea
          id="{uid}-front"
          bind:this={frontInput}
          bind:value={front}
          rows="3"
          maxlength={FSRS.cardTextMaxChars}
          placeholder={cardKind === 'cloze'
            ? m.fsrs_create_front_cloze_placeholder({ example: '{{c1::$e^{i\\pi} + 1 = 0$}}' })
            : m.fsrs_create_front_qa_placeholder()}
          data-testid="fsrs-front-input"
          class="w-full resize-y rounded-md border border-input-border bg-background px-3 py-2 text-base text-foreground placeholder:text-muted-foreground focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none md:text-sm"
        ></textarea>
      </div>

      <div class="flex flex-col gap-1.5">
        <label for="{uid}-back" class="text-xs font-medium text-foreground">
          {m.fsrs_create_back()}
        </label>
        <textarea
          id="{uid}-back"
          bind:value={back}
          rows="2"
          maxlength={FSRS.cardTextMaxChars}
          placeholder={m.fsrs_create_back_placeholder()}
          data-testid="fsrs-back-input"
          class="w-full resize-y rounded-md border border-input-border bg-background px-3 py-2 text-base text-foreground placeholder:text-muted-foreground focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none md:text-sm"
        ></textarea>
      </div>

      {#if showPreview}
        <div
          class="flex flex-col gap-2 rounded-lg border bg-muted/30 p-3 text-sm"
          data-testid="fsrs-create-preview-box"
        >
          <FsrsClozeText {cardKind} {front} revealed={false} />
          {#if back.trim() !== ''}
            <div class="border-t pt-2 text-muted-foreground">
              <MathText text={back} />
            </div>
          {/if}
        </div>
      {/if}

      <label class="flex flex-col gap-1 text-xs font-medium text-foreground">
        <span>{m.fsrs_create_tags()}</span>
        <input
          type="text"
          bind:value={tagsRaw}
          placeholder={m.fsrs_create_tags_placeholder()}
          data-testid="fsrs-tags-input"
          class="min-h-9 rounded-md border border-input-border bg-background px-3 text-sm font-normal text-foreground placeholder:text-muted-foreground focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none"
        />
      </label>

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
