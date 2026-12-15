<!--
  Line-by-line Markdown diff comparing any two kept revisions of a wiki page
  (`getPageBodyVersionDiff`). Uses theme tokens exclusively
  (`--diff-*`, `--code-*`) and wraps long lines cleanly on 390px viewports.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { BodyVersion } from '$lib/state/body-versions.ts';
  import type {
    WikiDiffLineKind,
    WikiRevisionDiff,
    WikiRevisions,
  } from '$lib/state/wiki-revisions-types.ts';
  import { Button } from '$lib/ui/button/index.js';

  interface Props {
    wikiId: string;
    pageId: string;
    versions: readonly BodyVersion[];
    fromVersion: number;
    toVersion: number;
    loadClient: () => Promise<WikiRevisions>;
    whenKept: (version: BodyVersion) => string;
  }

  let {
    wikiId,
    pageId,
    versions,
    fromVersion = $bindable(),
    toVersion = $bindable(),
    loadClient,
    whenKept,
  }: Props = $props();

  const uid = $props.id();
  let retryTick = $state(0);

  class DiffSession {
    status = $state<'loading' | 'ready' | 'failed'>('loading');
    diff = $state.raw<WikiRevisionDiff>();
    #closed = false;

    constructor(
      wId: string,
      pId: string,
      from: number,
      to: number,
      getApi: () => Promise<WikiRevisions>,
    ) {
      void getApi()
        .then((api) => api.diff(wId, pId, from, to))
        .then(
          (result) => {
            if (this.#closed) return;
            this.diff = result;
            this.status = 'ready';
          },
          () => {
            if (this.#closed) return;
            this.diff = undefined;
            this.status = 'failed';
          },
        );
    }

    close(): void {
      this.#closed = true;
    }
  }

  const ordered = $derived([...versions].sort((a, b) => a.version - b.version));
  const sameVersion = $derived(fromVersion === toVersion);

  const session = $derived.by(() => {
    const attempt = retryTick;
    if (sameVersion || attempt < 0) return undefined;
    return new DiffSession(wikiId, pageId, fromVersion, toVersion, loadClient);
  });

  $effect(() => {
    const active = session;
    return () => {
      active?.close();
    };
  });

  function lineClass(kind: WikiDiffLineKind): string {
    if (kind === 'added') return 'diff-line-added';
    if (kind === 'removed') return 'diff-line-removed';
    return 'diff-line-equal';
  }

  function markerClass(kind: WikiDiffLineKind): string {
    if (kind === 'added') return 'diff-marker-added';
    if (kind === 'removed') return 'diff-marker-removed';
    return 'text-muted-foreground';
  }

  function marker(kind: WikiDiffLineKind): string {
    if (kind === 'added') return '+';
    if (kind === 'removed') return '-';
    return ' ';
  }

  function handleSelect(which: 'from' | 'to', event: Event): void {
    const parsed = Number((event.currentTarget as HTMLSelectElement).value);
    if (!Number.isInteger(parsed) || parsed <= 0) return;
    if (which === 'from') fromVersion = parsed;
    else toVersion = parsed;
  }
</script>

<div class="flex min-h-0 flex-1 flex-col" data-testid="wiki-line-diff">
  <div class="flex min-w-0 flex-wrap items-end gap-2 border-b bg-muted/40 px-4 py-2.5">
    <div class="grid min-w-0 flex-1 basis-32 gap-1">
      <label for="{uid}-from" class="text-xs font-medium text-muted-foreground">
        {m.wiki_rev_compare_from()}
      </label>
      <select
        id="{uid}-from"
        class="min-h-9 w-full min-w-0 rounded-md border border-input-border bg-background px-2 text-base text-foreground fine:md:text-sm roomy:min-h-touch"
        value={String(fromVersion)}
        data-testid="wiki-diff-from"
        onchange={(e) => {
          handleSelect('from', e);
        }}
      >
        {#each ordered as v (v.version)}
          <option value={String(v.version)}>v{v.version} · {whenKept(v)}</option>
        {/each}
      </select>
    </div>

    <div class="grid min-w-0 flex-1 basis-32 gap-1">
      <label for="{uid}-to" class="text-xs font-medium text-muted-foreground">
        {m.wiki_rev_compare_to()}
      </label>
      <select
        id="{uid}-to"
        class="min-h-9 w-full min-w-0 rounded-md border border-input-border bg-background px-2 text-base text-foreground fine:md:text-sm roomy:min-h-touch"
        value={String(toVersion)}
        data-testid="wiki-diff-to"
        onchange={(e) => {
          handleSelect('to', e);
        }}
      >
        {#each ordered as v (v.version)}
          <option value={String(v.version)}>v{v.version} · {whenKept(v)}</option>
        {/each}
      </select>
    </div>

    {#if session?.status === 'ready' && session.diff}
      <p
        class="shrink-0 self-center text-xs font-medium text-muted-foreground tabular-nums"
        data-testid="wiki-diff-stats"
      >
        {m.wiki_rev_diff_stats({
          added: session.diff.addedLines,
          removed: session.diff.removedLines,
        })}
      </p>
    {/if}
  </div>

  <div class="min-h-0 flex-1 overflow-y-auto overscroll-contain p-3 sm:p-4">
    {#if sameVersion}
      <p class="py-8 text-center text-sm text-muted-foreground" data-testid="wiki-diff-same">
        {m.wiki_rev_diff_same()}
      </p>
    {:else if session?.status === 'loading'}
      <p class="py-8 text-center text-sm text-muted-foreground" role="status">
        {m.app_loading()}
      </p>
    {:else if session?.status === 'failed'}
      <div class="grid justify-items-start gap-2 py-4" role="alert">
        <p class="text-sm">{m.wiki_rev_diff_failed()}</p>
        <Button
          variant="outline"
          size="sm"
          class="roomy:min-h-touch"
          onclick={() => {
            retryTick += 1;
          }}
        >
          {m.app_retry()}
        </Button>
      </div>
    {:else if session?.diff}
      {#if session.diff.truncated}
        <p class="mb-3 rounded-md border bg-muted/50 px-3 py-2 text-xs text-muted-foreground">
          {m.wiki_rev_diff_truncated()}
        </p>
      {/if}
      {#if session.diff.hunks.length === 0}
        <p class="py-8 text-center text-sm text-muted-foreground" data-testid="wiki-diff-empty">
          {m.wiki_rev_diff_empty()}
        </p>
      {:else}
        <div class="grid min-w-0 grid-cols-1 gap-3" data-testid="wiki-diff-hunks">
          {#each session.diff.hunks as hunk (`${hunk.fromStart}:${hunk.fromCount}:${hunk.toStart}:${hunk.toCount}`)}
            <section class="min-w-0 overflow-hidden rounded-md border">
              <h3 class="border-b bg-muted px-2.5 py-1 font-mono text-xs text-muted-foreground">
                @@ -{hunk.fromStart},{hunk.fromCount} +{hunk.toStart},{hunk.toCount} @@
              </h3>
              <ol class="grid min-w-0 grid-cols-1 divide-y divide-border/40">
                {#each hunk.lines as line, idx (`${idx}:${line.kind}:${line.fromLine ?? 'x'}:${line.toLine ?? 'x'}`)}
                  <li
                    class={[
                      'flex min-w-0 items-start gap-1.5 px-2 py-1 font-mono text-xs leading-relaxed',
                      lineClass(line.kind),
                    ]}
                    data-diff-kind={line.kind}
                    data-testid="wiki-diff-line"
                  >
                    <span
                      class="min-w-8 shrink-0 text-right text-muted-foreground tabular-nums select-none"
                      aria-hidden="true"
                    >
                      {line.fromLine ?? ''}
                    </span>
                    <span
                      class="min-w-8 shrink-0 text-right text-muted-foreground tabular-nums select-none"
                      aria-hidden="true"
                    >
                      {line.toLine ?? ''}
                    </span>
                    <span
                      class={[
                        'w-3 shrink-0 text-center font-semibold select-none',
                        markerClass(line.kind),
                      ]}
                      aria-hidden="true"
                    >
                      {marker(line.kind)}
                    </span>
                    <span class="min-w-0 flex-1 break-words whitespace-pre-wrap">{line.text}</span>
                  </li>
                {/each}
              </ol>
            </section>
          {/each}
        </div>
      {/if}
    {/if}
  </div>
</div>

<style>
  .diff-line-added {
    background-color: var(--diff-added);
    border-inline-start: 3px solid var(--diff-added-line);
  }

  .diff-line-removed {
    background-color: var(--diff-removed);
    border-inline-start: 3px dashed var(--diff-removed-line);
  }

  .diff-line-equal {
    border-inline-start: 3px solid transparent;
  }

  .diff-marker-added {
    color: var(--code-added);
  }

  .diff-marker-removed {
    color: var(--code-removed);
  }
</style>
