<!--
  The site section inside `ShareDialog.svelte`, for a board or a wiki of a shared space:
  publishing it at `/s/<address>`, its address with the link it makes, the title and the
  description readers and link previews see, and what readers may do: search it, copy
  it as a template, and let search engines index it (off unless turned on). Nothing is
  kept until Save. A site that has an address can also be taken down for good: asked
  first, in place, it goes offline, its settings are forgotten, and its address is free
  for another site to take.
-->
<script lang="ts">
  import { tick, untrack } from 'svelte';

  import ExternalLinkIcon from '@lucide/svelte/icons/external-link';

  import { readBasePath } from '$lib/chunk-reload.svelte.ts';
  import { focusAdrift, focusRevealed } from '$lib/focus.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { buildUrl } from '$lib/logic/urls.ts';
  import type { Container } from '$lib/logic/wire.ts';
  import { isBackendError } from '$lib/state/backend.ts';
  import {
    NO_SITE,
    SITE_DESCRIPTION_MAX,
    SITE_TITLE_MAX,
    SLUG_MAX,
    siteText,
    slugFrom,
    slugProblem,
    type PublicSite,
    type SlugProblem,
  } from '$lib/state/public-site.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';
  import { Input } from '$lib/ui/input/index.js';
  import { Switch } from '$lib/ui/switch/index.js';
  import { Textarea } from '$lib/ui/textarea/index.js';

  interface Props {
    workspace: Workspace;
    container: Container;
    /** Incremented by the dialog each time it opens to read the site again. */
    openVersion: number;
  }

  let { workspace, container, openVersion }: Props = $props();

  const uid = $props.id();
  const base = readBasePath(document);

  /** The settings as the server keeps them; undefined while they are read. */
  let kept = $state.raw<PublicSite | undefined>(undefined);
  /** The settings as the section first showed them, to tell whether any changed. */
  let shown = $state.raw<PublicSite>(NO_SITE);
  let draft = $state<PublicSite>({ ...NO_SITE });
  let saving = $state(false);
  let saved = $state(false);
  /** Why the server refused the address, or the server or the organization refused it all. */
  let refused = $state<SlugProblem | 'taken' | 'serverOff' | 'orgOff' | undefined>(undefined);
  /** The title or the description the server refused (too long, or what it holds). */
  let refusedText = $state<'siteTitle' | 'siteDescription' | undefined>(undefined);
  /** Taking the site down: asked, being done, done, or what refused it. */
  let removal = $state<'asking' | 'removing' | 'removed' | 'refused' | 'forbidden' | undefined>(
    undefined,
  );
  let readings = 0;
  /** In-flight Save or Takedown promise, kept outside `readings` so dialog reopens serialize behind it. */
  let writing: Promise<void> | undefined;
  let enabledSwitch = $state<HTMLElement | null>(null);
  let removeAskButton = $state<HTMLElement | null>(null);
  let removeCancelButton = $state<HTMLElement | null>(null);

  function serializeWrite<T>(task: () => Promise<T>): Promise<T> {
    const previous = writing ?? Promise.resolve();
    const result = previous.then(task);
    const settled = result.then(
      () => undefined,
      () => undefined,
    );
    writing = settled;
    void settled.then(() => {
      if (writing === settled) writing = undefined;
    });
    return result;
  }

  const takingDown = $derived(removal === 'asking' || removal === 'removing');
  const busy = $derived(saving || takingDown);
  const locked = $derived(!kept || busy);
  const problem = $derived(slugProblem(draft.slug));
  const changed = $derived(kept !== undefined && JSON.stringify(shown) !== JSON.stringify(draft));
  const address = $derived(new URL(buildUrl(`/s/${draft.slug}`, base), location.origin).href);
  const slugError = $derived.by(() => {
    const why = refused === 'taken' ? 'taken' : draft.enabled || draft.slug ? problem : undefined;
    if (why === 'required') return m.share_site_slug_required();
    if (why === 'format') return m.share_site_slug_format();
    if (why === 'reserved') return m.share_site_slug_reserved();
    return why === 'taken' ? m.share_site_slug_taken() : undefined;
  });

  async function read(id: string): Promise<void> {
    const reading = ++readings;
    kept = undefined;
    refused = undefined;
    refusedText = undefined;
    saving = false;
    saved = false;
    removal = undefined;
    try {
      while (writing) {
        const pending = writing;
        await pending;
        if (reading !== readings) return;
        if (writing === pending) break;
      }
      const site = await workspace.backend.publicSite(id);
      if (reading !== readings) return;
      kept = site;
      // A site that lost its address in the trash is given none: the one of its title is
      // most likely the address another site took.
      const lost = Boolean(site.updatedAt) && !site.slug;
      shown = { ...site, slug: site.slug || (lost ? '' : slugFrom(container.title)) };
      draft = { ...shown };
    } catch (error) {
      if (reading !== readings) return;
      if (isBackendError(error) && error.reason === 'sharing_disabled') refused = 'serverOff';
      else workspace.report('load', error);
    }
  }

  function syncSite(): () => void {
    const id = container.id;
    const version = openVersion;
    untrack(() => {
      if (version >= 0) void read(id);
    });
    return () => {
      readings += 1;
    };
  }

  async function save(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    if (!kept || busy || problem !== undefined) return;
    const id = container.id;
    const reading = ++readings;
    saving = true;
    saved = false;
    refused = undefined;
    refusedText = undefined;
    // A line break in the description is a space: the server keeps no control character.
    const asked = { ...$state.snapshot(draft) };
    asked.siteTitle = siteText(asked.siteTitle);
    asked.siteDescription = siteText(asked.siteDescription);
    try {
      const site = await serializeWrite(() => workspace.backend.setPublicSite(id, asked));
      if (reading !== readings) return;
      kept = site;
      shown = site;
      draft = { ...site };
      saved = true;
    } catch (error) {
      if (reading !== readings) return;
      refused = refusalOf(error);
      refusedText = textRefusalOf(error);
      if (refused === undefined && refusedText === undefined) workspace.report('save', error);
    } finally {
      if (reading === readings) saving = false;
    }
  }

  function refusalOf(error: unknown): typeof refused {
    if (!isBackendError(error)) return undefined;
    if (error.reason === 'slug_taken') return 'taken';
    if (error.reason === 'sharing_disabled') return 'serverOff';
    if (error.reason === 'public_links_off') return 'orgOff';
    return error.errors.some((one) => one.pointer === '/slug') ? 'format' : undefined;
  }

  /** The title or the description among what the server refused, if either is. */
  function textRefusalOf(error: unknown): typeof refusedText {
    if (!isBackendError(error)) return undefined;
    const members = ['siteTitle', 'siteDescription'] as const;
    return members.find((member) => error.errors.some((one) => one.pointer === `/${member}`));
  }

  async function askTakeDown(): Promise<void> {
    if (saving) return;
    const reading = readings;
    removal = 'asking';
    await tick();
    if (reading === readings) focusRevealed(removeCancelButton);
  }

  async function cancelTakeDown(): Promise<void> {
    if (saving || removal === 'removing') return;
    const reading = readings;
    removal = undefined;
    await tick();
    if (reading === readings) focusRevealed(removeAskButton);
  }

  async function takeDown(): Promise<void> {
    if (!kept || saving || removal === 'removing') return;
    const id = container.id;
    const reading = ++readings;
    removal = 'removing';
    try {
      await serializeWrite(() => workspace.backend.deletePublicSite(id));
      if (reading !== readings) return;
      kept = NO_SITE;
      shown = { ...NO_SITE, slug: slugFrom(container.title) };
      draft = { ...shown };
      saved = false;
      refused = undefined;
      refusedText = undefined;
      removal = 'removed';
      await tick();
      if (reading === readings && focusAdrift(enabledSwitch)) focusRevealed(enabledSwitch);
    } catch (error) {
      if (reading !== readings) return;
      removal = isBackendError(error) && error.status === 403 ? 'forbidden' : 'refused';
      await tick();
      if (reading === readings && focusAdrift(removeAskButton)) focusRevealed(removeAskButton);
    } finally {
      if (reading === readings && removal === 'removing') removal = undefined;
    }
  }

  function edited(): void {
    if (busy) return;
    saved = false;
    refusedText = undefined;
    if (refused === 'taken' || refused === 'format') refused = undefined;
  }
</script>

{#if container.kind === 'board' || container.kind === 'wiki'}
  <form
    class="grid gap-2 border-t pt-4"
    aria-labelledby="{uid}-site"
    data-testid="share-site-section"
    onsubmit={save}
    {@attach syncSite}
  >
    <h3 id="{uid}-site" class="font-medium">{m.share_site()}</h3>
    {#if refused === 'serverOff'}
      <p class="text-muted-foreground" role="status">{m.share_public_off()}</p>
    {:else}
      <label class="flex min-h-8 items-center gap-3 roomy:min-h-touch">
        <span class="min-w-0 flex-1 text-muted-foreground">{m.share_site_description()}</span>
        <Switch
          bind:ref={enabledSwitch}
          bind:checked={draft.enabled}
          disabled={locked}
          aria-label={m.share_site_enabled()}
          data-testid="share-site-enabled"
          onCheckedChange={edited}
        />
      </label>
      {#if refused === 'orgOff'}
        <p class="text-destructive" role="alert">{m.share_site_org_off()}</p>
      {/if}
      {#if kept?.updatedAt && !kept.slug}
        <p class="text-muted-foreground" data-testid="share-site-slug-lost">
          {m.share_site_slug_lost()}
        </p>
      {/if}
      {#if kept && (draft.enabled || kept.enabled)}
        <div class="grid gap-1">
          <label for="{uid}-slug" class="text-muted-foreground">{m.share_site_slug()}</label>
          <Input
            id="{uid}-slug"
            bind:value={draft.slug}
            disabled={locked}
            maxlength={SLUG_MAX}
            autocomplete="off"
            spellcheck="false"
            aria-invalid={slugError ? true : undefined}
            aria-describedby="{uid}-slug-note"
            data-testid="share-site-slug"
            class="roomy:h-touch"
            oninput={edited}
          />
          <p id="{uid}-slug-note" class={slugError ? 'text-destructive' : 'text-muted-foreground'}>
            {slugError ?? m.share_site_slug_hint()}
          </p>
          <p class="truncate text-muted-foreground" data-testid="share-site-address">{address}</p>
        </div>
        <div class="grid gap-1">
          <label for="{uid}-title" class="text-muted-foreground">{m.share_site_title()}</label>
          <Input
            id="{uid}-title"
            bind:value={draft.siteTitle}
            disabled={locked}
            maxlength={SITE_TITLE_MAX}
            placeholder={container.title || m.share_site_title_placeholder()}
            aria-invalid={refusedText === 'siteTitle' ? true : undefined}
            aria-errormessage={refusedText === 'siteTitle' ? `${uid}-text-refused` : undefined}
            data-testid="share-site-title"
            class="roomy:h-touch"
            oninput={edited}
          />
          {#if refusedText === 'siteTitle'}{@render textRefused()}{/if}
        </div>
        <div class="grid gap-1">
          <label for="{uid}-about" class="text-muted-foreground">{m.share_site_about()}</label>
          <Textarea
            id="{uid}-about"
            bind:value={draft.siteDescription}
            disabled={locked}
            maxlength={SITE_DESCRIPTION_MAX}
            aria-invalid={refusedText === 'siteDescription' ? true : undefined}
            aria-errormessage={refusedText === 'siteDescription'
              ? `${uid}-text-refused`
              : undefined}
            data-testid="share-site-description"
            oninput={edited}
          />
          {#if refusedText === 'siteDescription'}{@render textRefused()}{/if}
        </div>
        {@render toggle('search', m.share_site_allow_search())}
        {@render toggle('clone', m.share_site_allow_clone())}
        {@render toggle('indexing', m.share_site_allow_indexing())}
      {/if}
      <div class="flex items-center gap-3">
        <Button
          type="submit"
          class="roomy:min-h-touch"
          disabled={!changed || busy || problem !== undefined}
          data-testid="share-site-save"
        >
          {saving ? m.share_site_saving() : m.share_site_save()}
        </Button>
        {#if saved}
          <span class="text-muted-foreground" role="status">{m.share_site_saved()}</span>
        {/if}
        {#if kept?.enabled && !changed}
          <a
            class="ml-auto inline-flex min-h-8 items-center gap-1 underline roomy:min-h-touch"
            href={address}
            target="_blank"
            rel="noopener"
            data-testid="share-site-open"
          >
            {m.share_site_open()}
            <ExternalLinkIcon class="size-4" aria-hidden="true" />
          </a>
        {/if}
      </div>
      {#if kept?.slug}
        {@render removeSite(kept.slug)}
      {:else if removal === 'removed'}
        <p class="text-muted-foreground" role="status" data-testid="share-site-removed">
          {m.share_site_removed()}
        </p>
      {/if}
    {/if}
  </form>
{/if}

{#snippet removeSite(slug: string)}
  <div class="grid gap-2 border-t pt-3" data-testid="share-site-remove">
    {#if removal === 'asking' || removal === 'removing'}
      <p id="{uid}-remove-what">{m.share_site_remove_what({ slug })}</p>
      <div class="flex flex-wrap gap-2">
        <Button
          type="button"
          variant="destructive"
          class="roomy:min-h-touch"
          disabled={saving || removal === 'removing'}
          aria-describedby="{uid}-remove-what"
          data-testid="share-site-remove-confirm"
          onclick={() => void takeDown()}
        >
          {m.share_site_remove_confirm()}
        </Button>
        <Button
          bind:ref={removeCancelButton}
          type="button"
          variant="ghost"
          class="roomy:min-h-touch"
          disabled={saving || removal === 'removing'}
          data-testid="share-site-remove-cancel"
          onclick={() => void cancelTakeDown()}
        >
          {m.shared_cancel()}
        </Button>
      </div>
    {:else}
      <div>
        <Button
          bind:ref={removeAskButton}
          type="button"
          variant="outline"
          class="roomy:min-h-touch"
          disabled={saving}
          data-testid="share-site-remove-ask"
          onclick={() => void askTakeDown()}
        >
          {m.share_site_remove()}
        </Button>
      </div>
      {#if removal === 'refused' || removal === 'forbidden'}
        <p class="text-destructive" role="alert" data-testid="share-site-remove-refused">
          {removal === 'forbidden' ? m.share_site_remove_forbidden() : m.share_site_remove_failed()}
        </p>
      {/if}
    {/if}
  </div>
{/snippet}

{#snippet textRefused()}
  <p id="{uid}-text-refused" class="text-destructive" role="alert">
    {m.share_site_text_refused()}
  </p>
{/snippet}

{#snippet toggle(which: 'search' | 'clone' | 'indexing', label: string)}
  <label class="flex min-h-8 items-center gap-3 roomy:min-h-touch">
    <span class="min-w-0 flex-1">{label}</span>
    {#if which === 'search'}
      <Switch
        bind:checked={draft.allowSearch}
        disabled={locked}
        data-testid="share-site-search"
        onCheckedChange={edited}
      />
    {:else if which === 'clone'}
      <Switch
        bind:checked={draft.allowTemplateClone}
        disabled={locked}
        data-testid="share-site-clone"
        onCheckedChange={edited}
      />
    {:else}
      <Switch
        bind:checked={draft.allowIndexing}
        disabled={locked}
        data-testid="share-site-indexing"
        onCheckedChange={edited}
      />
    {/if}
  </label>
{/snippet}
