(() => {
  const setStatus = (text, isError = false) => {
    const el = document.getElementById("fvoci-status");
    if (!el) return;
    el.textContent = text;
    el.toggleAttribute("data-error", Boolean(isError));
  };

  const setWorkspaces = (select, list, selectedId) => {
    while (select.options.length > 1) select.remove(1);
    for (const ws of list ?? []) {
      const opt = document.createElementNS("http://www.w3.org/1999/xhtml", "option");
      opt.value = ws.id;
      opt.textContent = ws.title || ws.id;
      select.appendChild(opt);
    }
    select.value = selectedId || "";
  };

  window.addEventListener("load", () => {
    const rt = Zotero?.FvociPlugin;
    if (!rt) return;
    const urlInput = document.getElementById("fvoci-server-url");
    const tokenInput = document.getElementById("fvoci-device-token");
    const wsSelect = document.getElementById("fvoci-workspace-id");
    const connectBtn = document.getElementById("fvoci-connect-btn");
    const syncBtn = document.getElementById("fvoci-sync-btn");
    const disconnectBtn = document.getElementById("fvoci-disconnect-btn");
    urlInput.value = rt.credentials.getSavedServerUrl(rt.env);
    wsSelect.value = rt.credentials.getSavedWorkspaceId(rt.env);

    connectBtn.addEventListener("click", async () => {
      connectBtn.disabled = true;
      setStatus("");
      try {
        const saved = await rt.credentials.saveConnection(rt.env, {
          serverUrl: urlInput.value, token: tokenInput.value, workspaceId: wsSelect.value,
        });
        const client = await rt.syncMod.buildClientFromStored(rt.env);
        const wsResp = await client.listWorkspaces();
        const selectedWs = saved.workspaceId || (wsResp.workspaces?.length === 1 ? wsResp.workspaces[0].id : "");
        setWorkspaces(wsSelect, wsResp.workspaces, selectedWs);
        tokenInput.value = "";
        setStatus(`Connected to ${saved.serverUrl}`);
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
        setStatus(`Synced ${res.upsertedItems} items, ${res.upsertedAnnotations} annotations`);
      } catch (err) {
        setStatus(err instanceof Error ? err.message : String(err), true);
      } finally {
        syncBtn.disabled = false;
      }
    });

    disconnectBtn.addEventListener("click", async () => {
      disconnectBtn.disabled = true;
      try {
        await rt.credentials.clearConnection(rt.env);
        urlInput.value = "";
        tokenInput.value = "";
        setWorkspaces(wsSelect, [], "");
        setStatus("Disconnected.");
      } catch (err) {
        rt.env.Zotero.logError(err);
        setStatus(err instanceof Error ? err.message : String(err), true);
      } finally {
        disconnectBtn.disabled = false;
      }
    });
  });
})();
