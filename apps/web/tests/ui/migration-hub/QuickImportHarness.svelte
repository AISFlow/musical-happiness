<!-- Provides the shell's Migration Hub opener to `QuickImportLink`, as `WorkspaceShellHost` does. -->
<script lang="ts">
  import type { AcademicFormat } from '$lib/features/migration-hub/migration-focus.ts';
  import { provideMigrationOpener } from '$lib/features/shell/migration-opener.ts';

  import QuickImportLink from '../../../src/app/QuickImportLink.svelte';

  interface Props {
    format: AcademicFormat;
    href: string | undefined;
    onOpen: () => void;
  }

  let { format, href, onOpen }: Props = $props();

  provideMigrationOpener({
    href: () => href,
    open: () => {
      onOpen();
    },
  });
</script>

<QuickImportLink {format} />
