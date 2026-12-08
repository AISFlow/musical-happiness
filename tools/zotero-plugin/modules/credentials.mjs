export const LOGIN_ORIGIN = "chrome://fvoci-zotero";
export const LOGIN_REALM = "fvoci Library Sync";
export const PREF_SERVER_URL = "extensions.fvoci.serverUrl";
export const PREF_WORKSPACE_ID = "extensions.fvoci.workspaceId";
export const PREF_SHARED_COLLECTIONS = "extensions.fvoci.sharedCollections";
export const PREF_LOCAL_WATERMARKS = "extensions.fvoci.localItemWatermarks";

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

export async function loadStoredToken(env, serverUrl) {
  const url = serverUrl || getSavedServerUrl(env);
  if (!url) return null;
  const logins = await env.Services.logins.searchLoginsAsync({ origin: LOGIN_ORIGIN, httpRealm: LOGIN_REALM });
  return logins.find((e) => e.username === url)?.password ?? null;
}

export async function storeTokenInLoginManager(env, serverUrl, token) {
  const logins = await env.Services.logins.searchLoginsAsync({ origin: LOGIN_ORIGIN, httpRealm: LOGIN_REALM });
  const info = env.Cc["@mozilla.org/login-manager/loginInfo;1"].createInstance(env.Ci.nsILoginInfo);
  info.init(LOGIN_ORIGIN, null, LOGIN_REALM, serverUrl, token, "", "");
  const existing = logins.find((e) => e.username === serverUrl);
  for (const stale of logins) if (stale !== existing) await env.Services.logins.removeLoginAsync(stale);
  if (existing) await env.Services.logins.modifyLoginAsync(existing, info);
  else await env.Services.logins.addLoginAsync(info);
}

export async function configureZoteroWebDav(env, parsed, token, pinnedWsId) {
  const p = env.Zotero.Prefs;
  p.set("sync.storage.enabled", true);
  p.set("sync.storage.protocol", "webdav");
  p.set("sync.storage.scheme", parsed.scheme);
  p.set("sync.storage.url", buildWebDavPrefUrl(parsed, pinnedWsId));
  p.set("sync.storage.username", "fvoci");
  p.set("sync.storage.verified", false);
  await env.Zotero.Sync.Storage.WebDAV.setPassword(token);
}

// The WebDAV root follows the token alone: a workspace-pinned token reaches only
// `/dav/w/{pin}`, and an unpinned one keeps every attachment in the owner's `/dav/personal`,
// where synced library items link to their files. The target workspace never moves it.
export async function saveConnection(env, { serverUrl, token, workspaceId = "", pinnedWorkspaceId = null }) {
  const parsed = parseServerUrl(serverUrl);
  const validToken = parseDeviceToken(token);
  const pin = pinnedWorkspaceId || null;
  const target = pin ?? (workspaceId || "");
  await storeTokenInLoginManager(env, parsed.serverUrl, validToken);
  env.Zotero.Prefs.set(PREF_SERVER_URL, parsed.serverUrl, true);
  env.Zotero.Prefs.set(PREF_WORKSPACE_ID, target, true);
  await configureZoteroWebDav(env, parsed, validToken, pin);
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
  const logins = await env.Services.logins.searchLoginsAsync({ origin: LOGIN_ORIGIN, httpRealm: LOGIN_REALM });
  for (const entry of logins) await env.Services.logins.removeLoginAsync(entry);
  env.Zotero.Prefs.set(PREF_SERVER_URL, "", true);
  env.Zotero.Prefs.set(PREF_WORKSPACE_ID, "", true);
  env.Zotero.Prefs.set(PREF_SHARED_COLLECTIONS, "", true);
  env.Zotero.Prefs.set(PREF_LOCAL_WATERMARKS, "", true);
  const currentDavUrl = String(env.Zotero.Prefs.get("sync.storage.url") ?? "").trim();
  if (webDavUrlMatchesServer(currentDavUrl, prevServerUrl)) {
    env.Zotero.Prefs.set("sync.storage.verified", false);
    env.Zotero.Prefs.set("sync.storage.enabled", false);
    env.Zotero.Prefs.set("sync.storage.url", "");
    await env.Zotero.Sync?.Storage?.WebDAV?.setPassword?.("");
  }
}
