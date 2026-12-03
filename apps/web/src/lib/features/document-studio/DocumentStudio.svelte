<!--
  The document studio: files of a board, wiki, course or diary edited over the
  whole window, out of any dialog. A Word or Hangul document on a page of A4
  (StudioPackageCanvas.svelte), a text file as text beside how it reads
  (StudioTextEditor.svelte); saved as the file's new version.

  The documents open are tabs (StudioTabBar.svelte), each its own address;
  the one the address names is shown, and the others keep what was edited in
  them while the studio is open. What is edited is kept as a draft on this
  browser as it is edited (studio-drafts.ts), and offered back when the file
  is opened again. The panel beside the document (StudioInspectorDrawer.svelte)
  holds its outline and its versions; on a narrow screen it is over the
  document, and Back closes it.

  The keys (studio-keys.ts): Ctrl+S (⌘S) saves; Alt+1–9 (⌃1–9 on a Mac) go
  to a tab, Alt+W (⌃W) closes the one shown, the browser keeping Ctrl+W (⌘W);
  Escape takes the panel away on a narrow screen. Leaving the page with
  changes not saved asks first; leaving the studio inside the app keeps them
  as drafts, or asks first where none is kept of them.

  Back (the browser's, a phone's) takes away what is over the studio, one
  thing at a time and the top one first: a question, the picker, the panel
  over the document on a narrow screen. With nothing over it, it asks before
  changes no draft is kept of would be lost.

  Printed, only the document is: the shell round it and the studio's own
  header, tabs, banners and panel are not.
-->
<script lang="ts">
  import DownloadIcon from '@lucide/svelte/icons/download';
  import { tick, untrack } from 'svelte';
  import { SvelteMap } from 'svelte/reactivity';

  import './studio-print.css';

  import ConfirmDialog from '$lib/components/confirm/ConfirmDialog.svelte';
  import { isMarkdownName } from '$lib/file-viewer/studio.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { isComposing } from '$lib/keys.ts';
  import { closeOnBack } from '$lib/layout/back.svelte.ts';
  import { coverPane, coverShell } from '$lib/layout/over-pane.svelte.ts';
  import { page } from '$lib/layout/room.svelte.ts';
  import type { Regional } from '$lib/logic/regional.ts';
  import type { ListedFile } from '$lib/state/file-versions.ts';
  import { saveBlob } from '$lib/save.ts';
  import { isOwnSpace, type Workspace } from '$lib/state/index.ts';
  import { Button } from '$lib/ui/button/index.js';

  import { StudioDocument } from './studio-document.svelte.ts';
  import { keeps } from './studio-drafts.ts';
  import { studioKey } from './studio-keys.ts';
  import type { Heading } from './studio-outline.ts';
  import {
    keepTabs,
    readTabs,
    sameTab,
    withoutTab,
    withTab,
    type StudioTab,
  } from './studio-tabs.ts';
  import StudioBanners from './StudioBanners.svelte';
  import StudioHeader from './StudioHeader.svelte';
  import { stepZoom, type InspectorTab, type PageWidth, type TextMode } from './studio-view.ts';
  import StudioInspectorDrawer from './StudioInspectorDrawer.svelte';
  import StudioOpenPicker from './StudioOpenPicker.svelte';
  import StudioPackageCanvas from './StudioPackageCanvas.svelte';
  import StudioTabBar from './StudioTabBar.svelte';
  import StudioTextEditor from './StudioTextEditor.svelte';

  interface Props {
    workspace: Workspace;
    containerId: string;
    fileId: string;
    regional?: Regional | undefined;
    /** The address of a tab's document, and going there in place of the one shown. */
    hrefOf: (tab: StudioTab) => string;
    onOpenTab: (tab: StudioTab) => void;
    /** Where the shown file's container is: its address, and going back there. */
    backHref: string | undefined;
    onBack: () => void;
    containerHref: (containerId: string) => string | undefined;
  }

  let {
    workspace,
    containerId,
    fileId,
    regional,
    hrefOf,
    onOpenTab,
    backHref,
    onBack,
    containerHref,
  }: Props = $props();

  const keyOf = (tab: StudioTab): string => `${tab.containerId}/${tab.fileId}`;
  const containerOf = (id: string) => workspace.containers.find((container) => container.id === id);
  const keepsOf = (id: string): boolean => keeps(containerOf(id), isOwnSpace(workspace.info));

  const active = $derived<StudioTab>({ containerId, fileId });
  const place = $derived(
    workspace.me?.id && workspace.info
      ? { userId: workspace.me.id, workspaceId: workspace.info.id }
      : undefined,
  );
  let tabs = $state<StudioTab[]>(untrack(() => (place ? readTabs(place) : [])));
  const docs = new SvelteMap<string, StudioDocument>();
  /**
   * Whether a document's changes have no draft kept: none is (a diary), writing one failed, or
   * the draft offered back is not answered yet (it is kept as it was until then).
   */
  const draftless = (each: StudioDocument): boolean =>
    !keepsOf(each.file.containerId) || each.unkept || each.offer !== undefined;
  /** A tab whose changes would be lost if it went past the limit. */
  const pinned = (tab: StudioTab): boolean => {
    const each = docs.get(keyOf(tab));
    return !!each && (each.dirty || each.saving.name === 'saving') && draftless(each);
  };
  /** The tab shown, closed: not among the tabs while the address still names it, on its way out. */
  let gone = $state.raw<StudioTab>();
  const shown = $derived(gone && sameTab(gone, active) ? tabs : withTab(tabs, active, pinned));
  /** The names of tabs not opened yet, read from the server. */
  const names = new SvelteMap<string, string>();
  const doc = $derived(docs.get(keyOf(active)));

  const compact = $derived(page.stage === 'compact');
  let inspectorOpen = $state(untrack(() => page.stage === 'expanded'));
  /** The panel is there only over a document read: one that failed shows its "Try again" instead. */
  const panelShown = $derived(inspectorOpen && doc?.status.name === 'ready');
  let inspectorTab = $state<InspectorTab>('outline');
  let width = $state<PageWidth>('a4');
  let zoom = $state(100);
  let mode = $state<TextMode>(untrack(() => (page.stage === 'compact' ? 'edit' : 'split')));
  let picking = $state(false);
  /** A tab with changes not saved, asked about before it closes (the question is open while set). */
  let closing = $state<StudioTab>();
  /** The tab last asked about: the dialog clears `closing` as it closes, before it confirms. */
  let asked = $state.raw<StudioTab>();
  /** Going back, asked about where changes not saved have no draft kept (a diary, the own space). */
  let leaving = $state(false);
  /** Leaving was confirmed: Back asks no more. */
  let departing = $state(false);
  /** The document asked about before its newest version is opened over changes no draft is kept of. */
  let reloading = $state.raw<StudioDocument>();
  /** Changes not saved that are lost if the studio goes: no draft is kept of them. */
  const unkept = $derived([...docs.values()].some((each) => each.dirty && draftless(each)));
  /** What Back takes away before anything else: a question, the picker, the panel over the document. */
  const over = $derived(
    reloading !== undefined ||
      leaving ||
      closing !== undefined ||
      picking ||
      (compact && panelShown),
  );
  /** Counts the steps Back took here: the studio's entry is put back after each, while it is held. */
  let backTaken = $state(0);
  /**
   * While Back is the studio's to take (something is over it, or it would lose changes), what its
   * entry is for: a new one after each step Back took, and on going to another tab (the router
   * puts the tab's address in the entry's place).
   */
  const held = $derived(
    !departing && (over || unkept) ? `${backTaken}:${keyOf(active)}` : undefined,
  );

  // The studio is over the whole window: the shell round the pane takes no focus meanwhile.
  coverPane(() => true);
  coverShell(() => true);
  // One entry in the history for all of it (FileEditor.svelte's way), so that one Back takes one
  // thing away, the top first, and never opens a question over another. Put back after each step
  // it took, and on going to another tab (the router puts the tab's address in its place).
  closeOnBack(
    () => held !== undefined,
    () => {
      backTaken += 1;
      if (reloading) reloading = undefined;
      else if (leaving) leaving = false;
      else if (closing) closing = undefined;
      else if (picking) picking = false;
      else if (compact && panelShown) inspectorOpen = false;
      else if (unkept) leaving = true;
    },
  );

  // The document the address names is opened once, and kept while its tab is.
  $effect.pre(() => {
    const tab = active;
    untrack(() => {
      if (docs.has(keyOf(tab))) return;
      const opened = new StudioDocument(workspace, tab, keepsOf(tab.containerId));
      docs.set(keyOf(tab), opened);
      void opened.open();
    });
  });

  // The tabs kept for the browser tab: none of a diary or of the own space.
  $effect(() => {
    if (place)
      keepTabs(
        place,
        shown.filter((tab) => keepsOf(tab.containerId)),
      );
  });

  // The names of tabs whose documents are not open yet.
  $effect(() => {
    for (const tab of shown) {
      const key = keyOf(tab);
      if (untrack(() => docs.has(key) || names.has(key))) continue;
      untrack(() => names.set(key, ''));
      workspace.backend
        .fileDetails(tab.containerId, tab.fileId)
        .then((details) => names.set(key, details.name))
        .catch(() => undefined);
    }
  });

  // A tab let go past the limit lets its document go too, keeping what waits as a draft.
  $effect(() => {
    const open = shown.map(keyOf);
    untrack(() => {
      for (const [key, each] of docs) {
        if (open.includes(key)) continue;
        each.close();
        docs.delete(key);
      }
      for (const key of names.keys()) if (!open.includes(key)) names.delete(key);
    });
  });

  // Every document keeps what waits to be kept as the studio goes.
  $effect(() => () => {
    for (const each of docs.values()) each.close();
  });

  const nameOf = (tab: StudioTab): string =>
    docs.get(keyOf(tab))?.name || names.get(keyOf(tab)) || tab.fileId;
  const dirtyOf = (tab: StudioTab): boolean => docs.get(keyOf(tab))?.dirty ?? false;

  function pick(tab: StudioTab): void {
    if (!sameTab(tab, active)) onOpenTab(tab);
  }

  function close(tab: StudioTab, confirmed = false): void {
    const closed = docs.get(keyOf(tab));
    if (!confirmed && (closed?.dirty || closed?.saving.name === 'saving')) {
      closing = tab;
      asked = tab;
      return;
    }
    closed?.close();
    docs.delete(keyOf(tab));
    const { tabs: rest, next } = withoutTab(shown, tab);
    tabs = rest;
    // Kept at once: closing the last tab, the studio goes before its effects would run again.
    if (place)
      keepTabs(
        place,
        rest.filter((each) => keepsOf(each.containerId)),
      );
    if (!sameTab(tab, active)) return;
    gone = tab;
    if (next) onOpenTab(next);
    else onBack();
  }

  /** Back to the file's container; asked first where changes not saved would be lost. */
  function leave(): void {
    if (unkept) leaving = true;
    else onBack();
  }

  /** Opens the newest version of the document shown; asked first where the changes would be lost. */
  function reload(): void {
    if (!doc) return;
    if (doc.dirty && draftless(doc)) reloading = doc;
    else void doc.reload();
  }

  /** The newest version of a document not opened here (a Hangul one, switched off), downloaded. */
  async function download(each: StudioDocument): Promise<void> {
    const current = each.list?.current;
    const blob = current && (await each.source?.bytes(current.version).catch(() => undefined));
    if (blob) saveBlob(blob, each.name);
  }

  function onkeydown(event: KeyboardEvent): void {
    // A dialog over the studio has the keys.
    if (event.defaultPrevented || picking || closing || leaving || reloading) return;
    if (event.key === 'Escape' && compact && inspectorOpen && !isComposing(event)) {
      event.preventDefault();
      inspectorOpen = false;
      return;
    }
    const key = studioKey(event);
    if (!key) return;
    const tab = key.kind === 'tab' ? shown[key.index] : undefined;
    if (key.kind === 'tab' && !tab) return;
    event.preventDefault();
    if (key.kind === 'save') void doc?.save();
    else if (tab) pick(tab);
    else close(active);
  }

  /** The page goes with changes not saved, or a save under way: the browser asks first. */
  function onbeforeunload(event: BeforeUnloadEvent): void {
    if ([...docs.values()].some((each) => each.dirty || each.saving.name === 'saving'))
      event.preventDefault();
  }

  function onpagehide(): void {
    for (const each of docs.values()) each.flush();
  }

  /** Takes the focus to a heading of the outline in the document. */
  async function jump(heading: Heading): Promise<void> {
    if (compact && inspectorOpen) {
      // The sheet goes first: the document under it is inert until it has.
      inspectorOpen = false;
      await tick();
    }
    if (doc?.kind === 'text') {
      const field = document.querySelector<HTMLTextAreaElement>(
        '[data-testid="studio-text-field"]',
      );
      field?.focus();
      field?.setSelectionRange(heading.at, heading.at);
      return;
    }
    const target = document.getElementById(`studio-block-${heading.at}`);
    target?.scrollIntoView({ block: 'center' });
    target?.focus({ preventScroll: true });
  }

  const containerTitle = $derived(containerOf(containerId)?.title);
  /** Whether the tab asked about would lose its changes, closed: none is kept of them. */
  const closingLost = $derived.by(() => {
    const each = docs.get(keyOf(closing ?? asked ?? active));
    return each ? draftless(each) : !keepsOf((closing ?? asked ?? active).containerId);
  });
  const FAILED = {
    missing: m.documentStudio_failed_missing,
    unreadable: m.documentStudio_failed_unreadable,
    unsupported: m.documentStudio_failed_unsupported,
    encoding: m.documentStudio_failed_encoding,
    'too-large': m.documentStudio_failed_too_large,
    'hangul-off': m.viewer_hangul_off,
  } as const;
</script>

<svelte:window {onkeydown} {onbeforeunload} {onpagehide} />

{#snippet tabBar()}
  <StudioTabBar
    tabs={shown}
    {active}
    {nameOf}
    {dirtyOf}
    {hrefOf}
    onPick={pick}
    onClose={(tab: StudioTab) => {
      close(tab);
    }}
    onOpenPicker={() => {
      picking = true;
    }}
  />
{/snippet}

<div
  class="document-studio fixed inset-0 z-40 flex flex-col bg-background pt-(--safe-top) pr-(--safe-right) pb-(--safe-bottom) pl-(--safe-left)"
  data-testid="document-studio"
  data-status={doc?.status.name ?? 'loading'}
  data-kind={doc?.kind}
>
  <StudioHeader
    {doc}
    {backHref}
    onBack={leave}
    {inspectorOpen}
    onInspector={() => {
      inspectorOpen = !inspectorOpen;
    }}
    tabs={tabBar}
    {width}
    {zoom}
    {mode}
    onWidth={(next: PageWidth) => {
      width = next;
    }}
    onZoom={(step: -1 | 1) => {
      zoom = stepZoom(zoom, step);
    }}
    onMode={(next: TextMode) => {
      mode = next;
    }}
  />
  {#if doc}
    <StudioBanners {doc} keepsDrafts={keepsOf(containerId)} onReload={reload} />
  {/if}

  <div class="relative flex min-h-0 flex-1">
    <main
      class="studio-scroll min-w-0 flex-1 overflow-auto overscroll-contain bg-muted p-3 sm:p-4"
      inert={compact && panelShown}
      aria-label={doc?.name}
    >
      {#if !doc || doc.status.name === 'loading'}
        <p class="grid h-full place-items-center text-muted-foreground" role="status">
          {m.documentStudio_loading()}
        </p>
      {:else if doc.status.name === 'failed'}
        <div
          class="grid h-full place-items-center p-6 text-center"
          role="alert"
          data-testid="studio-failed"
        >
          <div class="grid justify-items-center gap-3">
            <p class="font-medium">{FAILED[doc.status.reason]()}</p>
            {#if doc.status.reason === 'hangul-off'}
              <!-- As the viewer says it (ViewerNotice.svelte): offered as a download only. -->
              <p class="text-muted-foreground">{m.viewer_download_instead()}</p>
              <Button
                variant="outline"
                class="roomy:min-h-touch"
                data-testid="studio-download"
                onclick={() => {
                  void download(doc);
                }}
              >
                <DownloadIcon data-icon="inline-start" aria-hidden="true" />
                {m.viewer_download()}
              </Button>
            {:else}
              <Button
                variant="outline"
                class="roomy:min-h-touch"
                onclick={() => {
                  void doc.reload();
                }}
              >
                {m.documentStudio_retry()}
              </Button>
            {/if}
          </div>
        </div>
      {:else if doc.kind === 'text'}
        <StudioTextEditor
          name={doc.name}
          text={doc.older ? doc.older.text : doc.text}
          markdown={isMarkdownName(doc.name)}
          {mode}
          readOnly={!doc.canWrite || doc.older !== undefined}
          onText={(text: string) => {
            doc.setText(text);
          }}
        />
      {:else}
        {@const read = doc.older?.document ?? doc.document}
        <StudioPackageCanvas
          blocks={read?.blocks ?? []}
          textOf={(index: number) =>
            doc.older ? (read?.blocks[index]?.text ?? '') : doc.blockText(index)}
          readOnly={!doc.canWrite || doc.older !== undefined}
          {width}
          {zoom}
          onText={(index: number, text: string) => {
            doc.setBlock(index, text);
          }}
        />
      {/if}
    </main>
    {#if panelShown && doc}
      <aside
        class={[
          'studio-chrome',
          compact ? 'absolute inset-0 z-10 flex' : 'flex w-80 shrink-0 border-s',
        ]}
        aria-label={m.documentStudio_inspector()}
      >
        <StudioInspectorDrawer
          {doc}
          tab={inspectorTab}
          {regional}
          {containerTitle}
          containerHref={containerHref(containerId)}
          onContainer={leave}
          onTab={(tab: InspectorTab) => {
            inspectorTab = tab;
          }}
          onJump={(heading: Heading) => {
            void jump(heading);
          }}
          onClose={() => {
            inspectorOpen = false;
          }}
        />
      </aside>
    {/if}
  </div>
</div>

<StudioOpenPicker
  bind:open={picking}
  containerTitle={containerTitle ?? ''}
  readFiles={() => workspace.backend.fileVersions?.listFiles(containerId) ?? Promise.resolve([])}
  onPick={(file: ListedFile) => {
    const tab = { containerId, fileId: file.fileId };
    tabs = withTab(shown, tab, pinned);
    pick(tab);
  }}
/>

<ConfirmDialog
  bind:open={
    () => closing !== undefined,
    (open) => {
      if (!open) closing = undefined;
    }
  }
  title={m.documentStudio_close_title({ name: nameOf(closing ?? asked ?? active) })}
  description={closingLost ? m.documentStudio_close_lost() : m.documentStudio_close_kept()}
  confirmLabel={m.documentStudio_close_confirm()}
  destructive
  onConfirm={() => {
    const tab = asked;
    asked = undefined;
    if (tab) close(tab, true);
  }}
/>

<ConfirmDialog
  bind:open={leaving}
  title={m.documentStudio_leave_title()}
  description={m.documentStudio_close_lost()}
  confirmLabel={m.documentStudio_leave_confirm()}
  destructive
  onConfirm={() => {
    leaving = false;
    departing = true;
    onBack();
  }}
/>

<ConfirmDialog
  bind:open={
    () => reloading !== undefined,
    (open) => {
      if (!open) reloading = undefined;
    }
  }
  title={m.documentStudio_reload_title()}
  description={m.documentStudio_reload_lost()}
  confirmLabel={m.documentStudio_reload_confirm()}
  destructive
  onConfirm={() => {
    const asked = reloading;
    reloading = undefined;
    void asked?.reload();
  }}
/>
