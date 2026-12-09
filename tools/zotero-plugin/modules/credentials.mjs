import { dropSyncRecord } from "./syncRecord.mjs";

export const LOGIN_ORIGIN = "chrome://fvoci-zotero";
export const LOGIN_REALM = "fvoci Library Sync";
export const PREF_SERVER_URL = "extensions.fvoci.serverUrl";
export const PREF_WORKSPACE_ID = "extensions.fvoci.workspaceId";
export const PREF_SHARED_COLLECTIONS = "extensions.fvoci.sharedCollections";
// Changes on every Connect, so the next sync sends the whole library once (`syncRecord.mjs`).
export const PREF_SYNC_EPOCH = "extensions.fvoci.syncEpoch";

const TOKEN_PREFIX = "fvoci_dav_";
const isLoopback = (h) => h === "localhost" || h === "127.0.0.1" || h === "[::1]";

export function parseServerUrl(raw) {
  const trimmed = String(raw ?? "").trim();
  if (!trimmed) throw new Error("Server URL is required");
  const u = new URL(trimmed);
  if (u.protocol !== "https:" && !(u.protocol === "http:" && isLoopback(u.hostname))) {
    throw new Error("Server URL must use HTTPS (HTTP allowed only for localhost)");
  }
  if (u.username || u.password || u.search || u.hash) {
    throw new Error("Server URL must not contain credentials, query, or fragment");
  }
  const basePath = u.pathname.replace(/\/+$/, "");
  return { origin: u.origin, scheme: u.protocol.slice(0, -1), host: u.host, basePath, serverUrl: `${u.origin}${basePath}` };
}

export function parseDeviceToken(raw) {
  const token = String(raw ?? "").trim();
  if (!token.startsWith(TOKEN_PREFIX) || token.length <= TOKEN_PREFIX.length) {
    throw new Error("Device token must start with fvoci_dav_");
  }
  for (let i = 0; i < token.length; i += 1) {
    const c = token.charCodeAt(i);
    if (c <= 0x20 || c >= 0x7f) throw new Error("Device token contains invalid characters");
  }
  return token;
}

export function buildWebDavPrefUrl(parsed, workspaceId) {
  const root = workspaceId ? `/dav/w/${encodeURIComponent(workspaceId)}` : "/dav/personal";
  return `${parsed.host}${parsed.basePath}${root}`;
}

export const getSavedServerUrl = (env) => String(env.Zotero.Prefs.get(PREF_SERVER_URL, true) ?? "").trim();
export const getSavedWorkspaceId = (env) => String(env.Zotero.Prefs.get(PREF_WORKSPACE_ID, true) ?? "").trim();
export const getSyncEpoch = (env) => String(env.Zotero.Prefs.get(PREF_SYNC_EPOCH, true) ?? "");
const newSyncEpoch = () => `${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 10)}`;

const searchLogins = (env) => env.Services.logins.searchLoginsAsync({ origin: LOGIN_ORIGIN, httpRealm: LOGIN_REALM });

// Gecko 140 ESR, which Zotero 10 runs on, has only the synchronous `removeLogin` and
// `modifyLogin` (`nsILoginManager.idl@esr140:83,104`); later Gecko has only the async pair.
async function removeLogin(env, login) {
  const lm = env.Services.logins;
  if (typeof lm.removeLoginAsync === "function") await lm.removeLoginAsync(login);
  else lm.removeLogin(login);
}

async function modifyLogin(env, oldLogin, newLogin) {
  const lm = env.Services.logins;
  if (typeof lm.modifyLoginAsync === "function") await lm.modifyLoginAsync(oldLogin, newLogin);
  else lm.modifyLogin(oldLogin, newLogin);
}

export async function loadStoredToken(env, serverUrl) {
  const url = serverUrl || getSavedServerUrl(env);
  if (!url) return null;
  const logins = await searchLogins(env);
  return logins.find((e) => e.username === url)?.password ?? null;
}

export async function storeTokenInLoginManager(env, serverUrl, token) {
  const logins = await searchLogins(env);
  const info = env.Cc["@mozilla.org/login-manager/loginInfo;1"].createInstance(env.Ci.nsILoginInfo);
  info.init(LOGIN_ORIGIN, null, LOGIN_REALM, serverUrl, token, "", "");
  const existing = logins.find((e) => e.username === serverUrl);
  if (existing) await modifyLogin(env, existing, info);
  else await env.Services.logins.addLoginAsync(info);
}

async function removeLoginsExcept(env, serverUrl) {
  for (const stale of await searchLogins(env)) {
    if (stale.username !== serverUrl) await removeLogin(env, stale);
  }
}

const WEBDAV_PREFS = ["enabled", "protocol", "scheme", "url", "username", "verified"].map((k) => `sync.storage.${k}`);

function snapshotPrefs(env, names) {
  const saved = names.map((n) => [n, env.Zotero.Prefs.get(n)]);
  return () => {
    for (const [n, v] of saved) if (v !== undefined) env.Zotero.Prefs.set(n, v);
  };
}

// Zotero 10 has no `Zotero.Sync.Storage.WebDAV`: the instance is the controller the sync runner
// hands out (`syncRunner.js:840`). Like Zotero's own pane (`preferences_account.jsx:771-787`),
// a new storage server re-checks every attachment, and the cached controller is replaced so it
// forgets the old root and credentials before it stores the password.
async function setWebDavPassword(env, password) {
  const runner = env.Zotero.Sync.Runner;
  runner.getStorageController("webdav").clearCachedCredentials();
  runner.resetStorageController("webdav");
  await runner.getStorageController("webdav").setPassword(password);
}

export async function configureZoteroWebDav(env, parsed, token, pinnedWsId) {
  const p = env.Zotero.Prefs;
  const url = buildWebDavPrefUrl(parsed, pinnedWsId);
  const moved = p.get("sync.storage.protocol") !== "webdav" || p.get("sync.storage.url") !== url;
  p.set("sync.storage.enabled", true);
  p.set("sync.storage.protocol", "webdav");
  p.set("sync.storage.scheme", parsed.scheme);
  p.set("sync.storage.url", url);
  p.set("sync.storage.username", "fvoci");
  p.set("sync.storage.verified", false);
  if (moved) await env.Zotero.Sync.Storage.Local.resetAllSyncStates(env.Zotero.Libraries.userLibraryID);
  await setWebDavPassword(env, token);
}

// The WebDAV root follows the token alone: a workspace-pinned token reaches only
// `/dav/w/{pin}`, and an unpinned one keeps every attachment in the owner's `/dav/personal`,
// where synced library items link to their files. The target workspace never moves it.
// Nothing of the saved connection changes until Zotero has taken the WebDAV password: a
// failure puts the storage prefs back and leaves the old server's login in place.
export async function saveConnection(env, { serverUrl, token, workspaceId = "", pinnedWorkspaceId = null }) {
  const parsed = parseServerUrl(serverUrl);
  const validToken = parseDeviceToken(token);
  const pin = pinnedWorkspaceId || null;
  const target = pin ?? (workspaceId || "");
  await storeTokenInLoginManager(env, parsed.serverUrl, validToken);
  const restore = snapshotPrefs(env, WEBDAV_PREFS);
  try {
    await configureZoteroWebDav(env, parsed, validToken, pin);
  } catch (err) {
    restore();
    throw err;
  }
  // Which collections were shared means nothing on another server.
  if (getSavedServerUrl(env) !== parsed.serverUrl) env.Zotero.Prefs.set(PREF_SHARED_COLLECTIONS, "[]", true);
  env.Zotero.Prefs.set(PREF_SERVER_URL, parsed.serverUrl, true);
  env.Zotero.Prefs.set(PREF_WORKSPACE_ID, target, true);
  env.Zotero.Prefs.set(PREF_SYNC_EPOCH, newSyncEpoch(), true);
  await removeLoginsExcept(env, parsed.serverUrl);
  return { serverUrl: parsed.serverUrl, token: validToken, workspaceId: target, pinnedWorkspaceId: pin };
}

// Sets the target workspace for sharing collections and citing on cards, and nothing else.
export function updateSelectedWorkspace(env, workspaceId) {
  const nextWs = String(workspaceId ?? "").trim();
  env.Zotero.Prefs.set(PREF_WORKSPACE_ID, nextWs, true);
  return nextWs;
}

function webDavUrlMatchesServer(currentDavUrl, savedServerUrl) {
  if (!currentDavUrl) return true;
  if (!savedServerUrl) return false;
  try {
    const parsed = parseServerUrl(savedServerUrl);
    return currentDavUrl.startsWith(`${parsed.host}${parsed.basePath}/dav/`);
  } catch {
    return false;
  }
}

export async function clearConnection(env) {
  const prevServerUrl = getSavedServerUrl(env);
  for (const entry of await searchLogins(env)) await removeLogin(env, entry);
  env.Zotero.Prefs.set(PREF_SERVER_URL, "", true);
  env.Zotero.Prefs.set(PREF_WORKSPACE_ID, "", true);
  env.Zotero.Prefs.set(PREF_SHARED_COLLECTIONS, "", true);
  env.Zotero.Prefs.set(PREF_SYNC_EPOCH, "", true);
  // A record left behind is harmless: the next Connect's epoch makes everything go out again.
  await dropSyncRecord(env).catch((err) => env.Zotero.logError(err));
  const currentDavUrl = String(env.Zotero.Prefs.get("sync.storage.url") ?? "").trim();
  if (webDavUrlMatchesServer(currentDavUrl, prevServerUrl)) {
    env.Zotero.Prefs.set("sync.storage.verified", false);
    env.Zotero.Prefs.set("sync.storage.enabled", false);
    env.Zotero.Prefs.set("sync.storage.url", "");
    await setWebDavPassword(env, "");
  }
}
