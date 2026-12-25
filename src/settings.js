const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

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
  try {
    config = await invoke("save_config", { newConfig: config });
    renderConfig();
    if (msg) toast(msg);
  } catch (e) {
    toast(String(e));
  }
}

async function checkBridge(showMsg = false) {
  try {
    const st = await invoke("get_bridge_status");
    bridgeBadge.classList.remove("ok", "warn", "off");
    if (st.connected) {
      bridgeBadge.classList.add("ok");
      bridgeTxt.textContent = st.live_version ? `Live ${st.live_version}` : "연결됨";
      bridgeHint.style.display = "none";
      btnInstall.textContent = st.up_to_date ? "재설치" : "업데이트";
      if (showMsg) toast("연결됨");
    } else if (st.installed) {
      bridgeBadge.classList.add("warn");
      bridgeTxt.textContent = "미연결";
      bridgeHint.style.display = "block";
      btnInstall.textContent = st.up_to_date ? "재설치" : "업데이트";
      if (showMsg) toast("Live 미응답");
    } else {
      bridgeBadge.classList.add("off");
      bridgeTxt.textContent = "미설치";
      bridgeHint.style.display = "block";
      btnInstall.textContent = "설치";
      if (showMsg) toast("설치 필요");
    }
  } catch (_) {}
}

btnInstall.addEventListener("click", async () => {
  btnInstall.disabled = true;
  try {
    await invoke("install_ableton_bridge");
    await checkBridge(false);
    toast("설치 완료 (Live 재실행)");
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
    toast(`캐시 ${n}개`);
  } catch (_) {
    toast("미연결");
  }
});

btnLayout.addEventListener("click", async () => {
  await invoke("hide_settings");
  await invoke("open_layout_mode");
});

prefSyncAbleton.addEventListener("change", () => {
  config.sync_with_ableton = prefSyncAbleton.checked;
  save("저장됨");
});

prefTrigger.addEventListener("change", () => {
  config.trigger = prefTrigger.value;
  save("저장됨");
});

prefEsc.addEventListener("change", () => {
  config.esc_closes_plugin = prefEsc.checked;
  save("저장됨");
});

prefCloseAll.addEventListener("change", () => {
  config.close_all_shortcut = prefCloseAll.value;
  save("저장됨");
});

btnSaveLib.addEventListener("click", async () => {
  config.ableton_user_library = prefUserLib.value.trim() || null;
  await save("저장됨");
  checkBridge(false);
});

btnFolder.addEventListener("click", () => invoke("open_config_dir"));

window.addEventListener("keydown", (e) => {
  if (e.key === "Escape") invoke("hide_settings");
});

async function init() {
  config = await invoke("get_config");
  renderConfig();
  checkBridge(false);

  await listen("config-updated", (e) => {
    config = e.payload;
    renderConfig();
  });
}

init();
