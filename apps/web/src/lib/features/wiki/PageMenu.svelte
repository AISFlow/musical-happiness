<!--
  The menu at the head of a page: what can be done with the page shown. Its
  link to copy (`href`, which a body pastes as a reference to it), its body
  to copy or save as Markdown (not through a public link), its versions,
  which whoever reads the wiki reads (`onVersions`), and, for a member with a
  paper library, what it cites (`[@key]`) as `.bib` or for Overleaf. In a
  page's head, where `PageView` offers it, the page as slides.
-->
<script lang="ts">
  import EllipsisIcon from '@lucide/svelte/icons/ellipsis';
  import FileArchiveIcon from '@lucide/svelte/icons/file-archive';
  import FileDownIcon from '@lucide/svelte/icons/file-down';
  import HistoryIcon from '@lucide/svelte/icons/history';
  import LinkIcon from '@lucide/svelte/icons/link';
  import PresentationIcon from '@lucide/svelte/icons/presentation';

  import { copyCardLink } from '$lib/components/card-number/card-link.ts';
  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import ActionMenu from '$lib/components/menu/ActionMenu.svelte';
  import type { MenuAction } from '$lib/components/menu/actions.ts';
  import { markdownActions } from '$lib/components/markdown/markdown-actions.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { WikiPage } from '$lib/state/wiki-types.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';
  import { markdownReader } from '$lib/state/markdown-types.ts';
  import { saveBlob } from '$lib/save.ts';

  import { pageSlides } from './dialog-chunks.ts';

  interface Props {
    workspace: Workspace;
    page: WikiPage;
    /** The address of the page, from the root of the site. */
    href: string;
    /** Opens the versions kept of the page's body. */
    onVersions: () => void;
  }

  let { workspace, page, href, onVersions }: Props = $props();

  const slides = pageSlides();

  /** What was copied, said for a while. */
  let copied = $state<'link' | 'markdown' | undefined>();

  function say(what: 'link' | 'markdown'): void {
    copied = what;
    setTimeout(() => {
      if (copied === what) copied = undefined;
    }, 2000);
  }

  const title = $derived(page.title || m.wiki_page_untitled());

  async function copyLink(): Promise<void> {
    try {
      await copyCardLink(new URL(href, location.href).href, { title });
    } catch {
      // No clipboard here (a page that is not served securely): nothing was copied, so nothing is said.
      return;
    }
    say('link');
  }

  /** Saves what the page cites: a `.bib`, or the ZIP for Overleaf. */
  async function exportCited(kind: 'bibtex' | 'overleaf'): Promise<void> {
    const load = workspace.backend.library;
    const workspaceId = workspace.info?.id;
    if (!load || !workspaceId) return;
    try {
      const api = await load();
      const file =
        kind === 'overleaf'
          ? await api.exportOverleaf(workspaceId, page.wikiId, page.id)
          : await api.exportCited(workspaceId, page.wikiId, page.id, 'bibtex');
      saveBlob(file.bytes, file.name);
    } catch (error: unknown) {
      workspace.report('load', error);
    }
  }

  const citing = $derived<MenuAction[]>(
    workspace.backend.library && workspace.info?.role !== 'guest'
      ? [
          {
            id: 'export-overleaf',
            label: m.wiki_page_export_overleaf(),
            icon: FileArchiveIcon,
            run: () => void exportCited('overleaf'),
          },
          {
            id: 'export-cited',
            label: m.wiki_page_export_cited(),
            icon: FileDownIcon,
            run: () => void exportCited('bibtex'),
          },
        ]
      : [],
  );

  const actions = $derived<MenuAction[]>([
    ...(slides?.offered
      ? [
          {
            id: 'present',
            label: m.wiki_slides_present(),
            icon: PresentationIcon,
            afterClose: () => {
              slides.present();
            },
          },
        ]
      : []),
    {
      id: 'copy-link',
      label: m['CardActionsMenu.copyLink'](),
      icon: LinkIcon,
      run: () => void copyLink(),
    },
    ...markdownActions({
      read: markdownReader(workspace.backend.markdown, {
        kind: 'page',
        wikiId: page.wikiId,
        pageId: page.id,
      }),
      title: page.title,
      onCopied: () => {
        say('markdown');
      },
      onRefused: (error) => {
        workspace.report('load', error);
      },
    }),
    ...citing,
    { id: 'versions', label: m.card_versions(), icon: HistoryIcon, run: onVersions },
  ]);
</script>

<span class="text-xs text-muted-foreground" role="status" data-testid="page-link-copied">
  {copied === 'link'
    ? m['CardActionsMenu.copiedLink']()
    : copied === 'markdown'
      ? m.markdown_copied()
      : ''}
</span>

<ActionMenu title={m.wiki_page_more({ title })} subtitle={title} align="end" {actions}>
  {#snippet trigger(props: Record<string, unknown>)}
    <IconButton {...props} label={m.wiki_page_more({ title })} data-testid="page-menu">
      <EllipsisIcon aria-hidden="true" />
    </IconButton>
  {/snippet}
</ActionMenu>
