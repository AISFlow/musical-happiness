import { PREF_SHARED_COLLECTIONS, PREF_WORKSPACE_ID, getSavedWorkspaceId } from "./credentials.mjs";
import { formatMessage, formatMessageSync } from "./l10n.mjs";
import { clampCodePoints } from "./serialize.mjs";
import { buildClientFromStored, previewSync, reportSyncErrorOnce, resolveLibraryId, syncLibrary } from "./sync.mjs";

const MAX_VISIBILITY_BATCH = 500;
const MAX_QUOTE_CHARS = 2000;

function readShared(env) {
  try {
    const list = JSON.parse(String(env.Zotero.Prefs.get(PREF_SHARED_COLLECTIONS, true) ?? "[]"));
    return new Set(Array.isArray(list) ? list.filter((x) => typeof x === "string") : []);
  } catch {
    return new Set();
  }
}

async function chooseWorkspaceId(env, client, win) {
  const saved = getSavedWorkspaceId(env);
  if (saved) return saved;
  const resp = await client.listWorkspaces();
  const list = Array.isArray(resp?.workspaces) ? resp.workspaces : [];
  if (!list.length) throw new Error(await formatMessage(env, "fvoci-error-no-workspace", null, win));
  if (list.length === 1) return list[0].id;
  const sel = { value: 0 };
  const promptText = await formatMessage(env, "fvoci-prompt-select-workspace", null, win);
  const personalLabel = await formatMessage(env, "fvoci-prompt-personal-space", null, win);
  if (!env.Services.prompt.select(win, "FVOCI", promptText, list.map((w) => w.title || personalLabel), sel)) return null;
  const picked = list[sel.value];
  if (picked) env.Zotero.Prefs.set(PREF_WORKSPACE_ID, picked.id, true);
  return picked?.id ?? null;
}

function parseAnnotationPage(ann) {
  try {
    const raw = typeof ann.annotationPosition === "string" ? JSON.parse(ann.annotationPosition) : ann.annotationPosition;
    const idx = Number(raw?.pageIndex);
    if (Number.isInteger(idx) && idx >= 0) return idx + 1;
  } catch {
    // Fall back to numeric pageLabel below if position JSON is absent.
  }
  const labelNum = Number(String(ann.annotationPageLabel ?? "").trim());
  return Number.isInteger(labelNum) && labelNum >= 1 ? labelNum : undefined;
}

export async function toggleCollectionSharing(env, collectionTreeRows, { apiClient, win = null } = {}) {
  try {
    const cols = (collectionTreeRows ?? []).filter((r) => r?.isCollection?.()).map((r) => r.ref).filter(Boolean);
    if (!cols.length) return null;
    const libraryId = resolveLibraryId(env, cols[0].libraryID);
    const client = apiClient ?? await buildClientFromStored(env);
    const workspaceId = await chooseWorkspaceId(env, client, win);
    if (!workspaceId) return null;
    const shared = readShared(env);
    const visibility = cols.every((c) => shared.has(`${libraryId}:${c.key}`)) ? "owner" : "workspace";
    const itemKeys = [...new Set(cols.flatMap((c) => (c.getChildItems?.() ?? []).filter((i) => i?.isRegularItem?.() && !i.deleted).map((i) => i.key)))];
    let updated = 0;
    for (let i = 0; i < itemKeys.length; i += MAX_VISIBILITY_BATCH) {
      const items = itemKeys.slice(i, i + MAX_VISIBILITY_BATCH).map((itemKey) => ({ libraryId, itemKey }));
      const res = await client.setVisibility(workspaceId, { items, visibility });
      updated += Number(res?.updated ?? 0);
    }
    for (const c of cols) {
      if (visibility === "workspace") shared.add(`${libraryId}:${c.key}`);
      else shared.delete(`${libraryId}:${c.key}`);
    }
    env.Zotero.Prefs.set(PREF_SHARED_COLLECTIONS, JSON.stringify([...shared].sort()), true);
    return { workspaceId, visibility, itemKeys, updated };
  } catch (error) {
    reportSyncErrorOnce(env, error, formatMessageSync(env, "fvoci-error-sharing-title"));
    throw error;
  }
}

export async function citeTargetOnCard(env, target, { apiClient, win = null } = {}) {
  try {
    const libraryId = resolveLibraryId(env, target.libraryID);
    const client = apiClient ?? await buildClientFromStored(env);
    const workspaceId = await chooseWorkspaceId(env, client, win);
    if (!workspaceId) return null;
    const citeTitle = await formatMessage(env, "fvoci-prompt-cite-title", null, win);
    const searchLabel = await formatMessage(env, "fvoci-prompt-search-cards", null, win);
    const qBox = { value: target.defaultQuery ?? "" };
    if (!env.Services.prompt.prompt(win, citeTitle, searchLabel, qBox, null, {}) || !qBox.value.trim()) return null;
    const resp = await client.searchCards(workspaceId, qBox.value.trim(), 20);
    const cards = Array.isArray(resp?.cards) ? resp.cards : [];
    if (!cards.length) {
      env.Services.prompt.alert(win, "FVOCI", await formatMessage(env, "fvoci-prompt-no-cards", null, win));
      return null;
    }
    const idx = { value: 0 };
    const chooseLabel = await formatMessage(env, "fvoci-prompt-choose-card", null, win);
    if (!env.Services.prompt.select(win, citeTitle, chooseLabel, cards.map((c) => `${c.title} (${c.boardTitle})`), idx)) return null;
    const card = cards[idx.value];
    const payload = { libraryId, itemKey: target.itemKey };
    if (Number.isInteger(target.page) && target.page >= 1) payload.page = target.page;
    // Whole code points, as the server counts them: a cut surrogate pair is invalid JSON text.
    if (target.quote) payload.quote = clampCodePoints(String(target.quote), MAX_QUOTE_CHARS);
    return { workspaceId, cardId: card.id, cited: await client.citeOnCard(workspaceId, card.id, payload) };
  } catch (error) {
    reportSyncErrorOnce(env, error, formatMessageSync(env, "fvoci-error-citation-title"));
    throw error;
  }
}

export function registerMenus({ id, env }) {
  const mm = env.Zotero.MenuManager;
  return [
    mm.registerMenu({
      menuID: "fvoci-tools-sync", pluginID: id, target: "main/menubar/tools",
      menus: [
        { menuType: "menuitem", l10nID: "fvoci-menu-sync-now", onCommand: () => { void syncLibrary(env).catch((e) => env.Zotero.logError(e)); } },
        { menuType: "menuitem", l10nID: "fvoci-menu-sync-preview", onCommand: () => { void previewSync(env).catch((e) => env.Zotero.logError(e)); } },
      ],
    }),
    mm.registerMenu({
      menuID: "fvoci-collection-share", pluginID: id, target: "main/library/collection",
      menus: [{
        menuType: "menuitem", l10nID: "fvoci-menu-collection-share",
        onShowing: (_e, ctx) => ctx.setVisible((ctx.collectionTreeRows ?? []).some((r) => r?.isCollection?.())),
        onCommand: (e, ctx) => { void toggleCollectionSharing(env, ctx.collectionTreeRows, { win: e?.target?.ownerDocument?.defaultView ?? null }).catch((err) => env.Zotero.logError(err)); },
      }],
    }),
    mm.registerMenu({
      menuID: "fvoci-item-cite", pluginID: id, target: "main/library/item",
      menus: [{
        menuType: "menuitem", l10nID: "fvoci-menu-cite-item",
        onShowing: (_e, ctx) => ctx.setVisible(Boolean((ctx.items ?? []).length === 1 && ctx.items[0]?.isRegularItem?.())),
        onCommand: (e, ctx) => {
          const item = ctx.items?.[0];
          if (!item) return;
          void citeTargetOnCard(env, { libraryID: item.libraryID, itemKey: item.key, defaultQuery: clampCodePoints(String(item.getField?.("title") ?? ""), 60) }, { win: e?.target?.ownerDocument?.defaultView ?? null }).catch((err) => env.Zotero.logError(err));
        },
      }],
    }),
  ];
}

// The reader passes annotation keys, not item IDs: it hands annotations over with
// `id = item.key` (`reader.js:1611`) and resolves them the same way (`reader.js:347-356`).
function readerAnnotation(env, reader, key) {
  const att = reader?._item ?? (reader?.itemID ? env.Zotero.Items.get(reader.itemID) : null);
  const ann = att ? env.Zotero.Items.getByLibraryAndKey(att.libraryID, key) : null;
  return ann?.isAnnotation?.() && ann.parentID === att.id ? { ann, att } : null;
}

export function registerReaderAnnotationMenu({ id, env }) {
  const handler = (event) => {
    const annKey = event?.params?.ids?.[0];
    if (typeof annKey !== "string" || !annKey) return;
    event.append({
      label: formatMessageSync(env, "fvoci-menu-cite-annotation"),
      onCommand() {
        const { ann, att } = readerAnnotation(env, event.reader, annKey) ?? {};
        const parent = att?.parentID ? env.Zotero.Items.get(att.parentID) : null;
        if (!ann || !att || att.deleted || !parent || parent.deleted) return;
        void citeTargetOnCard(env, {
          libraryID: parent.libraryID, itemKey: parent.key,
          page: parseAnnotationPage(ann),
          quote: ann.annotationText || undefined,
          defaultQuery: clampCodePoints(String(parent.getField?.("title") ?? ""), 60),
        }).catch((err) => env.Zotero.logError(err));
      },
    });
  };
  env.Zotero.Reader?.registerEventListener?.("createAnnotationContextMenu", handler, id);
  return handler;
}
