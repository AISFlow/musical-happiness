<!-- Strictly lazy-loaded revision history dialog (wikiRevisionsDialogChunk): kept revisions, restore, diff, preview, and ELN sealing. -->
<script lang="ts">
  import { tick } from 'svelte';
  import { MediaQuery } from 'svelte/reactivity';

  import ArrowLeftIcon from '@lucide/svelte/icons/arrow-left';
  import RotateCcwIcon from '@lucide/svelte/icons/rotate-ccw';
  import SaveIcon from '@lucide/svelte/icons/save';
  import ShieldCheckIcon from '@lucide/svelte/icons/shield-check';
  import XIcon from '@lucide/svelte/icons/x';

  import Avatar from '$lib/components/avatar/Avatar.svelte';
  import ConfirmDialog from '$lib/components/confirm/ConfirmDialog.svelte';
  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import { KEPT_SAID } from '../body-notes.ts';
  import { bodyReferences } from '../body-references.ts';
  import type { VersionsReading } from '../body-versions.svelte.ts';
  import VersionCompare from '../VersionCompare.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { isSaveKey, shortcutKeys, shortcutLabel } from '$lib/keys.ts';
  import { closeOnBack } from '$lib/layout/back.svelte.ts';
  import { displayDateTime, relativeTime } from '$lib/logic/format.ts';
  import type { BoardStore } from '$lib/state/board.svelte.ts';
  import type { BodyVersion, BodyVersionCause } from '$lib/state/body-versions.ts';
  import type { WikiRevisions, WikiRevisionSeal } from '$lib/state/wiki-revisions-types.ts';
  import { Button } from '$lib/ui/button/index.js';
  import * as Dialog from '$lib/ui/dialog/index.js';

  import RevisionSealPanel from './RevisionSealPanel.svelte';
  import WikiLineDiff from './WikiLineDiff.svelte';

  type SealChangeInfo = { isNew: boolean; knownTotal?: number | undefined };

  interface Props {
    open: boolean;
    reading: VersionsReading | undefined;
    container: Pick<BoardStore, 'workspace' | 'canEdit'> & {
      writeJoined?: <T>(write: () => Promise<T>) => Promise<T>;
    };
    wikiId: string;
    pageId: string;
    loadRevisions?: (() => Promise<WikiRevisions>) | undefined;
    onSealChanged?: ((info: SealChangeInfo) => void) | undefined;
  }

  let {
    open = $bindable(),
    reading,
    container,
    wikiId,
    pageId,
    loadRevisions,
    onSealChanged,
  }: Props = $props();

  const words = {
    noBody: m.page_version_no_body,
    invalid: m.wiki_body_invalid,
    isCurrent: m.page_version_is_current,
    restoreDescription: m.page_version_restore_description,
  };
  const references = $derived(bodyReferences(container));
  const workspace = $derived(container.workspace);
  const revisionsLoader = $derived(loadRevisions ?? workspace.backend.wikiRevisions);
  const context = $derived({
    locale: workspace.locale,
    timeZone: workspace.regional.timeZone,
    hourCycle: workspace.regional.hourCycle,
  });
  const names = $derived(new Intl.ListFormat(workspace.locale, { type: 'conjunction' }));
  const chosen = $derived(reading?.chosen);
  const current = $derived(reading?.content?.isCurrent ?? chosen?.isCurrent ?? false);

  type Mode = 'diff' | 'preview' | 'seal';
  // A chosen version is read first, as on a card; the line diff and the seal are a tab away.
  let mode = $state<Mode>('preview');
  let asking = $state(false);
  let diffFrom = $state(0);
  let diffTo = $state(0);
  let sealsOverride = $state.raw<Record<number, WikiRevisionSeal>>({});
  let sealsTick = $state(0);

  class SealsLoader {
    seals = $state.raw<Record<number, WikiRevisionSeal>>({});
    status = $state<'loading' | 'ready' | 'failed'>('loading');
    #closed = false;

    constructor(wId: string, pId: string, loader: (() => Promise<WikiRevisions>) | undefined) {
      if (!loader) return;
      void loader()
        .then((api) => api.listSeals(wId, pId))
        .then(
          (list) => {
            if (this.#closed) return;
            this.seals = Object.fromEntries(list.map((s) => [s.version, s]));
            this.status = 'ready';
          },
          () => {
            if (!this.#closed) this.status = 'failed';
          },
        );
    }
    close(): void {
      this.#closed = true;
    }
  }

  const sealsLoad = $derived(
    open && sealsTick >= 0 ? new SealsLoader(wikiId, pageId, revisionsLoader) : undefined,
  );
  $effect(() => {
    const active = sealsLoad;
    return () => active?.close();
  });
  const sealsByVersion = $derived({ ...(sealsLoad?.seals ?? {}), ...sealsOverride });
  const chosenSeal = $derived(chosen ? sealsByVersion[chosen.version] : undefined);

  const resolveUser = (userId: string): string =>
    workspace.userName(userId) ?? m['centerPanel.unknown-user']();
  const whoWrote = (version: BodyVersion): string => names.format(version.editors.map(resolveUser));
  const whenKept = (version: BodyVersion): string => displayDateTime(version.keptAt, context);
  const formatTime = (ms: number): string => displayDateTime(ms, context);
  const CAUSES: Record<BodyVersionCause, () => string> = {
    auto: m.card_version_cause_auto,
    manual: m.card_version_cause_manual,
    restored: m.card_version_cause_restored,
    agent: m.card_version_cause_agent,
  };
  const causeOf = (version: BodyVersion): string =>
    version.cause === 'agent' && version.agentTokenName
      ? m.agent_badge({ name: version.agentTokenName })
      : CAUSES[version.cause]();

  const narrow = new MediaQuery('(max-width: 39.99rem)');
  closeOnBack(
    () => open,
    () => (open = false),
  );
  const readingOne = $derived(chosen !== undefined);
  closeOnBack(
    () => open && narrow.current && readingOne,
    () => reading?.leave(),
  );

  function keyInDialog(event: KeyboardEvent): void {
    if (!isSaveKey(event)) return;
    event.preventDefault();
    if (reading && container.canEdit && !event.repeat) void reading.keep();
  }

  function pickDiffPair(selected: BodyVersion): void {
    const list = reading?.versions ?? [];
    const idx = list.findIndex((v) => v.version === selected.version);
    [diffTo, diffFrom] = [
      selected.version,
      (idx >= 0 && list[idx + 1]?.version) || selected.version,
    ];
  }

  const dialogOf = (event: MouseEvent): Element | null =>
    (event.currentTarget as HTMLElement).closest('[data-testid="body-versions"]');

  async function read(event: MouseEvent, version: BodyVersion): Promise<void> {
    const row = event.currentTarget as HTMLElement;
    const dialog = dialogOf(event);
    pickDiffPair(version);
    void reading?.choose(version);
    await tick();
    if (row.offsetParent === null) {
      dialog?.querySelector<HTMLElement>('[data-testid="body-versions-back"]')?.focus();
    }
  }

  async function backToList(event: MouseEvent): Promise<void> {
    const dialog = dialogOf(event);
    const left = chosen?.version;
    reading?.leave();
    await tick();
    dialog?.querySelector<HTMLElement>(`[data-version="${String(left)}"]`)?.focus();
  }

  async function restore(): Promise<void> {
    if (await reading?.restore()) open = false;
  }
  function readSealsAgain(): void {
    sealsTick += 1;
  }
  function handleSealChanged(updated: WikiRevisionSeal): void {
    const isNew = sealsByVersion[updated.version] === undefined;
    const next = { ...sealsByVersion, [updated.version]: updated };
    sealsOverride = { ...sealsOverride, [updated.version]: updated };
    const knownTotal = sealsLoad?.status === 'ready' ? Object.keys(next).length : undefined;
    onSealChanged?.({ isNew, knownTotal });
  }
  const loadWikiRevisions = (): Promise<WikiRevisions> =>
    revisionsLoader ? revisionsLoader() : Promise.reject(new Error('revisions API unavailable'));
  const joinWrite = <T,>(write: () => Promise<T>): Promise<T> =>
    container.writeJoined ? container.writeJoined(write) : write();
  const pickMode = (next: Mode) => (): void => {
    mode = next;
  };
</script>

<Dialog.Root bind:open>
  <Dialog.Content
    class="flex h-[min(90dvh,44rem)] flex-col gap-0 p-0 [--doc-surface:var(--popover)] sm:max-w-3xl"
    showCloseButton={false}
    data-testid="body-versions"
    onkeydown={keyInDialog}
  >
    <Dialog.Header class="flex-row items-center gap-2 border-b p-4">
      {#if chosen}
        <IconButton
          label={m.card_versions_list()}
          class="sm:hidden"
          data-testid="body-versions-back"
          onclick={backToList}
        >
          <ArrowLeftIcon aria-hidden="true" />
        </IconButton>
      {/if}
      <div class="min-w-0 flex-1">
        <Dialog.Title>{m.card_versions_title()}</Dialog.Title>
        <Dialog.Description class={[chosen && 'max-sm:sr-only']}>
          {m.card_versions_description()}
        </Dialog.Description>
      </div>
      <Dialog.Close>
        {#snippet child({ props }: { props: Record<string, unknown> })}
          <IconButton {...props} label={m.ui_close()}>
            <XIcon aria-hidden="true" />
          </IconButton>
        {/snippet}
      </Dialog.Close>
    </Dialog.Header>

    {#if reading}
      <div class="flex min-h-0 flex-1">
        <div
          class={[
            'min-h-0 w-full overflow-y-auto overscroll-contain sm:w-72 sm:shrink-0 sm:border-e',
            chosen && 'max-sm:hidden',
          ]}
        >
          {#if container.canEdit}
            <div class="grid justify-items-start gap-1.5 border-b p-3">
              <Button
                variant="outline"
                size="sm"
                class="roomy:min-h-touch"
                aria-keyshortcuts={shortcutKeys('S')}
                data-testid="body-versions-keep"
                onclick={() => void reading.keep()}
              >
                <SaveIcon aria-hidden="true" />
                {m.card_version_keep_now()}
                <kbd class="font-sans text-xs text-muted-foreground">{shortcutLabel('S')}</kbd>
              </Button>
              <p
                class="text-xs text-muted-foreground"
                role="status"
                data-testid="body-versions-kept"
              >
                {reading.kept ? KEPT_SAID[reading.kept]() : ''}
              </p>
            </div>
          {/if}
          {#if sealsLoad?.status === 'failed'}
            <div class="grid justify-items-start gap-1.5 border-b p-3">
              <p class="text-xs text-destructive" role="alert" data-testid="wiki-seals-failed">
                {m.wiki_rev_seals_failed()}
              </p>
              <Button variant="outline" class="roomy:min-h-touch" onclick={readSealsAgain}>
                {m.app_retry()}
              </Button>
            </div>
          {/if}
          {#if reading.status === 'loading'}
            <p class="p-4 text-muted-foreground" role="status">{m.app_loading()}</p>
          {:else if reading.status === 'failed'}
            <div class="grid justify-items-start gap-2 p-4">
              <p role="alert">{m.card_versions_failed()}</p>
              <Button variant="outline" class="roomy:min-h-touch" onclick={() => reading.read()}>
                {m.app_retry()}
              </Button>
            </div>
          {:else if reading.versions.length === 0}
            <p class="p-4 text-muted-foreground" data-testid="body-versions-empty">
              {m.card_versions_empty()}
            </p>
          {:else}
            <ol class="grid p-1.5" data-testid="body-versions-list">
              {#each reading.versions as version (version.version)}
                {@const when = whenKept(version)}
                {@const seal = sealsByVersion[version.version]}
                <li>
                  <button
                    type="button"
                    class="grid w-full gap-1 rounded-md px-2.5 py-2 text-start outline-none hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring aria-[current=true]:bg-muted roomy:min-h-touch"
                    aria-current={chosen?.version === version.version}
                    disabled={reading.restoring}
                    data-version={version.version}
                    onclick={(event) => read(event, version)}
                  >
                    <span class="flex flex-wrap items-center gap-1.5">
                      <time class="font-medium" datetime={new Date(version.keptAt).toISOString()}>
                        {relativeTime(version.keptAt, workspace.locale)}
                      </time>
                      {#if version.isCurrent}
                        <span
                          class="rounded-sm bg-primary/10 px-1.5 py-0.5 text-xs font-medium text-primary"
                          data-testid="body-version-current"
                        >
                          {m.card_version_current()}
                        </span>
                      {/if}
                      {#if seal}
                        <span
                          class="inline-flex items-center gap-0.5 rounded-sm bg-accent px-1.5 py-0.5 text-xs font-medium text-accent-foreground"
                          data-testid="wiki-version-sealed-badge"
                        >
                          <ShieldCheckIcon class="size-3" aria-hidden="true" />
                          {m.wiki_rev_badge_sealed()}
                        </span>
                        {#if seal.signOffs.length > 0}
                          <span
                            class="rounded-sm bg-primary/10 px-1.5 py-0.5 text-xs font-medium text-primary"
                            data-testid="wiki-version-signed-badge"
                          >
                            {m.wiki_rev_badge_signed({ count: seal.signOffs.length })}
                          </span>
                        {/if}
                      {/if}
                    </span>
                    <span class="text-xs text-muted-foreground">
                      v{version.version} · {when} ·
                      <span data-testid="body-version-cause">{causeOf(version)}</span>
                    </span>
                    {#if version.editors.length > 0}
                      <span class="flex min-w-0 items-center gap-1.5 text-xs text-muted-foreground">
                        <span class="flex shrink-0">
                          {#each version.editors.slice(0, 3) as userId, index (userId)}
                            <Avatar
                              name={resolveUser(userId)}
                              colorKey={userId}
                              locale={workspace.locale}
                              decorative
                              class={['size-5 ring-2 ring-popover', index > 0 && '-ms-1']}
                            />
                          {/each}
                        </span>
                        <span class="truncate" data-testid="body-version-editors">
                          {whoWrote(version)}
                        </span>
                      </span>
                    {/if}
                  </button>
                </li>
              {/each}
            </ol>
          {/if}
        </div>

        <section
          class={['min-h-0 min-w-0 flex-1 flex-col', chosen ? 'flex' : 'hidden sm:flex']}
          aria-label={chosen ? m.card_version_read({ when: whenKept(chosen) }) : undefined}
          data-testid="body-version"
        >
          {#if !chosen}
            <p class="m-auto max-w-xs p-6 text-center text-muted-foreground">
              {reading.versions.length > 0 ? m.card_versions_pick() : ''}
            </p>
          {:else}
            <div class="flex flex-wrap items-center justify-between gap-2 border-b px-4 py-2">
              <p class="text-xs text-muted-foreground">
                <span class="font-medium text-foreground">v{chosen.version}</span> · {whenKept(
                  chosen,
                )} · {causeOf(chosen)}
              </p>
              <div class="flex items-center gap-1" role="tablist">
                <Button
                  variant={mode === 'diff' ? 'default' : 'ghost'}
                  size="sm"
                  role="tab"
                  aria-selected={mode === 'diff'}
                  data-testid="wiki-rev-tab-diff"
                  onclick={pickMode('diff')}
                >
                  {m.wiki_rev_tab_diff()}
                </Button>
                <Button
                  variant={mode === 'preview' ? 'default' : 'ghost'}
                  size="sm"
                  role="tab"
                  aria-selected={mode === 'preview'}
                  data-testid="wiki-rev-tab-preview"
                  onclick={pickMode('preview')}
                >
                  {m.wiki_rev_tab_preview()}
                </Button>
                <Button
                  variant={mode === 'seal' ? 'default' : 'ghost'}
                  size="sm"
                  role="tab"
                  aria-selected={mode === 'seal'}
                  data-testid="wiki-rev-tab-seal"
                  onclick={pickMode('seal')}
                >
                  <ShieldCheckIcon class="size-3.5" aria-hidden="true" />
                  {m.wiki_rev_tab_seal()}
                </Button>
              </div>
            </div>

            {#if mode === 'diff' && revisionsLoader}
              <WikiLineDiff
                {wikiId}
                {pageId}
                versions={reading.versions}
                bind:fromVersion={diffFrom}
                bind:toVersion={diffTo}
                loadClient={loadWikiRevisions}
                {whenKept}
              />
            {:else if mode === 'seal' && revisionsLoader}
              <RevisionSealPanel
                {wikiId}
                {pageId}
                version={chosen.version}
                seal={chosenSeal}
                canEdit={container.canEdit}
                currentUserId={workspace.me?.id}
                {resolveUser}
                {formatTime}
                loadClient={loadWikiRevisions}
                writeJoined={joinWrite}
                onSealChanged={handleSealChanged}
              />
            {:else if reading.contentStatus === 'ready'}
              <VersionCompare
                {reading}
                {whenKept}
                {causeOf}
                {whoWrote}
                {resolveUser}
                {references}
                {words}
              />
            {:else}
              <div class="min-h-0 flex-1 overflow-y-auto overscroll-contain px-4 py-3">
                {#if reading.contentStatus === 'loading'}
                  <p class="text-muted-foreground" role="status">{m.app_loading()}</p>
                {:else if reading.contentStatus === 'gone'}
                  <p role="alert">{m.card_version_gone()}</p>
                {:else}
                  <p role="alert">{m.card_version_read_failed()}</p>
                {/if}
              </div>
            {/if}

            {#if container.canEdit && reading.contentStatus === 'ready'}
              <div class="flex flex-wrap items-center justify-end gap-x-3 gap-y-2 border-t p-3">
                {#if current}
                  <p class="text-sm text-muted-foreground" data-testid="body-version-is-current">
                    {words.isCurrent()}
                  </p>
                {:else}
                  <Button
                    class="roomy:min-h-touch"
                    disabled={reading.restoring}
                    data-testid="body-version-restore"
                    onclick={() => {
                      asking = true;
                    }}
                  >
                    <RotateCcwIcon aria-hidden="true" />
                    {m.card_version_restore()}
                  </Button>
                {/if}
              </div>
            {/if}
          {/if}
        </section>
      </div>
    {/if}
  </Dialog.Content>
</Dialog.Root>

<ConfirmDialog
  bind:open={asking}
  title={m.card_version_restore_title()}
  description={chosen ? words.restoreDescription({ when: whenKept(chosen) }) : undefined}
  confirmLabel={m.card_version_restore_confirm()}
  onConfirm={() => void restore()}
/>
