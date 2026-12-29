<!--
  Takes the recap out of the catalog: as a poster (`recap-poster.ts`), an SVG
  file or a PNG the browser makes of it, and as a few lines of Markdown. All of
  it is made on the page, of the recap shown; where the browser makes no PNG,
  it says so and the SVG is still there to save.
-->
<script lang="ts">
  import FileDownIcon from '@lucide/svelte/icons/file-down';
  import ImageDownIcon from '@lucide/svelte/icons/image-down';
  import { onDestroy } from 'svelte';

  import CopyButton from '$lib/components/copy-button/CopyButton.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { fileName, saveBlob } from '$lib/save.ts';
  import type { CatalogRecap } from '$lib/state/catalog-types.ts';
  import { Button } from '$lib/ui/button/index.js';

  import { pngFile, posterPaint, svgFile } from './recap-image.ts';
  import { POSTER, recapMarkdown, recapPosterSvg, type RecapWords } from './recap-poster.ts';

  interface Props {
    recap: CatalogRecap;
    /** The catalog the recap is of; all of them without one. */
    title: string | undefined;
    /** The recap of another catalog or year is on its way: the one shown is not it. */
    disabled: boolean;
  }

  let { recap, title, disabled }: Props = $props();

  /** The PNG is twice the poster, for a screen of twice the dots. */
  const PNG_SCALE = 2;

  /** How long what was done is said, in milliseconds. */
  const SAID_FOR = 5000;

  let said = $state('');
  let working = $state(false);
  let gone = false;
  let quiet: ReturnType<typeof setTimeout> | undefined;

  onDestroy(() => {
    gone = true;
    clearTimeout(quiet);
  });

  function say(outcome: string): void {
    clearTimeout(quiet);
    said = outcome;
    quiet = setTimeout(() => {
      said = '';
    }, SAID_FOR);
  }

  const words = $derived<RecapWords>({
    title: title ?? m.catalog_recap_every(),
    period:
      recap.year === null
        ? m.catalog_recap_all_time()
        : m.catalog_recap_year({ year: String(recap.year) }),
    total: m.catalog_recap_total(),
    average: m.catalog_recap_average(),
    placed: m.catalog_recap_placed(),
    photos: m.catalog_recap_photos(),
    months: m.catalog_recap_months(),
    ratings: m.catalog_recap_ratings(),
    best: m.catalog_recap_best(),
    regions: m.catalog_recap_regions(),
  });

  const nameOf = (extension: string): string =>
    fileName(`${words.title} - ${words.period}`, extension, 'recap');
  const poster = (scale?: number): string =>
    recapPosterSvg(recap, words, posterPaint(document.documentElement), scale);

  function saveSvg(): void {
    saveBlob(svgFile(poster()), nameOf('.svg'));
    say(m.catalog_recap_saved({ kind: 'SVG' }));
  }

  async function savePng(): Promise<void> {
    if (working) return;
    working = true;
    said = '';
    const name = nameOf('.png');
    try {
      const { width, height } = POSTER;
      const png = await pngFile(poster(PNG_SCALE), width * PNG_SCALE, height * PNG_SCALE);
      // The screen was left while it was made: no file comes after that.
      if (gone) return;
      saveBlob(png, name);
      say(m.catalog_recap_saved({ kind: 'PNG' }));
    } catch {
      if (!gone) say(m.catalog_recap_png_failed());
    } finally {
      working = false;
    }
  }
</script>

<div class="takeout" data-testid="catalog-recap-export">
  <Button
    variant="outline"
    size="sm"
    class="roomy:min-h-touch"
    {disabled}
    data-testid="catalog-recap-svg"
    onclick={saveSvg}
  >
    <FileDownIcon aria-hidden="true" />
    {m.catalog_recap_svg()}
  </Button>
  <Button
    variant="outline"
    size="sm"
    class="roomy:min-h-touch"
    aria-busy={working}
    {disabled}
    data-testid="catalog-recap-png"
    onclick={() => void savePng()}
  >
    <ImageDownIcon aria-hidden="true" />
    {m.catalog_recap_png()}
  </Button>
  <CopyButton
    text={recapMarkdown(recap, words)}
    label={m.catalog_recap_copy()}
    size="sm"
    {disabled}
    testId="catalog-recap-copy"
    onCopied={() => (said = '')}
    onFailed={() => {
      say(m.catalog_recap_copy_refused());
    }}
  />
  <p class="said" role="status" data-testid="catalog-recap-said">{said}</p>
</div>

<style>
  .takeout {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.5rem;
    margin-top: 1rem;
  }
  .said {
    margin: 0;
    color: var(--muted-foreground);
    font-size: 0.875rem;
  }
</style>
