<!--
  The intake-form consent record of a card (`getCardFormConsent`), shown in
  the card detail to board admins when the card was submitted through an intake
  form that asked for consent. A 404 (not submitted through a consent form) or
  403 (not a board admin) renders nothing.
-->
<script lang="ts">
  import ShieldCheckIcon from '@lucide/svelte/icons/shield-check';
  import { untrack } from 'svelte';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { displayDateTime, type DisplayContext } from '$lib/logic/format.ts';
  import { isBackendError, isOwnSpace, type CardSummary } from '$lib/state/backend.ts';
  import type { FormConsentRecord } from '$lib/state/board-form-types.ts';
  import type { BoardStore } from '$lib/state/board.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';

  interface Props {
    board: BoardStore;
    card: CardSummary;
  }

  let { board, card }: Props = $props();

  const uid = $props.id();
  const workspace = $derived(board.workspace);
  const workspaceId = $derived(board.board?.workspaceId);
  const boardId = $derived(board.boardId);
  const cardId = $derived(card.id);
  const eligible = $derived(
    board.canShare &&
      !isOwnSpace(workspace.info) &&
      !board.board?.isTemplate &&
      !card.fields.isTemplate &&
      card.createdBy === '' &&
      Boolean(workspaceId) &&
      Boolean(workspace.backend.boardForms),
  );

  let record = $state.raw<FormConsentRecord | undefined>(undefined);
  let failed = $state(false);
  let attempt = $state(0);
  let seq = 0;

  $effect(() => {
    const wsId = workspaceId;
    const currentBoardId = boardId;
    const currentCardId = cardId;
    const shouldRead = eligible;
    const retryTurn = attempt;
    const turn = ++seq;
    const loader = untrack(() => {
      record = undefined;
      failed = false;
      return workspace.backend.boardForms;
    });
    if (!shouldRead || !loader || !wsId || retryTurn < 0) return;
    const stop = new AbortController();
    void (async () => {
      try {
        const forms = await loader();
        if (!forms.consent || turn !== seq) return;
        const found = await forms.consent(wsId, currentBoardId, currentCardId, stop.signal);
        if (turn !== seq) return;
        record = found;
      } catch (error: unknown) {
        if (turn !== seq || stop.signal.aborted) return;
        if (isBackendError(error) && (error.status === 404 || error.status === 403)) return;
        failed = true;
      }
    })();
    return () => {
      ++seq;
      stop.abort();
    };
  });

  const formatContext = $derived<DisplayContext>({
    locale: workspace.locale,
    timeZone: workspace.regional.timeZone,
    hourCycle: workspace.regional.hourCycle,
  });
</script>

{#if record}
  <section
    class="grid gap-2 rounded-lg border border-border bg-muted/40 p-3 text-sm"
    aria-labelledby="{uid}-title"
    data-testid="card-form-consent"
  >
    <div class="flex flex-wrap items-center justify-between gap-2">
      <h3 id="{uid}-title" class="inline-flex items-center gap-1.5 font-medium text-foreground">
        <ShieldCheckIcon class="size-4 text-muted-foreground" aria-hidden="true" />
        <span>{m.card_form_consent_title()}</span>
      </h3>
      <time
        class="text-xs text-muted-foreground tabular-nums"
        datetime={new Date(record.acceptedAt).toISOString()}
        data-testid="card-form-consent-time"
      >
        {m.card_form_consent_accepted({
          when: displayDateTime(record.acceptedAt, formatContext),
        })}
      </time>
    </div>
    <blockquote
      class="rounded border border-border bg-background px-3 py-2 text-xs whitespace-pre-wrap text-foreground"
      data-testid="card-form-consent-text"
    >
      {record.consentText}
    </blockquote>
    <p
      class="truncate font-mono text-xs text-muted-foreground"
      data-testid="card-form-consent-digest"
    >
      {m.card_form_consent_digest({ digest: record.consentDigest })}
    </p>
  </section>
{:else if failed}
  <div
    class="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-border bg-muted/40 p-3 text-sm"
    data-testid="card-form-consent-error"
  >
    <p class="text-destructive" role="alert">{m.card_form_consent_failed()}</p>
    <Button
      type="button"
      variant="outline"
      size="sm"
      class="roomy:min-h-touch"
      data-testid="card-form-consent-retry"
      onclick={() => {
        attempt += 1;
      }}
    >
      {m.app_retry()}
    </Button>
  </div>
{/if}
