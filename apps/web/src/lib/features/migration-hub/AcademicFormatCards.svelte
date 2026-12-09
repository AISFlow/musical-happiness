<!--
  The academic & LMS formats the hub reads, one card each: what to export, the file it
  is, and what it becomes here. The format a quick-import link or the dry run named is
  marked.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';

  import { ACADEMIC_FORMATS, type AcademicFormat } from './migration-focus.ts';

  interface Props {
    focus?: AcademicFormat | undefined;
  }

  let { focus }: Props = $props();

  function cardOf(format: AcademicFormat): {
    name: string;
    files: string;
    lands: string;
    steps: string;
  } {
    switch (format) {
      case 'anki':
        return {
          name: 'Anki',
          files: '.apkg',
          lands: m.migrate_format_anki_lands(),
          steps: m.migrate_format_anki_steps(),
        };
      case 'bibliography':
        return {
          name: 'EndNote · BibTeX · RIS',
          files: '.xml · .enw · .bib · .ris',
          lands: m.migrate_format_endnote_lands(),
          steps: m.migrate_format_endnote_steps(),
        };
      case 'common_cartridge':
        return {
          name: 'Canvas · Moodle',
          files: '.imscc',
          lands: m.migrate_format_cartridge_lands(),
          steps: m.migrate_format_cartridge_steps(),
        };
    }
  }
</script>

<ul class="grid gap-2" data-testid="academic-format-cards">
  {#each ACADEMIC_FORMATS as format (format)}
    {@const card = cardOf(format)}
    {@const focused = format === focus}
    <li
      class="grid gap-1 rounded-md border p-3 text-xs {focused
        ? 'border-primary bg-muted'
        : 'bg-background'}"
      aria-current={focused ? 'true' : undefined}
      data-testid="academic-format-{format}"
    >
      <div class="flex flex-wrap items-center justify-between gap-2">
        <span class="font-medium text-foreground">{card.name}</span>
        <span class="text-muted-foreground tabular-nums">{card.files}</span>
      </div>
      <p class="break-words text-foreground">{card.lands}</p>
      <p class="break-words text-muted-foreground">{card.steps}</p>
    </li>
  {/each}
</ul>
