// A block rather than an IIFE: its `const` and `let` bindings stay out of the Settings
// window that every plugin's pane script shares, and each function is measured on its own.
{
  const XHTML_NS = "http://www.w3.org/1999/xhtml";
  let initialized = false;

  const setStatus = (text, isError = false) => {
    const el = document.getElementById("fvoci-status");
    if (!el) return;
    el.textContent = text;
    el.toggleAttribute("data-error", Boolean(isError));
  };

  const showError = (rt, err) => {
    rt.env.Zotero.logError(err);
    setStatus(err instanceof Error ? err.message : String(err), true);
  };

  const formatMsg = (rt, id, args) =>
    (rt.l10n?.formatMessage ? rt.l10n.formatMessage(rt.env, id, args, window) : Promise.resolve(id));

  // Fluent names an untitled (personal) or unlisted workspace, so no option shows a UUID.
  const addOption = (select, value, title, l10nId) => {
    const opt = document.createElementNS(XHTML_NS, "option");
    opt.value = value;
    if (title) opt.textContent = title;
    else opt.setAttribute("data-l10n-id", l10nId);
    select.appendChild(opt);
  };

  const setWorkspaces = (select, list, selectedId) => {
    while (select.options.length > 1) select.remove(1);
    for (const ws of list) addOption(select, ws.id, ws.title, "fvoci-prompt-personal-space");
    if (selectedId && !list.some((ws) => ws.id === selectedId)) {
      addOption(select, selectedId, "", "fvoci-prefs-workspace-saved");
    }
    select.value = selectedId || "";
  };

  // A workspace-pinned token fixes its WebDAV root and the target workspace, and the server
  // refuses it owner-wide Sync Now; the note stays until an unpinned token connects.
  const showPin = (ui, pinnedWorkspaceId) => {
    ui.pinned = Boolean(pinnedWorkspaceId);
    ui.wsSelect.disabled = ui.pinned;
    ui.syncBtn.disabled = ui.pinned;
    ui.pinNote.hidden = !ui.pinned;
  };

  const loadSavedWorkspaces = (rt, ui, savedUrl) => {
    const epoch = ++ui.epoch;
    void (async () => {
      try {
        const token = await rt.credentials.loadStoredToken(rt.env, savedUrl);
        if (!token || epoch !== ui.epoch) return;
        const resp = await rt.syncMod.createClient(rt.env, { serverUrl: savedUrl, token }).listWorkspaces();
        if (epoch !== ui.epoch) return;
        setWorkspaces(ui.wsSelect, resp.workspaces, rt.credentials.getSavedWorkspaceId(rt.env));
        showPin(ui, resp.pinnedWorkspaceId);
      } catch (err) {
        rt.env.Zotero.logError(err);
      }
    })();
  };

  // Validates the token against the server before anything is saved; the target workspace
  // is kept only when it is still listed, and never guessed from a one-workspace list.
  const connect = async (rt, ui) => {
    const parsed = rt.credentials.parseServerUrl(ui.urlInput.value);
    const token = rt.credentials.parseDeviceToken(ui.tokenInput.value);
    const resp = await rt.syncMod.createClient(rt.env, { serverUrl: parsed.serverUrl, token }).listWorkspaces();
    const choice = ui.wsSelect.value;
    const saved = await rt.credentials.saveConnection(rt.env, {
      serverUrl: parsed.serverUrl,
      token,
      workspaceId: resp.workspaces.some((w) => w.id === choice) ? choice : "",
      pinnedWorkspaceId: resp.pinnedWorkspaceId,
    });
    ui.epoch += 1;
    setWorkspaces(ui.wsSelect, resp.workspaces, saved.workspaceId);
    showPin(ui, saved.pinnedWorkspaceId);
    ui.tokenInput.value = "";
    return formatMsg(rt, "fvoci-status-connected", { serverUrl: saved.serverUrl });
  };

  const sync = async (rt) => {
    const res = await rt.syncMod.syncLibrary(rt.env);
    return formatMsg(rt, "fvoci-status-synced", { items: res.upsertedItems, annotations: res.upsertedAnnotations });
  };

  const disconnect = async (rt, ui) => {
    ui.epoch += 1;
    await rt.credentials.clearConnection(rt.env);
    ui.urlInput.value = "";
    ui.tokenInput.value = "";
    setWorkspaces(ui.wsSelect, [], "");
    showPin(ui, null);
    return formatMsg(rt, "fvoci-status-disconnected");
  };

  const bindButton = (rt, ui, button, action) => {
    button.addEventListener("click", async () => {
      button.disabled = true;
      setStatus("");
      try {
        setStatus(await action());
      } catch (err) {
        showError(rt, err);
      } finally {
        button.disabled = button === ui.syncBtn && ui.pinned;
      }
    });
  };

  const init = () => {
    if (initialized) return;
    const rt = Zotero?.FvociPlugin;
    const urlInput = document.getElementById("fvoci-server-url");
    if (!rt || !urlInput) return;
    initialized = true;
    const byId = (id) => document.getElementById(id);
    const ui = {
      urlInput,
      tokenInput: byId("fvoci-device-token"),
      wsSelect: byId("fvoci-workspace-id"),
      syncBtn: byId("fvoci-sync-btn"),
      pinNote: byId("fvoci-pin-note"),
      epoch: 0,
      pinned: false,
    };
    const savedUrl = rt.credentials.getSavedServerUrl(rt.env);
    urlInput.value = savedUrl;
    setWorkspaces(ui.wsSelect, [], rt.credentials.getSavedWorkspaceId(rt.env));
    if (savedUrl) loadSavedWorkspaces(rt, ui, savedUrl);
    ui.wsSelect.addEventListener("change", async () => {
      ui.epoch += 1;
      try {
        rt.credentials.updateSelectedWorkspace(rt.env, ui.wsSelect.value);
        setStatus(await formatMsg(rt, "fvoci-status-workspace-updated"));
      } catch (err) {
        showError(rt, err);
      }
    });
    bindButton(rt, ui, byId("fvoci-connect-btn"), () => connect(rt, ui));
    bindButton(rt, ui, ui.syncBtn, () => sync(rt));
    bindButton(rt, ui, byId("fvoci-disconnect-btn"), () => disconnect(rt, ui));
  };

  if (document.readyState !== "loading" && document.getElementById("fvoci-server-url")) {
    init();
  } else {
    window.addEventListener("load", init, { once: true });
  }
}
