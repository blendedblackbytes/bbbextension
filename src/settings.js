const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const MAX_ITEMS = 12;
const PALETTE = [
  "#e4e4e7", // Default
  "#f87171", // Red
  "#fb923c", // Orange
  "#facc15", // Yellow
  "#4ade80", // Green
  "#60a5fa", // Blue
  "#c084fc", // Purple
  "#94a3b8", // Grey
];

const STOCK_DEVICES = [
  { label: "Utility", query: "Utility", color: "#fb923c" },
  { label: "EQ Eight", query: "EQ Eight", color: "#4ade80" },
  { label: "Compressor", query: "Compressor", color: "#60a5fa" },
  { label: "Glue Comp", query: "Glue Compressor", color: "#60a5fa" },
  { label: "Auto Filter", query: "Auto Filter", color: "#4ade80" },
  { label: "Saturator", query: "Saturator", color: "#60a5fa" },
  { label: "Reverb", query: "Reverb", color: "#c084fc" },
  { label: "Delay", query: "Delay", color: "#c084fc" },
];

let config = {
  trigger: "middle_click",
  esc_closes_plugin: true,
  search_delay_ms: 350,
  ableton_user_library: null,
  items: [],
};

let selectedColor = PALETTE[0];
let scannedPlugins = [];
let collapsedVendors = new Set();
let allCollapsed = false;
let collectionsReport = null;
let selectedColorTag = "all";
let toastTimer = null;

const slotCounter = document.getElementById("slot-counter");
const menuList = document.getElementById("menu-list");
const addForm = document.getElementById("add-form");
const inputQuery = document.getElementById("input-query");
const inputLabel = document.getElementById("input-label");
const inputIndex = document.getElementById("input-index");
const btnAddSubmit = document.getElementById("btn-add-submit");
const colorPicker = document.getElementById("color-picker");
const stockChips = document.getElementById("stock-chips");
const scannedList = document.getElementById("scanned-list");
const scanFilter = document.getElementById("scan-filter");
const scanCount = document.getElementById("scan-count");
const btnScan = document.getElementById("btn-scan");
const btnToggleVendors = document.getElementById("btn-toggle-vendors");
const btnOpenFolder = document.getElementById("btn-open-folder");
const colorFilter = document.getElementById("color-filter");
const btnLoadColors = document.getElementById("btn-load-colors");
const colorChips = document.getElementById("color-chips");
const colorMeta = document.getElementById("color-meta");
const colorItemsList = document.getElementById("color-items-list");
const prefTrigger = document.getElementById("pref-trigger");
const prefEsc = document.getElementById("pref-esc");
const prefDelay = document.getElementById("pref-delay");
const prefDelayVal = document.getElementById("pref-delay-val");
const prefUserLib = document.getElementById("pref-userlib");
const btnSaveUserLib = document.getElementById("btn-save-userlib");
const toastEl = document.getElementById("toast");

function showToast(msg) {
  toastEl.textContent = msg;
  toastEl.classList.add("show");
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => toastEl.classList.remove("show"), 1900);
}

async function persistConfig(msg) {
  try {
    config = await invoke("save_config", { newConfig: config });
    renderAll();
    if (msg) showToast(msg);
  } catch (err) {
    showToast(String(err));
  }
}

function addPluginItem({ label, search_query, result_index = 1, color = selectedColor }) {
  if (config.items.length >= MAX_ITEMS) {
    showToast(`최대 ${MAX_ITEMS}개까지만 등록할 수 있습니다.`);
    return;
  }
  const cleanQuery = search_query.trim();
  if (!cleanQuery) return;
  const cleanLabel = (label && label.trim()) ? label.trim() : cleanQuery;
  config.items.push({
    label: cleanLabel,
    search_query: cleanQuery,
    result_index: Number(result_index) || 1,
    color: color || selectedColor,
  });
  persistConfig(`'${cleanLabel}' 추가됨`);
}

function renderColorPicker() {
  colorPicker.innerHTML = "";
  PALETTE.forEach((hex) => {
    const sw = document.createElement("div");
    sw.className = "color-swatch" + (hex === selectedColor ? " selected" : "");
    sw.style.background = hex;
    sw.addEventListener("click", () => {
      selectedColor = hex;
      renderColorPicker();
    });
    colorPicker.appendChild(sw);
  });
}

function renderStockChips() {
  stockChips.innerHTML = "";
  STOCK_DEVICES.forEach((dev) => {
    const btn = document.createElement("button");
    btn.className = "chip";
    btn.textContent = `+ ${dev.label}`;
    btn.addEventListener("click", () => {
      addPluginItem({
        label: dev.label,
        search_query: dev.query,
        result_index: 1,
        color: dev.color,
      });
    });
    stockChips.appendChild(btn);
  });
}

function renderMenuList() {
  const count = config.items.length;
  slotCounter.textContent = `${count} / ${MAX_ITEMS}`;
  btnAddSubmit.disabled = count >= MAX_ITEMS;

  menuList.innerHTML = "";
  if (count === 0) {
    menuList.innerHTML =
      `<div class="empty-msg">아직 등록된 플러그인이 없습니다.<br/>위 입력창, <b>회사별 스캔</b>, 또는 <b>컬러 태그</b> 탭에서 등록해 보세요.</div>`;
    return;
  }

  config.items.forEach((item, idx) => {
    const row = document.createElement("div");
    row.className = "menu-item";

    const dot = document.createElement("span");
    dot.className = "item-dot";
    dot.style.background = item.color || "#e4e4e7";

    const info = document.createElement("div");
    info.className = "item-info";
    info.innerHTML = `
      <div class="item-title">${escapeHtml(item.label)}</div>
      <div class="item-query">검색어: ${escapeHtml(item.search_query)}</div>
    `;

    const idxSel = document.createElement("select");
    idxSel.className = "idx-select";
    idxSel.title = "Ableton 검색 결과 순번";
    for (let n = 1; n <= 5; n++) {
      const opt = document.createElement("option");
      opt.value = String(n);
      opt.textContent = `#${n}`;
      if ((item.result_index || 1) === n) opt.selected = true;
      idxSel.appendChild(opt);
    }
    idxSel.addEventListener("change", () => {
      config.items[idx].result_index = Number(idxSel.value);
      persistConfig(`결과 순번 #${idxSel.value}로 변경`);
    });

    const actions = document.createElement("div");
    actions.className = "item-actions";

    const btnUp = document.createElement("button");
    btnUp.className = "icon-btn";
    btnUp.textContent = "↑";
    btnUp.disabled = idx === 0;
    btnUp.addEventListener("click", () => {
      if (idx === 0) return;
      [config.items[idx - 1], config.items[idx]] = [config.items[idx], config.items[idx - 1]];
      persistConfig();
    });

    const btnDown = document.createElement("button");
    btnDown.className = "icon-btn";
    btnDown.textContent = "↓";
    btnDown.disabled = idx === count - 1;
    btnDown.addEventListener("click", () => {
      if (idx === count - 1) return;
      [config.items[idx + 1], config.items[idx]] = [config.items[idx], config.items[idx + 1]];
      persistConfig();
    });

    const btnDel = document.createElement("button");
    btnDel.className = "icon-btn del";
    btnDel.textContent = "×";
    btnDel.addEventListener("click", () => {
      const removed = config.items.splice(idx, 1)[0];
      persistConfig(`'${removed.label}' 삭제됨`);
    });

    actions.append(btnUp, btnDown, btnDel);
    row.append(dot, info, idxSel, actions);
    menuList.appendChild(row);
  });
}

function renderScannedList() {
  const kw = scanFilter.value.trim().toLowerCase();
  const filtered = scannedPlugins.filter((p) =>
    p.name.toLowerCase().includes(kw) ||
    p.vendor.toLowerCase().includes(kw) ||
    p.format.toLowerCase().includes(kw)
  );

  btnToggleVendors.style.display = scannedPlugins.length ? "inline-block" : "none";
  scannedList.innerHTML = "";

  if (scannedPlugins.length === 0) {
    scanCount.textContent = "";
    scannedList.innerHTML =
      `<div class="empty-msg">위 <b>내 PC 스캔</b> 버튼을 누르면 Ableton처럼 회사별로 정리된 VST3/AU/VST2 목록을 불러옵니다.</div>`;
    return;
  }
  if (filtered.length === 0) {
    scanCount.textContent = "(0개)";
    scannedList.innerHTML = `<div class="empty-msg">일치하는 플러그인이 없습니다.</div>`;
    return;
  }

  // Group by vendor
  const byVendor = new Map();
  filtered.forEach((p) => {
    const v = p.vendor || "기타 (Other)";
    if (!byVendor.has(v)) byVendor.set(v, []);
    byVendor.get(v).push(p);
  });

  scanCount.textContent = `(${byVendor.size}개 회사 · ${filtered.length}개)`;

  byVendor.forEach((plugins, vendor) => {
    const group = document.createElement("div");
    const isCollapsed = !kw && collapsedVendors.has(vendor);
    group.className = "vendor-group" + (isCollapsed ? " collapsed" : "");

    const header = document.createElement("button");
    header.className = "vendor-header";
    header.innerHTML = `
      <span>${escapeHtml(vendor)}</span>
      <span class="vendor-meta"><span>${plugins.length}</span><span>${isCollapsed ? "▸" : "▾"}</span></span>
    `;
    header.addEventListener("click", () => {
      if (collapsedVendors.has(vendor)) collapsedVendors.delete(vendor);
      else collapsedVendors.add(vendor);
      renderScannedList();
    });

    const body = document.createElement("div");
    body.className = "vendor-body";

    plugins.forEach((p) => {
      const row = document.createElement("div");
      row.className = "scanned-row";

      const left = document.createElement("div");
      left.className = "scanned-left";

      if (p.color_hex) {
        const dot = document.createElement("span");
        dot.className = "item-dot";
        dot.style.background = p.color_hex;
        dot.title = `Ableton 태그: ${p.collection_name || ""}`;
        left.appendChild(dot);
      }

      const nameEl = document.createElement("span");
      nameEl.className = "scanned-name";
      nameEl.textContent = p.name;
      left.appendChild(nameEl);

      const fmtEl = document.createElement("span");
      fmtEl.className = "badge-fmt";
      fmtEl.textContent = p.format;
      left.appendChild(fmtEl);

      const btn = document.createElement("button");
      btn.className = "btn-mini-add";
      btn.textContent = "+ 등록";
      btn.addEventListener("click", () => {
        addPluginItem({
          label: p.name,
          search_query: p.name,
          result_index: 1,
          color: p.color_hex || selectedColor,
        });
      });

      row.append(left, btn);
      body.appendChild(row);
    });

    group.append(header, body);
    scannedList.appendChild(group);
  });
}

function renderColorCollections() {
  colorChips.innerHTML = "";
  colorItemsList.innerHTML = "";

  if (!collectionsReport) {
    colorMeta.textContent = "";
    colorItemsList.innerHTML =
      `<div class="empty-msg"><b>컬러 태그 불러오기</b>를 누르면 Ableton의 7색 Collections에 등록해둔 플러그인·디바이스를 색상 그대로 가져옵니다.</div>`;
    return;
  }

  const totalItems = collectionsReport.collections.reduce((acc, g) => acc + g.items.length, 0);
  colorMeta.textContent = collectionsReport.user_library_path
    ? `User Library: ${collectionsReport.user_library_path} (XMP ${collectionsReport.xmp_files_read}개 읽음 · 총 ${totalItems}개)`
    : "Ableton User Library를 찾지 못했습니다. [동작 설정] 탭에서 경로를 직접 지정해 주세요.";

  // "All" chip
  const allChip = document.createElement("button");
  allChip.className = "color-chip" + (selectedColorTag === "all" ? " active" : "");
  allChip.textContent = `전체 (${totalItems})`;
  allChip.addEventListener("click", () => {
    selectedColorTag = "all";
    renderColorCollections();
  });
  colorChips.appendChild(allChip);

  collectionsReport.collections.forEach((col) => {
    const chip = document.createElement("button");
    chip.className = "color-chip" + (selectedColorTag === col.color_index ? " active" : "");
    chip.innerHTML = `<span class="color-chip-dot" style="background:${col.hex}"></span>${escapeHtml(col.name)} (${col.items.length})`;
    chip.addEventListener("click", () => {
      selectedColorTag = col.color_index;
      renderColorCollections();
    });
    colorChips.appendChild(chip);
  });

  const kw = colorFilter.value.trim().toLowerCase();
  const visibleGroups = selectedColorTag === "all"
    ? collectionsReport.collections
    : collectionsReport.collections.filter((g) => g.color_index === selectedColorTag);

  const items = [];
  visibleGroups.forEach((g) => {
    g.items.forEach((it) => {
      if (!kw || it.name.toLowerCase().includes(kw) || g.name.toLowerCase().includes(kw)) {
        items.push({ ...it, collectionName: g.name });
      }
    });
  });

  if (items.length === 0) {
    colorItemsList.innerHTML =
      `<div class="empty-msg">표시할 컬러 태그 항목이 없습니다.<br/>(Ableton에서 플러그인을 1~7번 컬러 태그에 지정했는지, User Library 경로가 맞는지 확인해 주세요.)</div>`;
    return;
  }

  items.slice(0, 200).forEach((it) => {
    const row = document.createElement("div");
    row.className = "scanned-row";

    const left = document.createElement("div");
    left.className = "scanned-left";

    const dot = document.createElement("span");
    dot.className = "item-dot";
    dot.style.background = it.color_hex;
    left.appendChild(dot);

    const nameEl = document.createElement("span");
    nameEl.className = "scanned-name";
    nameEl.textContent = it.name;
    left.appendChild(nameEl);

    const fmtEl = document.createElement("span");
    fmtEl.className = "badge-fmt";
    fmtEl.textContent = it.kind;
    left.appendChild(fmtEl);

    const btn = document.createElement("button");
    btn.className = "btn-mini-add";
    btn.textContent = "+ 등록";
    btn.addEventListener("click", () => {
      addPluginItem({
        label: it.name,
        search_query: it.search_query,
        result_index: 1,
        color: it.color_hex,
      });
    });

    row.append(left, btn);
    colorItemsList.appendChild(row);
  });
}

function renderPrefs() {
  prefTrigger.value = config.trigger || "middle_click";
  prefEsc.checked = Boolean(config.esc_closes_plugin);
  prefDelay.value = config.search_delay_ms || 350;
  prefDelayVal.textContent = `${prefDelay.value}ms`;
  prefUserLib.value = config.ableton_user_library || "";
}

function renderAll() {
  renderMenuList();
  renderPrefs();
}

function escapeHtml(s) {
  return String(s)
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");
}

// Event bindings
addForm.addEventListener("submit", (e) => {
  e.preventDefault();
  addPluginItem({
    label: inputLabel.value,
    search_query: inputQuery.value,
    result_index: Number(inputIndex.value),
    color: selectedColor,
  });
  inputQuery.value = "";
  inputLabel.value = "";
  inputIndex.value = "1";
  inputQuery.focus();
});

btnScan.addEventListener("click", async () => {
  btnScan.disabled = true;
  btnScan.textContent = "스캔 중...";
  try {
    scannedPlugins = await invoke("scan_installed_plugins");
    collapsedVendors.clear();
    allCollapsed = false;
    renderScannedList();
    showToast(`${scannedPlugins.length}개 플러그인 회사별 분류 완료`);
  } catch (e) {
    showToast("스캔 실패");
  } finally {
    btnScan.disabled = false;
    btnScan.textContent = "내 PC 스캔";
  }
});

btnToggleVendors.addEventListener("click", () => {
  allCollapsed = !allCollapsed;
  collapsedVendors.clear();
  if (allCollapsed) {
    scannedPlugins.forEach((p) => collapsedVendors.add(p.vendor || "기타 (Other)"));
  }
  renderScannedList();
});

btnLoadColors.addEventListener("click", async () => {
  btnLoadColors.disabled = true;
  btnLoadColors.textContent = "불러오는 중...";
  try {
    collectionsReport = await invoke("scan_ableton_collections", {
      customPath: config.ableton_user_library || null,
    });
    selectedColorTag = "all";
    renderColorCollections();
    const total = collectionsReport.collections.reduce((a, g) => a + g.items.length, 0);
    showToast(`컬러 태그 항목 ${total}개 불러옴`);
  } catch (e) {
    showToast("컬러 태그 불러오기 실패");
  } finally {
    btnLoadColors.disabled = false;
    btnLoadColors.textContent = "컬러 태그 불러오기";
  }
});

scanFilter.addEventListener("input", renderScannedList);
colorFilter.addEventListener("input", renderColorCollections);
btnOpenFolder.addEventListener("click", () => invoke("open_config_dir"));

prefTrigger.addEventListener("change", () => {
  config.trigger = prefTrigger.value;
  persistConfig("트리거 설정 저장됨");
});

prefEsc.addEventListener("change", () => {
  config.esc_closes_plugin = prefEsc.checked;
  persistConfig("Esc 설정 저장됨");
});

prefDelay.addEventListener("input", () => {
  prefDelayVal.textContent = `${prefDelay.value}ms`;
});
prefDelay.addEventListener("change", () => {
  config.search_delay_ms = Number(prefDelay.value);
  persistConfig(`검색 대기 시간 ${prefDelay.value}ms 저장됨`);
});

btnSaveUserLib.addEventListener("click", () => {
  const val = prefUserLib.value.trim();
  config.ableton_user_library = val || null;
  persistConfig("User Library 경로 저장됨");
});

document.querySelectorAll(".tab").forEach((tabBtn) => {
  tabBtn.addEventListener("click", () => {
    document.querySelectorAll(".tab").forEach((b) => b.classList.remove("active"));
    document.querySelectorAll(".tab-body").forEach((b) => b.classList.remove("active"));
    tabBtn.classList.add("active");
    document.getElementById(`tab-${tabBtn.dataset.tab}`).classList.add("active");
  });
});

async function init() {
  renderColorPicker();
  renderStockChips();
  config = await invoke("get_config");
  renderAll();

  await listen("config-updated", (event) => {
    config = event.payload;
    renderAll();
  });
}

window.addEventListener("keydown", (e) => {
  if (e.key === "Escape") invoke("hide_settings");
});

init();
