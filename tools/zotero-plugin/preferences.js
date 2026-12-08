(() => {
  let initialized = false;

  const setStatus = (text, isError = false) => {
    const el = document.getElementById("fvoci-status");
    if (!el) return;
    el.textContent = text;
    el.toggleAttribute("data-error", Boolean(isError));
  };

  const setWorkspaces = (select, list, selectedId) => {
    while (select.options.length > 1) select.remove(1);
    const items = Array.isArray(list) ? list : [];
    for (const ws of items) {
      const opt = document.createElementNS("http://www.w3.org/1999/xhtml", "option");
      opt.value = ws.id;
      opt.textContent = ws.title || ws.id;
      select.appendChild(opt);
    }
    if (selectedId && !items.some((ws) => ws.id === selectedId)) {
      const opt = document.createElementNS("http://www.w3.org/1999/xhtml", "option");
      opt.value = selectedId;
      opt.textContent = selectedId;
      select.appendChild(opt);
    }
    select.value = selectedId || "";
  };

  const formatMsg = (rt, id, args) =>
    (rt.l10n?.formatMessage ? rt.l10n.formatMessage(rt.env, id, args, window) : Promise.resolve(id));

  const init = () => {
    if (initialized) return;
    const rt = Zotero?.FvociPlugin;
    const urlInput = document.getElementById("fvoci-server-url");
    if (!rt || !urlInput) return;
    initialized = true;

    const tokenInput = document.getElementById("fvoci-device-token");
    const wsSelect = document.getElementById("fvoci-workspace-id");
    const connectBtn = document.getElementById("fvoci-connect-btn");
    const syncBtn = document.getElementById("fvoci-sync-btn");
    const disconnectBtn = document.getElementById("fvoci-disconnect-btn");
    const savedUrl = rt.credentials.getSavedServerUrl(rt.env);
    const savedWs = rt.credentials.getSavedWorkspaceId(rt.env);
    let wsLoadEpoch = 0;
    urlInput.value = savedUrl;
    setWorkspaces(wsSelect, [], savedWs);

    if (savedUrl) {
      const epoch = ++wsLoadEpoch;
      void (async () => {
        try {
          const token = await rt.credentials.loadStoredToken(rt.env, savedUrl);
          if (!token || epoch !== wsLoadEpoch) return;
          const client = rt.syncMod.createClient(rt.env, { serverUrl: savedUrl, token });
          const wsResp = await client.listWorkspaces();
          if (epoch !== wsLoadEpoch) return;
          const currentSavedWs = rt.credentials.getSavedWorkspaceId(rt.env);
          setWorkspaces(wsSelect, wsResp?.workspaces, currentSavedWs);
        } catch (err) {
          rt.env.Zotero.logError(err);
        }
      })();
    }

    wsSelect.addEventListener("change", async () => {
      wsLoadEpoch += 1;
      try {
        await rt.credentials.updateSelectedWorkspace(rt.env, wsSelect.value);
        setStatus(await formatMsg(rt, "fvoci-status-workspace-updated"));
      } catch (err) {
        rt.env.Zotero.logError(err);
        setStatus(err instanceof Error ? err.message : String(err), true);
      }
    });

    connectBtn.addEventListener("click", async () => {
      connectBtn.disabled = true;
      setStatus("");
      try {
        const parsed = rt.credentials.parseServerUrl(urlInput.value);
        const validToken = rt.credentials.parseDeviceToken(tokenInput.value);
        const probeClient = rt.syncMod.createClient(rt.env, {
          serverUrl: parsed.serverUrl,
          token: validToken,
        });
        const wsResp = await probeClient.listWorkspaces();
        const list = Array.isArray(wsResp?.workspaces) ? wsResp.workspaces : [];
        const currentChoice = wsSelect.value;
        const selectedWs = list.some((w) => w.id === currentChoice)
          ? currentChoice
          : (list.length === 1 ? list[0].id : "");
        const saved = await rt.credentials.saveConnection(rt.env, {
          serverUrl: parsed.serverUrl,
          token: validToken,
          workspaceId: selectedWs,
        });
        wsLoadEpoch += 1;
        setWorkspaces(wsSelect, list, saved.workspaceId);
        tokenInput.value = "";
        setStatus(await formatMsg(rt, "fvoci-status-connected", { serverUrl: saved.serverUrl }));
      } catch (err) {
        rt.env.Zotero.logError(err);
        setStatus(err instanceof Error ? err.message : String(err), true);
      } finally {
        connectBtn.disabled = false;
      }
    });

    syncBtn.addEventListener("click", async () => {
      syncBtn.disabled = true;
      setStatus("");
      try {
        const res = await rt.syncMod.syncLibrary(rt.env);
        setStatus(await formatMsg(rt, "fvoci-status-synced", {
          items: res.upsertedItems,
          annotations: res.upsertedAnnotations,
        }));
      } catch (err) {
        setStatus(err instanceof Error ? err.message : String(err), true);
      } finally {
        syncBtn.disabled = false;
      }
    });

    disconnectBtn.addEventListener("click", async () => {
      disconnectBtn.disabled = true;
      try {
        wsLoadEpoch += 1;
        await rt.credentials.clearConnection(rt.env);
        urlInput.value = "";
        tokenInput.value = "";
        setWorkspaces(wsSelect, [], "");
        setStatus(await formatMsg(rt, "fvoci-status-disconnected"));
      } catch (err) {
        rt.env.Zotero.logError(err);
        setStatus(err instanceof Error ? err.message : String(err), true);
      } finally {
        disconnectBtn.disabled = false;
      }
    });
  };

  if (document.readyState !== "loading" && document.getElementById("fvoci-server-url")) {
    init();
  } else {
    window.addEventListener("load", init, { once: true });
  }
})();
