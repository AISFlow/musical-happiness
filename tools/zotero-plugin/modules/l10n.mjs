const FALLBACK_MESSAGES = Object.freeze({
  "fvoci-menu-cite-annotation": "Cite annotation in fvoci card…",
  "fvoci-status-connected": "Connected to { $serverUrl }",
  "fvoci-status-synced": "Synced { $items } items, { $annotations } annotations",
  "fvoci-status-disconnected": "Disconnected.",
  "fvoci-status-workspace-updated": "Target workspace updated.",
  "fvoci-prompt-select-workspace": "Select target workspace",
  "fvoci-prompt-personal-space": "Personal Space",
  "fvoci-prompt-cite-title": "Cite in fvoci card",
  "fvoci-prompt-search-cards": "Search fvoci cards:",
  "fvoci-prompt-no-cards": "No matching cards were found.",
  "fvoci-prompt-choose-card": "Choose a card:",
  "fvoci-error-sync-title": "fvoci Sync Error",
  "fvoci-error-sharing-title": "fvoci Sharing Error",
  "fvoci-error-citation-title": "fvoci Citation Error",
  "fvoci-error-no-workspace": "No accessible fvoci workspace was found for this token",
  "fvoci-keys-unsettled-title": "fvoci Citation Keys",
  "fvoci-keys-unsettled-intro": "fvoci could not give these papers the citation key they asked for: every key like it is taken in your fvoci library. Give them another key in Zotero, then sync again.",
  "fvoci-keys-unsettled-none": "{ $title }: no key",
  "fvoci-keys-unsettled-kept": "{ $title }: still { $key }",
});

let cachedSyncBundle = null;

function interpolateFallback(id, args) {
  let text = FALLBACK_MESSAGES[id] ?? id;
  if (args && typeof args === "object") {
    for (const [key, val] of Object.entries(args)) {
      text = text.replaceAll(`{ $${key} }`, String(val));
    }
  }
  return text;
}

function getSyncBundle(env) {
  if (cachedSyncBundle) return cachedSyncBundle;
  const Ctor = env?.Localization ?? globalThis.Localization;
  if (typeof Ctor !== "function") return null;
  try {
    cachedSyncBundle = new Ctor(["fvoci.ftl"], true);
    return cachedSyncBundle;
  } catch {
    return null;
  }
}

export function formatMessageSync(env, id, args) {
  const bundle = getSyncBundle(env);
  if (bundle?.formatValueSync) {
    try {
      const value = bundle.formatValueSync(id, args);
      if (typeof value === "string" && value.length > 0) return value;
    } catch {
      // Fall through to English fallback when Fluent bundle is unavailable.
    }
  }
  return interpolateFallback(id, args);
}

export async function formatMessage(env, id, args, win = null) {
  const l10n = win?.document?.l10n ?? env?.Zotero?.getMainWindows?.()?.[0]?.document?.l10n;
  if (l10n?.formatValue) {
    try {
      const value = await l10n.formatValue(id, args);
      if (typeof value === "string" && value.length > 0) return value;
    } catch {
      // Fall through to sync Fluent bundle or fallback table.
    }
  }
  return formatMessageSync(env, id, args);
}
