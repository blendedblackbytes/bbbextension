const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const appVer = document.getElementById("app-ver");
const bridgeBadge = document.getElementById("bridge-badge");
const bridgeTxt = document.getElementById("bridge-txt");
const bridgeHint = document.getElementById("bridge-hint");
const btnInstall = document.getElementById("btn-install");
const btnCheck = document.getElementById("btn-check");
const btnCache = document.getElementById("btn-cache");
const btnLayout = document.getElementById("btn-layout");
const prefSyncAbleton = document.getElementById("pref-sync-ableton");
const prefTrigger = document.getElementById("pref-trigger");
const prefEsc = document.getElementById("pref-esc");
const prefCloseAll = document.getElementById("pref-close-all");
const prefUserLib = document.getElementById("pref-userlib");
const btnSaveLib = document.getElementById("btn-save-lib");
const btnFolder = document.getElementById("btn-folder");
const toastEl = document.getElementById("toast");

let config = null;
let toastTimer = null;
let saveInFlight = false;
let saveQueued = false;
let queuedToastMsg = null;

function toast(msg) {
  toastEl.textContent = msg;
  toastEl.classList.add("show");
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => toastEl.classList.remove("show"), 1800);
}

function renderConfig() {
  if (!config) return;
  prefSyncAbleton.checked = config.sync_with_ableton !== false;
  prefTrigger.value = config.trigger || "middle_click";
  prefEsc.checked = Boolean(config.esc_closes_plugin);
  prefCloseAll.value = config.close_all_shortcut || "shift_esc";
  prefUserLib.value = config.ableton_user_library || "";
}

async function save(msg) {
  if (!config) return;
  if (msg) queuedToastMsg = msg;
  if (saveInFlight) {
    saveQueued = true;
    return;
  }
  saveInFlight = true;
  try {
    do {
      saveQueued = false;
      const snapshot = JSON.parse(JSON.stringify(config));
      const toastMsg = queuedToastMsg;
      queuedToastMsg = null;
      try {
        const saved = await invoke("save_config", { newConfig: snapshot });
        if (!saveQueued) {
          config = saved;
          renderConfig();
        }
        if (toastMsg) toast(toastMsg);
      } catch (e) {
        toast(String(e));
      }
    } while (saveQueued);
  } finally {
    saveInFlight = false;
  }
}

async function checkBridge(showMsg = false) {
  try {
    const st = await invoke("get_bridge_status");
    bridgeBadge.classList.remove("ok", "warn", "off");
    if (st.connected) {
      bridgeBadge.classList.add("ok");
      bridgeTxt.textContent = st.live_version ? `Live ${st.live_version}` : "Connected";
      bridgeHint.style.display = "none";
      btnInstall.textContent = st.up_to_date ? "Reinstall" : "Update";
      if (showMsg) toast("Connected");
    } else if (st.installed) {
      bridgeBadge.classList.add("warn");
      bridgeTxt.textContent = "Offline";
      bridgeHint.style.display = "block";
      btnInstall.textContent = st.up_to_date ? "Reinstall" : "Update";
      if (showMsg) toast("Live not responding");
    } else {
      bridgeBadge.classList.add("off");
      bridgeTxt.textContent = "Not Installed";
      bridgeHint.style.display = "block";
      btnInstall.textContent = "Install";
      if (showMsg) toast("Install required");
    }
  } catch (_) {}
}

btnInstall.addEventListener("click", async () => {
  btnInstall.disabled = true;
  try {
    await invoke("install_ableton_bridge");
    await checkBridge(false);
    toast("Installed (Restart Live)");
  } catch (e) {
    toast(String(e));
  } finally {
    btnInstall.disabled = false;
  }
});

btnCheck.addEventListener("click", () => checkBridge(true));

btnCache.addEventListener("click", async () => {
  try {
    const n = await invoke("refresh_bridge_cache");
    toast(`Cache: ${n}`);
  } catch (_) {
    toast("Offline");
  }
});

btnLayout.addEventListener("click", async () => {
  await invoke("hide_settings");
  await invoke("open_layout_mode");
});

prefSyncAbleton.addEventListener("change", () => {
  if (!config) return;
  config.sync_with_ableton = prefSyncAbleton.checked;
  save("Saved");
});

prefTrigger.addEventListener("change", () => {
  if (!config) return;
  config.trigger = prefTrigger.value;
  save("Saved");
});

prefEsc.addEventListener("change", () => {
  if (!config) return;
  config.esc_closes_plugin = prefEsc.checked;
  save("Saved");
});

prefCloseAll.addEventListener("change", () => {
  if (!config) return;
  config.close_all_shortcut = prefCloseAll.value;
  save("Saved");
});

btnSaveLib.addEventListener("click", async () => {
  if (!config) return;
  config.ableton_user_library = prefUserLib.value.trim() || null;
  await save("Saved");
  checkBridge(false);
});

btnFolder.addEventListener("click", () => invoke("open_config_dir"));

window.addEventListener("keydown", (e) => {
  if (e.key === "Escape") invoke("hide_settings");
});

async function init() {
  try {
    const ver = await invoke("get_app_version");
    if (ver && appVer) appVer.textContent = ver;
  } catch (_) {}

  config = await invoke("get_config");
  renderConfig();
  checkBridge(false);

  await listen("config-updated", (e) => {
    if (!saveInFlight && !saveQueued) {
      config = e.payload;
      renderConfig();
    }
  });
}

init();
