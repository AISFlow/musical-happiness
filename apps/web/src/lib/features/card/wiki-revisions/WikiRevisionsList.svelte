<!--
  The versions kept of a wiki page, latest first, to read one of (`WikiRevisionsDialog`): who
  wrote each and why it was kept, whether it is sealed and signed, and over them the button that
  keeps the page as it is now. On a phone it makes way for the version chosen.
-->
<script lang="ts">
  import SaveIcon from '@lucide/svelte/icons/save';
  import ShieldCheckIcon from '@lucide/svelte/icons/shield-check';

  import Avatar from '$lib/components/avatar/Avatar.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { shortcutKeys, shortcutLabel } from '$lib/keys.ts';
  import { relativeTime } from '$lib/logic/format.ts';
  import type { BodyVersion } from '$lib/state/body-versions.ts';
  import type { WikiRevisionSeal } from '$lib/state/wiki-revisions-types.ts';
  import { Button } from '$lib/ui/button/index.js';

  import { KEPT_SAID } from '../body-notes.ts';
  import type { VersionsReading } from '../body-versions.svelte.ts';

  interface Props {
    reading: VersionsReading;
    canEdit: boolean;
    /** The seals there are, by the version each is of. */
    seals: Readonly<Record<number, WikiRevisionSeal>>;
    sealsFailed: boolean;
    onReadSeals: () => void;
    locale: string;
    whenKept: (version: BodyVersion) => string;
    causeOf: (version: BodyVersion) => string;
    whoWrote: (version: BodyVersion) => string;
    resolveUser: (userId: string) => string;
    onRead: (event: MouseEvent, version: BodyVersion) => void;
  }

  let {
    reading,
    canEdit,
    seals,
    sealsFailed,
    onReadSeals,
    locale,
    whenKept,
    causeOf,
    whoWrote,
    resolveUser,
    onRead,
  }: Props = $props();

  const chosen = $derived(reading.chosen);
</script>

<div
  class={[
    'min-h-0 w-full overflow-y-auto overscroll-contain sm:w-72 sm:shrink-0 sm:border-e',
    chosen && 'max-sm:hidden',
  ]}
>
  {#if canEdit}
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
      <p class="text-xs text-muted-foreground" role="status" data-testid="body-versions-kept">
        {reading.kept ? KEPT_SAID[reading.kept]() : ''}
      </p>
    </div>
  {/if}
  {#if sealsFailed}
    <div class="grid justify-items-start gap-1.5 border-b p-3">
      <p class="text-xs text-destructive" role="alert" data-testid="wiki-seals-failed">
        {m.wiki_rev_seals_failed()}
      </p>
      <Button variant="outline" class="roomy:min-h-touch" onclick={onReadSeals}>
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
        {@const seal = seals[version.version]}
        <li>
          <button
            type="button"
            class="grid w-full gap-1 rounded-md px-2.5 py-2 text-start outline-none hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring aria-[current=true]:bg-muted roomy:min-h-touch"
            aria-current={chosen?.version === version.version}
            disabled={reading.restoring}
            data-version={version.version}
            onclick={(event) => {
              onRead(event, version);
            }}
          >
            <span class="flex flex-wrap items-center gap-1.5">
              <time class="font-medium" datetime={new Date(version.keptAt).toISOString()}>
                {relativeTime(version.keptAt, locale)}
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
                      {locale}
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
