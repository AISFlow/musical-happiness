const FALLBACK_MESSAGES = Object.freeze({
  "fvoci-menu-cite-annotation": "Cite annotation in FVOCI card…",
  "fvoci-status-connected": "Connected to { $serverUrl }",
  "fvoci-status-synced": "Synced { $items } items, { $annotations } annotations",
  "fvoci-status-disconnected": "Disconnected.",
  "fvoci-status-workspace-updated": "Target workspace updated.",
  "fvoci-prompt-select-workspace": "Select target workspace",
  "fvoci-prompt-personal-space": "Personal Space",
  "fvoci-prompt-cite-title": "Cite in FVOCI card",
  "fvoci-prompt-search-cards": "Search FVOCI cards:",
  "fvoci-prompt-no-cards": "No matching cards were found.",
  "fvoci-prompt-choose-card": "Choose a card:",
  "fvoci-error-sync-title": "FVOCI Sync Error",
  "fvoci-error-sharing-title": "FVOCI Sharing Error",
  "fvoci-error-citation-title": "FVOCI Citation Error",
  "fvoci-error-no-workspace": "No accessible FVOCI workspace was found for this token",
  "fvoci-keys-unsettled-title": "FVOCI Citation Keys",
  "fvoci-keys-unsettled-intro": "FVOCI could not give these papers the citation key they asked for: every key like it is taken in your FVOCI library. Give them another key in Zotero, then sync again.",
  "fvoci-keys-unsettled-none": "{ $title }: no key",
  "fvoci-keys-unsettled-kept": "{ $title }: still { $key }",
  "fvoci-notice-more": "and { $count } more",
  "fvoci-left-out-title": "FVOCI Sync: Left Out",
  "fvoci-left-out-intro": "FVOCI could not take these, so this sync left them out. The next sync tries them again.",
  "fvoci-left-out-annotations": "{ $title } (annotations: { $count })",
  "fvoci-preview-title": "FVOCI Sync Preview",
  "fvoci-preview-send": "To send: { $items } items, { $annotations } annotations",
  "fvoci-preview-delete": "To delete in FVOCI: { $deletedItems } items, { $deletedAnnotations } annotations",
  "fvoci-preview-nothing": "FVOCI already has everything in this library.",
  "fvoci-preview-left-out": "Too large to send, so left out:",
  "fvoci-error-network": "Could not reach FVOCI. Check the connection and the server URL, then try again.",
  "fvoci-error-token": "This device token does not work. Make a new one in FVOCI and connect with it.",
  "fvoci-error-forbidden": "This token may not do that.",
  "fvoci-error-gone": "It was not found in FVOCI; it may have been deleted.",
  "fvoci-error-later": "It did not go through just now. Try again in a moment.",
  "fvoci-error-may-be-done": "No answer came, so it may have gone through. Look at the card before you cite it again.",
  "fvoci-error-failed": "That did not work with FVOCI.",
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
