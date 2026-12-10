let chromeHandle = null;
let state = null;
const env = () => ({ Zotero, Services, Cc, Ci, fetch, setTimeout });
const attachFtl = (w) => w?.MozXULElement?.insertFTLIfNeeded?.("fvoci.ftl");
const detachFtl = (w) => w?.document?.querySelector('link[href="fvoci.ftl"]')?.remove();

function install() { Zotero.debug("fvoci: installed"); }
function uninstall() { Zotero.debug("fvoci: uninstalled"); }
function onMainWindowLoad({ window }) { attachFtl(window); }
function onMainWindowUnload({ window }) { detachFtl(window); }

async function startup({ id, version, rootURI }) {
  const aom = Cc["@mozilla.org/addons/addon-manager-startup;1"].getService(Ci.amIAddonManagerStartup);
  chromeHandle = aom.registerChrome(Services.io.newURI(`${rootURI}manifest.json`), [
    ["content", "fvoci-zotero", "modules/"],
  ]);
  const credentials = ChromeUtils.importESModule("chrome://fvoci-zotero/content/credentials.mjs");
  const syncMod = ChromeUtils.importESModule("chrome://fvoci-zotero/content/sync.mjs");
  const actions = ChromeUtils.importESModule("chrome://fvoci-zotero/content/actions.mjs");
  const l10n = ChromeUtils.importESModule("chrome://fvoci-zotero/content/l10n.mjs");
  const runtime = { id, version, rootURI, env: env(), credentials, syncMod, actions, l10n };
  Zotero.FvociPlugin = runtime;
  Zotero.ftl?.addResourceIds?.(["fvoci.ftl"]);
  for (const w of Zotero.getMainWindows()) attachFtl(w);
  const paneID = await Zotero.PreferencePanes.register({
    pluginID: id, id: "fvoci-prefpane", label: "fvoci",
    src: `${rootURI}preferences.xhtml`, scripts: [`${rootURI}preferences.js`], stylesheets: [`${rootURI}preferences.css`],
  });
  state = { paneID, menuIDs: actions.registerMenus(runtime), readerHandler: actions.registerReaderAnnotationMenu(runtime) };
  Zotero.debug(`fvoci: started ${version}`);
}

function shutdown() {
  if (state) {
    for (const m of state.menuIDs) Zotero.MenuManager?.unregisterMenu?.(m);
    if (state.readerHandler) Zotero.Reader?.unregisterEventListener?.("createAnnotationContextMenu", state.readerHandler);
    if (state.paneID) Zotero.PreferencePanes?.unregister?.(state.paneID);
    state = null;
  }
  for (const w of Zotero.getMainWindows()) detachFtl(w);
  Zotero.ftl?.removeResourceIds?.(["fvoci.ftl"]);
  delete Zotero.FvociPlugin;
  chromeHandle?.destruct();
  chromeHandle = null;
  Zotero.debug("fvoci: shut down");
}
