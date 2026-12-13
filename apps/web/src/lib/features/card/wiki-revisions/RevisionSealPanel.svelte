<!--
  Immutable SHA-256 ELN revision sealing (`연구노트 시점 봉인`), deterministic
  verification card, Reviewer/PI counter-sign (`점검자 확인`), and downloadable
  verification receipt (`downloadPageRevisionSealReceipt`).
-->
<script lang="ts">
  import DownloadIcon from '@lucide/svelte/icons/download';
  import RefreshCwIcon from '@lucide/svelte/icons/refresh-cw';
  import ShieldCheckIcon from '@lucide/svelte/icons/shield-check';
  import StampIcon from '@lucide/svelte/icons/stamp';

  import { SEALS } from '$lib/api/contract-bounds.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { saveBlob } from '$lib/save.ts';
  import { isBackendError } from '$lib/state/backend.ts';
  import { problemLine } from '$lib/state/problem-line.ts';
  import type {
    SealVerification,
    WikiRevisions,
    WikiRevisionSeal,
  } from '$lib/state/wiki-revisions-types.ts';
  import { Button } from '$lib/ui/button/index.js';
  import { Input } from '$lib/ui/input/index.js';

  interface Props {
    wikiId: string;
    pageId: string;
    version: number;
    seal: WikiRevisionSeal | undefined;
    canEdit: boolean;
    currentUserId: string | undefined;
    resolveUser: (userId: string) => string;
    formatTime: (ms: number) => string;
    loadClient: () => Promise<WikiRevisions>;
    writeJoined?: (<T>(write: () => Promise<T>) => Promise<T>) | undefined;
    onSealChanged: (seal: WikiRevisionSeal) => void;
  }

  let {
    wikiId,
    pageId,
    version,
    seal,
    canEdit,
    currentUserId,
    resolveUser,
    formatTime,
    loadClient,
    writeJoined,
    onSealChanged,
  }: Props = $props();

  const uid = $props.id();
  let sealNote = $state('');
  let signOffNote = $state('');
  let busy = $state<'seal' | 'signoff' | 'receipt' | undefined>(undefined);
  let errorText = $state<string | undefined>(undefined);
  let verifyTick = $state(0);

  class VerifySession {
    status = $state<'loading' | 'ready' | 'failed'>('loading');
    result = $state.raw<SealVerification>();
    #closed = false;

    constructor(wId: string, pId: string, ver: number, getApi: () => Promise<WikiRevisions>) {
      void getApi()
        .then((api) => api.verifySeal(wId, pId, ver))
        .then(
          (res) => {
            if (this.#closed) return;
            this.result = res;
            this.status = 'ready';
          },
          () => {
            if (this.#closed) return;
            this.result = undefined;
            this.status = 'failed';
          },
        );
    }

    close(): void {
      this.#closed = true;
    }
  }

  const verification = $derived.by(() => {
    const tick = verifyTick;
    if (!seal || tick < 0) return undefined;
    return new VerifySession(wikiId, pageId, version, loadClient);
  });

  $effect(() => {
    const active = verification;
    return () => {
      active?.close();
    };
  });

  const isAuthor = $derived(
    seal !== undefined && currentUserId !== undefined && seal.sealedBy === currentUserId,
  );
  const alreadySigned = $derived(
    seal !== undefined &&
      currentUserId !== undefined &&
      seal.signOffs.some((s) => s.reviewerId === currentUserId),
  );

  /** What a failure says: the plan's refusal, or `otherwise`, the action's own line. */
  function describeError(error: unknown, otherwise: () => string): string {
    if (isBackendError(error) && error.reason === 'plan_limit') {
      return m.wiki_rev_seal_plan_required();
    }
    return problemLine(error, otherwise);
  }

  function runJoined<T>(write: () => Promise<T>): Promise<T> {
    return writeJoined ? writeJoined(write) : write();
  }

  async function createSeal(): Promise<void> {
    if (busy) return;
    busy = 'seal';
    errorText = undefined;
    try {
      const api = await loadClient();
      const created = await runJoined(() => api.seal(wikiId, pageId, version, sealNote.trim()));
      sealNote = '';
      onSealChanged(created);
      verifyTick += 1;
    } catch (error) {
      errorText = describeError(error, m.wiki_rev_seal_failed);
    } finally {
      busy = undefined;
    }
  }

  async function submitSignOff(): Promise<void> {
    if (busy) return;
    busy = 'signoff';
    errorText = undefined;
    try {
      const api = await loadClient();
      const updated = await runJoined(() =>
        api.counterSign(wikiId, pageId, version, signOffNote.trim()),
      );
      signOffNote = '';
      onSealChanged(updated);
      verifyTick += 1;
    } catch (error) {
      errorText = describeError(error, m.wiki_rev_signoff_failed);
    } finally {
      busy = undefined;
    }
  }

  async function downloadReceipt(): Promise<void> {
    if (busy) return;
    busy = 'receipt';
    errorText = undefined;
    try {
      const api = await loadClient();
      const receipt = await api.downloadReceipt(wikiId, pageId, version);
      saveBlob(receipt.bytes, receipt.name);
    } catch (error) {
      errorText = describeError(error, m.app_problem_load);
    } finally {
      busy = undefined;
    }
  }
</script>

<div
  class="grid min-h-0 flex-1 content-start gap-4 overflow-y-auto overscroll-contain p-4"
  data-testid="wiki-seal-panel"
>
  <section class="grid gap-3 rounded-lg border bg-card p-4">
    <div class="flex flex-wrap items-center justify-between gap-2">
      <h3 class="flex items-center gap-1.5 text-sm font-semibold">
        <ShieldCheckIcon class="size-4 text-primary" aria-hidden="true" />
        {m.wiki_rev_seal_heading()}
      </h3>
      {#if seal && verification?.result}
        <span
          class={[
            'rounded-full px-2.5 py-0.5 text-xs font-medium',
            verification.result.verified
              ? 'bg-primary/10 text-primary'
              : 'bg-destructive/10 text-destructive',
          ]}
          data-testid="wiki-seal-verified-badge"
          data-verified={verification.result.verified ? 'true' : 'false'}
        >
          {verification.result.verified ? m.wiki_rev_verify_ok() : m.wiki_rev_verify_fail()}
        </span>
      {:else if seal && verification?.status === 'failed'}
        <span
          class="rounded-full bg-destructive/10 px-2.5 py-0.5 text-xs font-medium text-destructive"
          role="alert"
          data-testid="wiki-seal-verify-failed"
        >
          {m.wiki_rev_verify_error()}
        </span>
      {:else if seal && verification?.status === 'loading'}
        <span
          class="rounded-full bg-muted px-2.5 py-0.5 text-xs font-medium text-muted-foreground"
          role="status"
          data-testid="wiki-seal-verify-loading"
        >
          {m.wiki_rev_verify_checking()}
        </span>
      {/if}
    </div>

    {#if errorText}
      <p
        class="rounded-md border border-destructive/40 bg-destructive/10 px-3 py-2 text-xs text-destructive"
        role="alert"
        data-testid="wiki-seal-error"
      >
        {errorText}
      </p>
    {/if}

    {#if !seal}
      <p class="text-xs text-muted-foreground">{m.wiki_rev_seal_empty()}</p>
      {#if canEdit}
        <div class="grid gap-2">
          <label for="{uid}-seal-note" class="text-xs font-medium">
            {m.wiki_rev_seal_note_label()}
          </label>
          <Input
            id="{uid}-seal-note"
            bind:value={sealNote}
            maxlength={SEALS.noteMaxChars}
            placeholder={m.wiki_rev_seal_note_placeholder()}
            data-testid="wiki-seal-note-input"
            class="roomy:h-touch"
          />
          <div class="flex justify-end">
            <Button
              size="sm"
              class="roomy:min-h-touch"
              disabled={busy !== undefined}
              data-testid="wiki-seal-submit"
              onclick={() => void createSeal()}
            >
              <ShieldCheckIcon aria-hidden="true" />
              {busy === 'seal' ? m.wiki_rev_seal_sealing() : m.wiki_rev_seal_button()}
            </Button>
          </div>
        </div>
      {/if}
    {:else}
      <dl class="grid gap-2 text-xs">
        <div class="grid gap-0.5">
          <dt class="text-muted-foreground">{m.wiki_rev_field_digest()}</dt>
          <dd
            class="rounded bg-muted px-2 py-1 font-mono break-all text-foreground"
            data-testid="wiki-seal-digest"
          >
            {seal.contentSha256}
          </dd>
        </div>
        <div class="grid gap-2 sm:grid-cols-2">
          <div>
            <dt class="text-muted-foreground">{m.wiki_rev_field_sealed_at()}</dt>
            <dd class="font-mono text-foreground">
              {verification?.result?.sealedAtRfc3339 ?? formatTime(seal.sealedAt)}
            </dd>
          </div>
          <div>
            <dt class="text-muted-foreground">{m.wiki_rev_field_author()}</dt>
            <dd class="font-medium text-foreground">{resolveUser(seal.sealedBy)}</dd>
          </div>
        </div>
        <div class="grid gap-2 sm:grid-cols-2">
          <div>
            <dt class="text-muted-foreground">{m.wiki_rev_field_attachments()}</dt>
            <dd class="tabular-nums">{seal.attachments.length}</dd>
          </div>
          {#if seal.note}
            <div>
              <dt class="text-muted-foreground">{m.wiki_rev_field_note()}</dt>
              <dd class="break-words">{seal.note}</dd>
            </div>
          {/if}
        </div>
      </dl>

      <div class="flex flex-wrap gap-2 pt-1">
        <Button
          variant="outline"
          size="sm"
          class="roomy:min-h-touch"
          disabled={busy !== undefined}
          data-testid="wiki-seal-reverify"
          onclick={() => {
            verifyTick += 1;
          }}
        >
          <RefreshCwIcon aria-hidden="true" />
          {m.wiki_rev_verify_recheck()}
        </Button>
        <Button
          variant="outline"
          size="sm"
          class="roomy:min-h-touch"
          disabled={busy !== undefined}
          data-testid="wiki-seal-receipt"
          onclick={() => void downloadReceipt()}
        >
          <DownloadIcon aria-hidden="true" />
          {m.wiki_rev_receipt_download()}
        </Button>
      </div>
    {/if}
  </section>

  {#if seal}
    <section class="grid gap-3 rounded-lg border bg-card p-4" data-testid="wiki-seal-signoffs">
      <h3 class="flex items-center gap-1.5 text-sm font-semibold">
        <StampIcon class="size-4 text-primary" aria-hidden="true" />
        {m.wiki_rev_signoff_heading()}
      </h3>

      {#if seal.signOffs.length === 0}
        <p class="text-xs text-muted-foreground">{m.wiki_rev_signoff_empty()}</p>
      {:else}
        <ul class="grid gap-2">
          {#each seal.signOffs as signoff (signoff.id)}
            <li
              class="grid gap-0.5 rounded-md border bg-muted/40 px-3 py-2 text-xs"
              data-testid="wiki-seal-signoff-row"
            >
              <div class="flex flex-wrap items-center justify-between gap-2">
                <span class="font-medium text-foreground">{resolveUser(signoff.reviewerId)}</span>
                <span class="text-muted-foreground">{formatTime(signoff.signedAt)}</span>
              </div>
              {#if signoff.note}
                <p class="break-words text-muted-foreground">{signoff.note}</p>
              {/if}
            </li>
          {/each}
        </ul>
      {/if}

      {#if canEdit && isAuthor}
        <p class="text-xs text-muted-foreground" data-testid="wiki-seal-self-hint">
          {m.wiki_rev_signoff_self_hint()}
        </p>
      {:else if canEdit && !alreadySigned}
        <div class="grid gap-2 border-t pt-3">
          <label for="{uid}-signoff-note" class="text-xs font-medium">
            {m.wiki_rev_signoff_note_label()}
          </label>
          <Input
            id="{uid}-signoff-note"
            bind:value={signOffNote}
            maxlength={SEALS.noteMaxChars}
            placeholder={m.wiki_rev_signoff_note_placeholder()}
            data-testid="wiki-signoff-note-input"
            class="roomy:h-touch"
          />
          <div class="flex justify-end">
            <Button
              size="sm"
              class="roomy:min-h-touch"
              disabled={busy !== undefined}
              data-testid="wiki-signoff-submit"
              onclick={() => void submitSignOff()}
            >
              <StampIcon aria-hidden="true" />
              {busy === 'signoff' ? m.wiki_rev_signoff_signing() : m.wiki_rev_signoff_button()}
            </Button>
          </div>
        </div>
      {/if}
    </section>
  {/if}
</div>
