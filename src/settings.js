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

// null = "Add new item" mode; 0..11 = editing that slot on the radial wheel
let selectedSlot = null;
let formColor = PALETTE[0];
let scannedPlugins = [];
let collapsedVendors = new Set();
let allCollapsed = true;
let collectionsReport = null;
let selectedColorTag = "all";
let toastTimer = null;

// DOM refs
const slotCounter = document.getElementById("slot-counter");
const previewSvg = document.getElementById("preview-svg");
const previewHub = document.getElementById("preview-hub");
const previewHubTitle = document.getElementById("preview-hub-title");
const previewHubClock = document.getElementById("preview-hub-clock");
const btnModeAdd = document.getElementById("btn-mode-add");
const editorBadge = document.getElementById("editor-badge");
const editorClockHint = document.getElementById("editor-clock-hint");
const editOnlyControls = document.getElementById("edit-only-controls");
const btnRotCcw = document.getElementById("btn-rot-ccw");
const btnRotCw = document.getElementById("btn-rot-cw");
const btnDelSlot = document.getElementById("btn-del-slot");
const slotForm = document.getElementById("slot-form");
const inputLabel = document.getElementById("input-label");
const inputQuery = document.getElementById("input-query");
const inputIndex = document.getElementById("input-index");
const btnFormSubmit = document.getElementById("btn-form-submit");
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

function escapeHtml(s) {
  return String(s)
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");
}

function truncateLabel(str, maxLen) {
  if (!str) return "";
  return str.length > maxLen ? str.slice(0, maxLen - 1) + "…" : str;
}

function findExistingByQuery(searchQuery) {
  const q = (searchQuery || "").trim().toLowerCase();
  if (!q) return -1;
  return config.items.findIndex((it) => (it.search_query || "").trim().toLowerCase() === q);
}

function clockDirectionLabel(idx, count) {
  if (count <= 1) return "12시 (단독)";
  const deg = ((idx * 360) / count + 360) % 360;
  const hour = Math.round(deg / 30) % 12 || 12;
  return `${hour}시 방향`;
}

// =========================================================================
// SVG Geometry for Live Interactive Radial Preview (matches real overlay)
// =========================================================================

const CX = 180;
const CY = 180;
const R_IN = 52;
const R_OUT = 166;

function polarToCartesian(cx, cy, r, angleDeg) {
  const rad = ((angleDeg - 90) * Math.PI) / 180;
  return { x: cx + r * Math.cos(rad), y: cy + r * Math.sin(rad) };
}

function describeArcSlice(cx, cy, rIn, rOut, startAngle, endAngle) {
  const p1 = polarToCartesian(cx, cy, rOut, endAngle);
  const p2 = polarToCartesian(cx, cy, rOut, startAngle);
  const p3 = polarToCartesian(cx, cy, rIn, startAngle);
  const p4 = polarToCartesian(cx, cy, rIn, endAngle);
  const largeArc = endAngle - startAngle <= 180 ? "0" : "1";
  return [
    `M ${p1.x} ${p1.y}`,
    `A ${rOut} ${rOut} 0 ${largeArc} 0 ${p2.x} ${p2.y}`,
    `L ${p3.x} ${p3.y}`,
    `A ${rIn} ${rIn} 0 ${largeArc} 1 ${p4.x} ${p4.y}`,
    "Z",
  ].join(" ");
}

function describeFullDonut(cx, cy, rIn, rOut) {
  return [
    `M ${cx} ${cy - rOut}`,
    `A ${rOut} ${rOut} 0 1 0 ${cx} ${cy + rOut}`,
    `A ${rOut} ${rOut} 0 1 0 ${cx} ${cy - rOut}`,
    `M ${cx} ${cy - rIn}`,
    `A ${rIn} ${rIn} 0 1 1 ${cx} ${cy + rIn}`,
    `A ${rIn} ${rIn} 0 1 1 ${cx} ${cy - rIn}`,
    "Z",
  ].join(" ");
}

function renderRadialPreview() {
  const items = config.items || [];
  const count = items.length;
  slotCounter.textContent = `${count} / ${MAX_ITEMS}`;

  if (selectedSlot !== null && (selectedSlot < 0 || selectedSlot >= count)) {
    selectedSlot = null;
  }

  previewSvg.innerHTML = "";

  // Center Hub display
  if (selectedSlot !== null && items[selectedSlot]) {
    previewHub.classList.add("active-slot");
    previewHubTitle.textContent = items[selectedSlot].label;
    previewHubClock.textContent = `#${selectedSlot + 1} · ${clockDirectionLabel(selectedSlot, count)}`;
  } else {
    previewHub.classList.remove("active-slot");
  }

  // Empty state
  if (count === 0) {
    const g = document.createElementNS("http://www.w3.org/2000/svg", "g");
    g.setAttribute("class", "p-slice empty-slice");
    const path = document.createElementNS("http://www.w3.org/2000/svg", "path");
    path.setAttribute("d", describeFullDonut(CX, CY, R_IN, R_OUT));
    path.setAttribute("fill-rule", "evenodd");
    g.appendChild(path);

    const t1 = document.createElementNS("http://www.w3.org/2000/svg", "text");
    t1.setAttribute("x", CX);
    t1.setAttribute("y", CY - (R_IN + R_OUT) / 2);
    t1.setAttribute("font-size", "12.5");
    t1.textContent = "비어 있는 원형 메뉴";
    g.appendChild(t1);

    const t2 = document.createElementNS("http://www.w3.org/2000/svg", "text");
    t2.setAttribute("x", CX);
    t2.setAttribute("y", CY + (R_IN + R_OUT) / 2);
    t2.setAttribute("font-size", "10.5");
    t2.setAttribute("fill", "#9898a3");
    t2.textContent = "오른쪽에서 플러그인을 + 등록해 보세요";
    g.appendChild(t2);

    g.addEventListener("click", () => enterAddMode(true));
    previewSvg.appendChild(g);
    return;
  }

  // 1 item: full donut
  if (count === 1) {
    const item = items[0];
    const g = document.createElementNS("http://www.w3.org/2000/svg", "g");
    g.setAttribute("class", "p-slice" + (selectedSlot === 0 ? " selected" : ""));

    const path = document.createElementNS("http://www.w3.org/2000/svg", "path");
    path.setAttribute("d", describeFullDonut(CX, CY, R_IN, R_OUT));
    path.setAttribute("fill-rule", "evenodd");
    g.appendChild(path);

    const dot = document.createElementNS("http://www.w3.org/2000/svg", "circle");
    dot.setAttribute("class", "p-dot");
    dot.setAttribute("cx", CX);
    dot.setAttribute("cy", CY - R_OUT + 18);
    dot.setAttribute("r", "4.5");
    dot.setAttribute("fill", item.color || "#e4e4e7");
    g.appendChild(dot);

    const text = document.createElementNS("http://www.w3.org/2000/svg", "text");
    text.setAttribute("x", CX);
    text.setAttribute("y", CY - (R_IN + R_OUT) / 2 + 4);
    text.setAttribute("font-size", "13");
    text.textContent = truncateLabel(item.label, 18);
    g.appendChild(text);

    g.addEventListener("click", () => selectSlot(0));
    previewSvg.appendChild(g);
    return;
  }

  // 2..12 items: dynamic radial slices (slot 0 centered at 12 o'clock)
  const step = 360 / count;
  const gap = count >= 10 ? 1.6 : 2.2;
  const fontSize = count >= 10 ? 9.5 : count >= 7 ? 10.5 : 11.5;
  const maxChars = count >= 10 ? 8 : count >= 7 ? 10 : 13;
  const labelR = count >= 9 ? (R_IN + R_OUT) / 2 + 6 : (R_IN + R_OUT) / 2 + 2;

  items.forEach((item, idx) => {
    const offset = -step / 2;
    const startAngle = offset + idx * step + gap / 2;
    const endAngle = offset + (idx + 1) * step - gap / 2;
    const midAngle = (startAngle + endAngle) / 2;

    const g = document.createElementNS("http://www.w3.org/2000/svg", "g");
    g.setAttribute("class", "p-slice" + (selectedSlot === idx ? " selected" : ""));

    const path = document.createElementNS("http://www.w3.org/2000/svg", "path");
    path.setAttribute("d", describeArcSlice(CX, CY, R_IN, R_OUT, startAngle, endAngle));
    g.appendChild(path);

    // Color dot near outer rim
    const dotPos = polarToCartesian(CX, CY, R_OUT - 13, midAngle);
    const dot = document.createElementNS("http://www.w3.org/2000/svg", "circle");
    dot.setAttribute("class", "p-dot");
    dot.setAttribute("cx", dotPos.x);
    dot.setAttribute("cy", dotPos.y);
    dot.setAttribute("r", "3.6");
    dot.setAttribute("fill", item.color || "#e4e4e7");
    g.appendChild(dot);

    // Slot number near inner rim
    const idxPos = polarToCartesian(CX, CY, R_IN + 14, midAngle);
    const idxTxt = document.createElementNS("http://www.w3.org/2000/svg", "text");
    idxTxt.setAttribute("class", "p-idx");
    idxTxt.setAttribute("x", idxPos.x);
    idxTxt.setAttribute("y", idxPos.y);
    idxTxt.textContent = String(idx + 1);
    g.appendChild(idxTxt);

    // Plugin label
    const textPos = polarToCartesian(CX, CY, labelR, midAngle);
    const text = document.createElementNS("http://www.w3.org/2000/svg", "text");
    text.setAttribute("x", textPos.x);
    text.setAttribute("y", textPos.y);
    text.setAttribute("font-size", String(fontSize));
    text.textContent = truncateLabel(item.label, maxChars);
    g.appendChild(text);

    g.addEventListener("click", () => selectSlot(idx));
    previewSvg.appendChild(g);
  });
}

function renderColorPicker() {
  colorPicker.innerHTML = "";
  PALETTE.forEach((hex) => {
    const sw = document.createElement("div");
    sw.className = "color-swatch" + (hex === formColor ? " selected" : "");
    sw.style.background = hex;
    sw.addEventListener("click", () => {
      formColor = hex;
      renderColorPicker();
      if (selectedSlot !== null && config.items[selectedSlot]) {
        config.items[selectedSlot].color = hex;
        persistConfig();
      }
    });
    colorPicker.appendChild(sw);
  });
}

function syncEditorForm() {
  const count = config.items.length;
  if (selectedSlot !== null && config.items[selectedSlot]) {
    const item = config.items[selectedSlot];
    editorBadge.textContent = `슬롯 #${selectedSlot + 1} 편집`;
    editorBadge.classList.add("editing");
    editorClockHint.textContent = clockDirectionLabel(selectedSlot, count);
    editOnlyControls.style.display = "flex";
    btnRotCcw.disabled = count < 2;
    btnRotCw.disabled = count < 2;
    inputLabel.value = item.label || "";
    inputQuery.value = item.search_query || "";
    inputIndex.value = String(item.result_index || 1);
    formColor = item.color || PALETTE[0];
    btnFormSubmit.textContent = "변경 저장";
    btnFormSubmit.disabled = false;
  } else {
    editorBadge.textContent = "직접 추가";
    editorBadge.classList.remove("editing");
    editorClockHint.textContent =
      count >= MAX_ITEMS ? `최대 ${MAX_ITEMS}개 도달` : `추가 시 #${count + 1} 슬롯에 배치`;
    editOnlyControls.style.display = "none";
    btnFormSubmit.textContent = "+ 메뉴에 추가";
    btnFormSubmit.disabled = count >= MAX_ITEMS;
  }
  renderColorPicker();
}

function selectSlot(idx) {
  selectedSlot = idx;
  renderRadialPreview();
  syncEditorForm();
}

function enterAddMode(focusQuery = false) {
  selectedSlot = null;
  inputLabel.value = "";
  inputQuery.value = "";
  inputIndex.value = "1";
  formColor = PALETTE[0];
  renderRadialPreview();
  syncEditorForm();
  if (focusQuery) inputQuery.focus();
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

function addPluginFromList({ label, search_query, result_index = 1, color = PALETTE[0] }) {
  const cleanQuery = (search_query || "").trim();
  if (!cleanQuery) return;

  // Duplicate check: select existing slot on the wheel instead of adding duplicate
  const existingIdx = findExistingByQuery(cleanQuery);
  if (existingIdx !== -1) {
    selectSlot(existingIdx);
    showToast(`이미 등록되어 있습니다 (슬롯 #${existingIdx + 1})`);
    return;
  }

  if (config.items.length >= MAX_ITEMS) {
    showToast(`최대 ${MAX_ITEMS}개까지만 등록할 수 있습니다.`);
    return;
  }

  const cleanLabel = (label && label.trim()) ? label.trim() : cleanQuery;
  config.items.push({
    label: cleanLabel,
    search_query: cleanQuery,
    result_index: Number(result_index) || 1,
    color: color || PALETTE[0],
  });
  selectedSlot = config.items.length - 1;
  persistConfig(`'${cleanLabel}' → 슬롯 #${config.items.length} 추가됨`);
}

// =========================================================================
// Right Panel Renderers (Stock Chips, Company Scan, Ableton Color Tags)
// =========================================================================

function renderStockChips() {
  stockChips.innerHTML = "";
  STOCK_DEVICES.forEach((dev) => {
    const existingIdx = findExistingByQuery(dev.query);
    const btn = document.createElement("button");
    btn.className = "chip" + (existingIdx !== -1 ? " registered" : "");
    btn.textContent = existingIdx !== -1 ? `✓ ${dev.label}` : `+ ${dev.label}`;
    btn.addEventListener("click", () => {
      addPluginFromList({
        label: dev.label,
        search_query: dev.query,
        result_index: 1,
        color: dev.color,
      });
    });
    stockChips.appendChild(btn);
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
  btnToggleVendors.textContent = allCollapsed ? "모두 펼치기" : "모두 접기";
  scannedList.innerHTML = "";

  if (scannedPlugins.length === 0) {
    scanCount.textContent = "";
    scannedList.innerHTML =
      `<div class="empty-msg">플러그인을 찾지 못했습니다. 위 <b>새로고침</b> 버튼을 눌러 다시 스캔해 보세요.</div>`;
    return;
  }
  if (filtered.length === 0) {
    scanCount.textContent = "(0개)";
    scannedList.innerHTML = `<div class="empty-msg">일치하는 플러그인이 없습니다.</div>`;
    return;
  }

  const byVendor = new Map();
  filtered.forEach((p) => {
    const v = p.vendor || "기타 (Other)";
    if (!byVendor.has(v)) byVendor.set(v, []);
    byVendor.get(v).push(p);
  });

  const srcBadge = scannedPlugins[0]?.source === "ableton_db" ? "Ableton DB" : "PC 스캔";
  scanCount.textContent = `(${srcBadge} · ${byVendor.size}개 회사 · ${filtered.length}개)`;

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
      const existingIdx = findExistingByQuery(p.name);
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
      nameEl.title = p.name;
      left.appendChild(nameEl);

      const fmtEl = document.createElement("span");
      fmtEl.className = "badge-fmt";
      fmtEl.textContent = p.format;
      left.appendChild(fmtEl);

      const btn = document.createElement("button");
      btn.className = "btn-mini-add" + (existingIdx !== -1 ? " registered" : "");
      btn.textContent = existingIdx !== -1 ? `✓ #${existingIdx + 1}` : "+ 등록";
      btn.addEventListener("click", () => {
        addPluginFromList({
          label: p.name,
          search_query: p.name,
          result_index: 1,
          color: p.color_hex || PALETTE[0],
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
      `<div class="empty-msg">Ableton 컬러 태그를 불러오는 중...</div>`;
    return;
  }

  const totalItems = collectionsReport.collections.reduce((acc, g) => acc + g.items.length, 0);
  const dbInfo = collectionsReport.plugins_db_count
    ? `플러그인 DB ${collectionsReport.plugins_db_count}개 연동`
    : "플러그인 DB 없음";
  colorMeta.textContent = collectionsReport.user_library_path
    ? `${dbInfo} · XMP ${collectionsReport.xmp_files_read}개 · 태그 항목 ${totalItems}개`
    : "Ableton User Library를 찾지 못했습니다. [동작 설정]에서 경로를 지정해 주세요.";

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
      const vendorStr = (it.vendor || "").toLowerCase();
      if (!kw || it.name.toLowerCase().includes(kw) || vendorStr.includes(kw) || g.name.toLowerCase().includes(kw)) {
        items.push({ ...it, collectionName: g.name });
      }
    });
  });

  if (items.length === 0) {
    colorItemsList.innerHTML =
      `<div class="empty-msg">표시할 컬러 태그 항목이 없습니다.</div>`;
    return;
  }

  items.slice(0, 250).forEach((it) => {
    const existingIdx = findExistingByQuery(it.search_query);
    const row = document.createElement("div");
    row.className = "scanned-row";

    const left = document.createElement("div");
    left.className = "scanned-left";

    const dot = document.createElement("span");
    dot.className = "item-dot";
    dot.style.background = it.color_hex;
    left.appendChild(dot);

    const textWrap = document.createElement("div");
    textWrap.className = "scanned-text";
    const nameEl = document.createElement("span");
    nameEl.className = "scanned-name";
    nameEl.textContent = it.name;
    nameEl.title = it.name;
    textWrap.appendChild(nameEl);

    if (it.vendor) {
      const subEl = document.createElement("span");
      subEl.className = "scanned-vendor-sub";
      subEl.textContent = it.vendor;
      textWrap.appendChild(subEl);
    }
    left.appendChild(textWrap);

    const fmtEl = document.createElement("span");
    fmtEl.className = "badge-fmt";
    fmtEl.textContent = it.kind;
    left.appendChild(fmtEl);

    const btn = document.createElement("button");
    btn.className = "btn-mini-add" + (existingIdx !== -1 ? " registered" : "");
    btn.textContent = existingIdx !== -1 ? `✓ #${existingIdx + 1}` : "+ 등록";
    btn.addEventListener("click", () => {
      addPluginFromList({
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
  renderRadialPreview();
  syncEditorForm();
  renderStockChips();
  renderScannedList();
  if (collectionsReport) renderColorCollections();
  renderPrefs();
}

// =========================================================================
// Async Loaders & Event Bindings
// =========================================================================

async function loadScannedPlugins(showFeedback = false) {
  btnScan.disabled = true;
  btnScan.textContent = "스캔 중...";
  try {
    scannedPlugins = await invoke("scan_installed_plugins");
    // Collapse vendors by default when many companies exist for clean overview
    collapsedVendors.clear();
    const vendors = new Set(scannedPlugins.map((p) => p.vendor || "기타 (Other)"));
    allCollapsed = vendors.size > 6;
    if (allCollapsed) {
      vendors.forEach((v) => collapsedVendors.add(v));
    }
    renderScannedList();
    if (showFeedback) showToast(`${scannedPlugins.length}개 플러그인 불러옴`);
  } catch (e) {
    if (showFeedback) showToast("스캔 실패");
  } finally {
    btnScan.disabled = false;
    btnScan.textContent = "새로고침";
  }
}

async function loadColorCollections(showFeedback = false) {
  btnLoadColors.disabled = true;
  btnLoadColors.textContent = "불러오는 중...";
  try {
    collectionsReport = await invoke("scan_ableton_collections", {
      customPath: config.ableton_user_library || null,
    });
    renderColorCollections();
    if (showFeedback) {
      const total = collectionsReport.collections.reduce((a, g) => a + g.items.length, 0);
      showToast(`컬러 태그 항목 ${total}개 불러옴`);
    }
  } catch (e) {
    if (showFeedback) showToast("컬러 태그 불러오기 실패");
  } finally {
    btnLoadColors.disabled = false;
    btnLoadColors.textContent = "새로고침";
  }
}

previewHub.addEventListener("click", () => enterAddMode(true));
btnModeAdd.addEventListener("click", () => enterAddMode(true));

slotForm.addEventListener("submit", (e) => {
  e.preventDefault();
  const cleanQuery = inputQuery.value.trim();
  if (!cleanQuery) return;
  const cleanLabel = inputLabel.value.trim() || cleanQuery;
  const resIdx = Number(inputIndex.value) || 1;

  if (selectedSlot !== null && config.items[selectedSlot]) {
    // Check duplicate against OTHER slots (same query + same result_index)
    const dupIdx = config.items.findIndex(
      (it, i) =>
        i !== selectedSlot &&
        (it.search_query || "").trim().toLowerCase() === cleanQuery.toLowerCase() &&
        (it.result_index || 1) === resIdx
    );
    if (dupIdx !== -1) {
      showToast(`슬롯 #${dupIdx + 1}과 중복됩니다.`);
      return;
    }
    config.items[selectedSlot] = {
      label: cleanLabel,
      search_query: cleanQuery,
      result_index: resIdx,
      color: formColor,
    };
    persistConfig(`슬롯 #${selectedSlot + 1} 수정됨`);
  } else {
    if (config.items.length >= MAX_ITEMS) {
      showToast(`최대 ${MAX_ITEMS}개까지만 등록할 수 있습니다.`);
      return;
    }
    const dupIdx = config.items.findIndex(
      (it) =>
        (it.search_query || "").trim().toLowerCase() === cleanQuery.toLowerCase() &&
        (it.result_index || 1) === resIdx
    );
    if (dupIdx !== -1) {
      selectSlot(dupIdx);
      showToast(`이미 등록되어 있습니다 (슬롯 #${dupIdx + 1})`);
      return;
    }
    config.items.push({
      label: cleanLabel,
      search_query: cleanQuery,
      result_index: resIdx,
      color: formColor,
    });
    selectedSlot = config.items.length - 1;
    persistConfig(`'${cleanLabel}' → 슬롯 #${config.items.length} 추가됨`);
  }
});

inputIndex.addEventListener("change", () => {
  if (selectedSlot !== null && config.items[selectedSlot]) {
    config.items[selectedSlot].result_index = Number(inputIndex.value) || 1;
    persistConfig(`슬롯 #${selectedSlot + 1} 결과 순번 #${inputIndex.value}`);
  }
});

btnRotCcw.addEventListener("click", () => {
  const n = config.items.length;
  if (selectedSlot === null || n < 2) return;
  const prev = (selectedSlot - 1 + n) % n;
  [config.items[prev], config.items[selectedSlot]] = [config.items[selectedSlot], config.items[prev]];
  selectedSlot = prev;
  persistConfig(`슬롯 #${selectedSlot + 1} (${clockDirectionLabel(selectedSlot, n)})로 이동`);
});

btnRotCw.addEventListener("click", () => {
  const n = config.items.length;
  if (selectedSlot === null || n < 2) return;
  const next = (selectedSlot + 1) % n;
  [config.items[next], config.items[selectedSlot]] = [config.items[selectedSlot], config.items[next]];
  selectedSlot = next;
  persistConfig(`슬롯 #${selectedSlot + 1} (${clockDirectionLabel(selectedSlot, n)})로 이동`);
});

btnDelSlot.addEventListener("click", () => {
  if (selectedSlot === null || !config.items[selectedSlot]) return;
  const removed = config.items.splice(selectedSlot, 1)[0];
  if (config.items.length === 0) {
    selectedSlot = null;
    inputLabel.value = "";
    inputQuery.value = "";
    inputIndex.value = "1";
  } else if (selectedSlot >= config.items.length) {
    selectedSlot = config.items.length - 1;
  }
  persistConfig(`'${removed.label}' 삭제됨`);
});

btnScan.addEventListener("click", () => loadScannedPlugins(true));
btnLoadColors.addEventListener("click", () => loadColorCollections(true));

btnToggleVendors.addEventListener("click", () => {
  allCollapsed = !allCollapsed;
  collapsedVendors.clear();
  if (allCollapsed) {
    scannedPlugins.forEach((p) => collapsedVendors.add(p.vendor || "기타 (Other)"));
  }
  renderScannedList();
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
  loadColorCollections(false);
});

document.querySelectorAll(".tab").forEach((tabBtn) => {
  tabBtn.addEventListener("click", () => {
    document.querySelectorAll(".tab").forEach((b) => b.classList.remove("active"));
    document.querySelectorAll(".tab-body").forEach((b) => b.classList.remove("active"));
    tabBtn.classList.add("active");
    document.getElementById(`tab-${tabBtn.dataset.tab}`).classList.add("active");
    if (tabBtn.dataset.tab === "colors" && !collectionsReport) {
      loadColorCollections(false);
    }
  });
});

window.addEventListener("keydown", (e) => {
  if (e.key === "Escape") invoke("hide_settings");
});

async function init() {
  config = await invoke("get_config");
  if (config.items.length > 0) {
    selectedSlot = 0;
  }
  renderAll();

  // Auto-load Ableton plugin DB & color tags right away
  loadScannedPlugins(false);
  loadColorCollections(false);

  await listen("config-updated", (event) => {
    config = event.payload;
    renderAll();
  });
}

init();
