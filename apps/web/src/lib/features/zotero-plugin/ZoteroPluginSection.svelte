<!--
  Lazy Zotero bootstrap plugin download and setup guide inside Account Settings.
  Kept in its own lazy chunk (`src/lib/features/zotero-plugin/`) so pre-auth boot
  and the workspace shell never load it until account settings are opened.
-->
<script lang="ts">
  import CopyButton from '$lib/components/copy-button/CopyButton.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { buildUrl } from '$lib/logic/urls.ts';
  import { Button } from '$lib/ui/button/index.js';

  interface Props {
    origin: string;
    basePath?: string;
  }

  let { origin, basePath = '' }: Props = $props();

  const uid = $props.id();
  let status = $state('');
  let problem = $state('');

  const normalizedOrigin = $derived(origin.replace(/\/+$/, ''));
  const serverUrl = $derived(buildUrl('', basePath, normalizedOrigin).replace(/\/+$/, ''));
  const downloadUrl = $derived(buildUrl('/downloads/zotero/fvoci.xpi', basePath, normalizedOrigin));
  const updatesUrl = $derived(
    buildUrl('/downloads/zotero/updates.json', basePath, normalizedOrigin),
  );

  function announceDownload(): void {
    problem = '';
    status = m.zotero_plugin_download_started();
  }

  function clearProblem(): void {
    problem = '';
  }

  function copyFailed(): void {
    problem = m.zotero_plugin_copy_failed();
  }
</script>

<section
  class="zotero-section grid gap-3 border-t pt-4"
  aria-labelledby="{uid}-title"
  data-testid="zotero-plugin"
>
  <div class="flex min-h-8 flex-wrap items-center gap-3 roomy:min-h-touch">
    <div class="grid min-w-0 flex-1 gap-0.5">
      <h3 id="{uid}-title" class="font-medium">{m.zotero_plugin_title()}</h3>
      <p class="text-xs text-muted-foreground">{m.zotero_plugin_hint()}</p>
    </div>
    <Button
      href={downloadUrl}
      download="fvoci.xpi"
      class="roomy:min-h-touch"
      data-testid="zotero-plugin-download"
      onclick={announceDownload}
    >
      {m.zotero_plugin_download()}
    </Button>
  </div>

  <p class="text-xs text-muted-foreground" data-testid="zotero-plugin-meta">
    {m.zotero_plugin_meta()}
  </p>

  <p
    class="text-sm text-muted-foreground empty:hidden"
    role="status"
    data-testid="zotero-plugin-status"
  >
    {status}
  </p>
  <p class="text-sm text-destructive empty:hidden" role="alert">{problem}</p>

  <div class="grid gap-1.5">
    <p id="{uid}-server-url" class="text-xs font-medium text-muted-foreground">
      {m.zotero_plugin_server_url_label()}
    </p>
    <div
      role="group"
      aria-labelledby="{uid}-server-url"
      class="flex min-w-0 flex-wrap items-center gap-2"
    >
      <code
        class="min-w-0 flex-1 overflow-x-auto rounded bg-muted px-2 py-1.5 font-mono text-xs break-all"
        translate="no"
        data-testid="zotero-plugin-server-url"
      >
        {serverUrl}
      </code>
      <CopyButton
        text={serverUrl}
        label={m.zotero_plugin_copy_server_url()}
        testId="zotero-plugin-copy-server-url"
        onCopied={clearProblem}
        onFailed={copyFailed}
      />
    </div>
  </div>

  <div class="grid gap-1.5 rounded-md border p-3">
    <p id="{uid}-steps" class="text-xs font-medium">{m.zotero_plugin_steps_heading()}</p>
    <ol
      aria-labelledby="{uid}-steps"
      class="zotero-steps grid gap-1.5 text-xs text-muted-foreground"
    >
      <li>{m.zotero_plugin_step_install()}</li>
      <li>{m.zotero_plugin_step_token()}</li>
      <li>{m.zotero_plugin_step_connect()}</li>
    </ol>
  </div>

  <details class="zotero-details">
    <summary class="zotero-summary text-xs font-medium text-muted-foreground">
      {m.zotero_plugin_details_summary()}
    </summary>
    <div class="zotero-details-body grid gap-2">
      <div class="grid gap-1.5">
        <p id="{uid}-updates-url" class="text-xs font-medium text-muted-foreground">
          {m.zotero_plugin_updates_url_label()}
        </p>
        <div
          role="group"
          aria-labelledby="{uid}-updates-url"
          class="flex min-w-0 flex-wrap items-center gap-2"
        >
          <code
            class="min-w-0 flex-1 overflow-x-auto rounded bg-muted px-2 py-1.5 font-mono text-xs break-all"
            translate="no"
            data-testid="zotero-plugin-updates-url"
          >
            {updatesUrl}
          </code>
          <CopyButton
            text={updatesUrl}
            label={m.zotero_plugin_copy_updates_url()}
            testId="zotero-plugin-copy-updates-url"
            onCopied={clearProblem}
            onFailed={copyFailed}
          />
        </div>
      </div>
      <p class="text-xs text-muted-foreground">{m.zotero_plugin_security_note()}</p>
    </div>
  </details>
</section>

<style>
  .zotero-section {
    word-break: keep-all;
  }

  .zotero-steps {
    list-style: decimal;
    padding-inline-start: 1.25rem;
    margin: 0;
  }

  .zotero-summary {
    cursor: pointer;
    user-select: none;
  }

  .zotero-details-body {
    padding-block-start: 0.5rem;
  }
</style>
