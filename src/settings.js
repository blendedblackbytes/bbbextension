const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const MAX_ITEMS = 12;
const PALETTE = [
  "#e4e4e7",
  "#f87171",
  "#fb923c",
  "#facc15",
  "#4ade80",
  "#60a5fa",
  "#c084fc",
  "#94a3b8",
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
  close_all_shortcut: "shift_esc",
  search_delay_ms: 350,
  load_mode: "bridge",
  fallback_to_macro: true,
  ableton_user_library: null,
  items: [],
};

let selectedSlot = null;
let formColor = PALETTE[0];
let scannedPlugins = [];
let collapsedVendors = new Set();
let allCollapsed = true;
let collectionsReport = null;
let selectedColorTag = "all";
let bridgeStatus = null;
let toastTimer = null;
let dragState = null;

// DOM refs
const bridgeStatusPill = document.getElementById("bridge-status-pill");
const bridgeStatusText = document.getElementById("bridge-status-text");
const bridgeDetailBadge = document.getElementById("bridge-detail-badge");
const bridgeDetailDesc = document.getElementById("bridge-detail-desc");
const btnInstallBridge = document.getElementById("btn-install-bridge");
const btnCheckBridge = document.getElementById("btn-check-bridge");
const btnRefreshBridge = document.getElementById("btn-refresh-bridge");
const slotCounter = document.getElementById("slot-counter");
const previewSvg = document.getElementById("preview-svg");
const previewHub = document.getElementById("preview-hub");
const previewHubTitle = document.getElementById("preview-hub-title");
const previewHubClock = document.getElementById("preview-hub-clock");
const dragGhost = document.getElementById("drag-ghost");
const dragGhostDot = document.getElementById("drag-ghost-dot");
const dragGhostLabel = document.getElementById("drag-ghost-label");
const btnModeAdd = document.getElementById("btn-mode-add");
const editorBadge = document.getElementById("editor-badge");
const editorClockHint = document.getElementById("editor-clock-hint");
const editOnlyControls = document.getElementById("edit-only-controls");
const btnTestSlot = document.getElementById("btn-test-slot");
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
const prefLoadMode = document.getElementById("pref-loadmode");
const prefFallback = document.getElementById("pref-fallback");
const prefTrigger = document.getElementById("pref-trigger");
const prefEsc = document.getElementById("pref-esc");
const prefCloseAll = document.getElementById("pref-close-all");
const prefDelay = document.getElementById("pref-delay");
const prefDelayVal = document.getElementById("pref-delay-val");
const prefUserLib = document.getElementById("pref-userlib");
const btnSaveUserLib = document.getElementById("btn-save-userlib");
const toastEl = document.getElementById("toast");

function showToast(msg) {
  toastEl.textContent = msg;
  toastEl.classList.add("show");
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => toastEl.classList.remove("show"), 2200);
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

function findExistingByQuery(searchQuery, devId = null) {
  if (devId) {
    const did = devId.trim().toLowerCase();
    const byDev = config.items.findIndex(
      (it) => it.dev_id && it.dev_id.trim().toLowerCase() === did
    );
    if (byDev !== -1) return byDev;
  }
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

function switchTab(tabName) {
  document.querySelectorAll(".tab").forEach((b) => {
    b.classList.toggle("active", b.dataset.tab === tabName);
  });
  document.querySelectorAll(".tab-body").forEach((b) => {
    b.classList.toggle("active", b.id === `tab-${tabName}`);
  });
  if (tabName === "colors" && !collectionsReport) {
    loadColorCollections(false);
  }
  if (tabName === "prefs") {
    refreshBridgeStatus(false);
  }
}

// =========================================================================
// Bridge Status UI
// =========================================================================

function renderBridgeStatus() {
  if (!bridgeStatus) return;
  bridgeStatusPill.classList.remove("connected", "pending", "disconnected");
  bridgeDetailBadge.classList.remove("ok", "warn");

  if (bridgeStatus.connected) {
    const lv = bridgeStatus.live_version ? `Live ${bridgeStatus.live_version}` : "Ableton";
    bridgeStatusPill.classList.add("connected");
    bridgeStatusText.textContent = `브릿지 연결됨 (${lv})`;
    bridgeDetailBadge.classList.add("ok");
    bridgeDetailBadge.textContent = `연결됨 · v${bridgeStatus.bridge_version || "0.5.0"}`;
    bridgeDetailDesc.textContent = `${lv}와 로컬 UDP로 직결되어 있습니다. 검색창 없이 0.02초 내에 즉시 로드됩니다.`;
    btnInstallBridge.textContent = bridgeStatus.up_to_date ? "브릿지 재설치" : "브릿지 업데이트";
  } else if (bridgeStatus.installed) {
    bridgeStatusPill.classList.add("pending");
    bridgeStatusText.textContent = "Live에서 활성화 필요";
    bridgeDetailBadge.classList.add("warn");
    bridgeDetailBadge.textContent = "설치됨 (미연결)";
    bridgeDetailDesc.textContent =
      `스크립트가 설치되어 있습니다 (${bridgeStatus.script_path || ""}). Ableton을 재실행하고 Control Surface에서 BBB_Bridge를 선택해 주세요.`;
    btnInstallBridge.textContent = bridgeStatus.up_to_date ? "브릿지 재설치" : "브릿지 업데이트";
  } else {
    bridgeStatusPill.classList.add("disconnected");
    bridgeStatusText.textContent = "브릿지 설치 필요";
    bridgeDetailBadge.classList.add("warn");
    bridgeDetailBadge.textContent = "미설치";
    bridgeDetailDesc.textContent =
      "검색창을 열거나 타이핑하지 않고 Ableton 내부 API로 플러그인·프리셋을 즉시 로드합니다.";
    btnInstallBridge.textContent = "브릿지 원클릭 설치";
  }
}

async function refreshBridgeStatus(showFeedback = false) {
  try {
    bridgeStatus = await invoke("get_bridge_status");
    renderBridgeStatus();
    if (showFeedback) {
      showToast(
        bridgeStatus.connected
          ? `Ableton 브릿지 연결 확인됨 (Live ${bridgeStatus.live_version || ""})`
          : bridgeStatus.installed
          ? "설치는 되어 있으나 Ableton 응답 없음 (Control Surface 확인)"
          : "브릿지가 아직 설치되지 않았습니다."
      );
    }
  } catch (e) {
    if (showFeedback) showToast("브릿지 상태 확인 실패");
  }
}

// =========================================================================
// SVG Geometry & Drag-and-Drop Reordering for Live Radial Preview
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

function getWheelSlotAtPoint(clientX, clientY, count) {
  if (count < 2) return null;
  const rect = previewSvg.getBoundingClientRect();
  if (!rect.width || !rect.height) return null;
  const cx = rect.left + rect.width / 2;
  const cy = rect.top + rect.height / 2;
  const dx = clientX - cx;
  const dy = clientY - cy;
  const dist = Math.hypot(dx, dy);

  // Inside center hub or far outside wheel -> cancel drop
  if (dist < rect.width * 0.125 || dist > rect.width * 0.62) {
    return null;
  }

  const deg = ((Math.atan2(dy, dx) * 180) / Math.PI + 90 + 360) % 360;
  const step = 360 / count;
  const shifted = (deg + step / 2) % 360;
  return Math.floor(shifted / step) % count;
}

function updateDragVisuals(clientX, clientY) {
  if (!dragState || !dragState.dragging) return;
  const count = config.items.length;

  dragGhost.style.left = `${clientX}px`;
  dragGhost.style.top = `${clientY}px`;

  const targetIdx = getWheelSlotAtPoint(clientX, clientY, count);
  dragState.targetIdx = targetIdx;

  previewSvg.querySelectorAll(".p-slice").forEach((el) => {
    const elIdx = Number(el.dataset.idx);
    el.classList.toggle(
      "drop-target",
      targetIdx !== null && targetIdx !== dragState.fromIdx && elIdx === targetIdx
    );
  });

  previewHub.classList.add("active-slot");
  if (targetIdx !== null && targetIdx !== dragState.fromIdx) {
    previewHubTitle.textContent = `#${dragState.fromIdx + 1} ↔ #${targetIdx + 1}`;
    previewHubClock.textContent = "놓아서 위치 교체";
  } else if (targetIdx === dragState.fromIdx) {
    previewHubTitle.textContent = dragState.item.label;
    previewHubClock.textContent = "다른 슬롯으로 드래그";
  } else {
    previewHubTitle.textContent = "이동 취소";
    previewHubClock.textContent = "슬롯 위에 놓으세요";
  }
}

function clearDragVisuals() {
  document.body.classList.remove("is-dragging-slot");
  dragGhost.classList.remove("visible");
  previewSvg.querySelectorAll(".p-slice").forEach((el) => {
    el.classList.remove("dragging-source", "drop-target");
  });
}

window.addEventListener("pointermove", (e) => {
  if (!dragState) return;
  const moved = Math.hypot(e.clientX - dragState.startX, e.clientY - dragState.startY);
  if (!dragState.dragging && moved >= 6) {
    dragState.dragging = true;
    document.body.classList.add("is-dragging-slot");
    dragGhostDot.style.background = dragState.item.color || "#e4e4e7";
    dragGhostLabel.textContent = dragState.item.label;
    dragGhost.classList.add("visible");
    const srcSlice = previewSvg.querySelector(`.p-slice[data-idx="${dragState.fromIdx}"]`);
    if (srcSlice) srcSlice.classList.add("dragging-source");
  }
  if (dragState.dragging) {
    updateDragVisuals(e.clientX, e.clientY);
  }
});

function finishDrag(applyDrop) {
  if (!dragState) return;
  const st = dragState;
  dragState = null;
  clearDragVisuals();

  if (!st.dragging) {
    selectSlot(st.fromIdx);
    return;
  }

  const n = config.items.length;
  if (applyDrop && st.targetIdx !== null && st.targetIdx !== st.fromIdx && st.targetIdx < n) {
    [config.items[st.fromIdx], config.items[st.targetIdx]] = [
      config.items[st.targetIdx],
      config.items[st.fromIdx],
    ];
    selectedSlot = st.targetIdx;
    persistConfig(`슬롯 #${st.fromIdx + 1} ↔ #${st.targetIdx + 1} 위치 교체됨`);
  } else {
    renderRadialPreview();
  }
}

window.addEventListener("pointerup", () => finishDrag(true));
window.addEventListener("pointercancel", () => finishDrag(false));

function renderRadialPreview() {
  const items = config.items || [];
  const count = items.length;
  slotCounter.textContent = `${count} / ${MAX_ITEMS}`;

  if (selectedSlot !== null && (selectedSlot < 0 || selectedSlot >= count)) {
    selectedSlot = null;
  }

  previewSvg.innerHTML = "";

  if (selectedSlot !== null && items[selectedSlot]) {
    previewHub.classList.add("active-slot");
    previewHubTitle.textContent = items[selectedSlot].label;
    previewHubClock.textContent = `#${selectedSlot + 1} · ${clockDirectionLabel(selectedSlot, count)}`;
  } else {
    previewHub.classList.remove("active-slot");
  }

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

  if (count === 1) {
    const item = items[0];
    const g = document.createElementNS("http://www.w3.org/2000/svg", "g");
    g.setAttribute("class", "p-slice" + (selectedSlot === 0 ? " selected" : ""));
    g.dataset.idx = "0";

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
    g.setAttribute("class", "p-slice draggable" + (selectedSlot === idx ? " selected" : ""));
    g.dataset.idx = String(idx);

    const path = document.createElementNS("http://www.w3.org/2000/svg", "path");
    path.setAttribute("d", describeArcSlice(CX, CY, R_IN, R_OUT, startAngle, endAngle));
    g.appendChild(path);

    const dotPos = polarToCartesian(CX, CY, R_OUT - 13, midAngle);
    const dot = document.createElementNS("http://www.w3.org/2000/svg", "circle");
    dot.setAttribute("class", "p-dot");
    dot.setAttribute("cx", dotPos.x);
    dot.setAttribute("cy", dotPos.y);
    dot.setAttribute("r", "3.6");
    dot.setAttribute("fill", item.color || "#e4e4e7");
    g.appendChild(dot);

    const idxPos = polarToCartesian(CX, CY, R_IN + 14, midAngle);
    const idxTxt = document.createElementNS("http://www.w3.org/2000/svg", "text");
    idxTxt.setAttribute("class", "p-idx");
    idxTxt.setAttribute("x", idxPos.x);
    idxTxt.setAttribute("y", idxPos.y);
    idxTxt.textContent = String(idx + 1);
    g.appendChild(idxTxt);

    const textPos = polarToCartesian(CX, CY, labelR, midAngle);
    const text = document.createElementNS("http://www.w3.org/2000/svg", "text");
    text.setAttribute("x", textPos.x);
    text.setAttribute("y", textPos.y);
    text.setAttribute("font-size", String(fontSize));
    text.textContent = truncateLabel(item.label, maxChars);
    g.appendChild(text);

    g.addEventListener("pointerdown", (e) => {
      if (e.button !== 0) return;
      e.preventDefault();
      dragState = {
        fromIdx: idx,
        startX: e.clientX,
        startY: e.clientY,
        dragging: false,
        targetIdx: null,
        item,
      };
    });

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
    const extra = item.dev_id ? " · ID 연동됨" : "";
    editorClockHint.textContent = clockDirectionLabel(selectedSlot, count) + extra;
    editOnlyControls.style.display = "flex";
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

function removePluginAt(idx) {
  if (idx < 0 || idx >= config.items.length) return;
  const removed = config.items.splice(idx, 1)[0];
  if (config.items.length === 0) {
    selectedSlot = null;
    inputLabel.value = "";
    inputQuery.value = "";
    inputIndex.value = "1";
  } else if (selectedSlot !== null) {
    if (selectedSlot === idx) {
      selectedSlot = Math.min(idx, config.items.length - 1);
    } else if (idx < selectedSlot) {
      selectedSlot -= 1;
    }
  }
  persistConfig(`'${removed.label}' 메뉴에서 제거됨`);
}

function togglePluginFromList({
  label,
  search_query,
  result_index = 1,
  color = PALETTE[0],
  dev_id = null,
  vendor = null,
}) {
  const cleanQuery = (search_query || "").trim();
  if (!cleanQuery) return;

  // Toggle: if already registered, clicking the check button removes it immediately
  const existingIdx = findExistingByQuery(cleanQuery, dev_id);
  if (existingIdx !== -1) {
    removePluginAt(existingIdx);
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
    dev_id: dev_id || null,
    vendor: vendor || null,
  });
  selectedSlot = config.items.length - 1;
  persistConfig(`'${cleanLabel}' → 슬롯 #${config.items.length} 추가됨`);
}

// =========================================================================
// Right Panel Renderers
// =========================================================================

function renderStockChips() {
  stockChips.innerHTML = "";
  STOCK_DEVICES.forEach((dev) => {
    const existingIdx = findExistingByQuery(dev.query);
    const btn = document.createElement("button");
    btn.className = "chip" + (existingIdx !== -1 ? " registered" : "");
    if (existingIdx !== -1) {
      btn.innerHTML = `<span class="reg-default">✓ ${escapeHtml(dev.label)}</span><span class="reg-hover">× ${escapeHtml(dev.label)}</span>`;
      btn.title = "클릭해서 원형 메뉴에서 제거";
    } else {
      btn.textContent = `+ ${dev.label}`;
      btn.title = "클릭해서 원형 메뉴에 추가";
    }
    btn.addEventListener("click", () => {
      togglePluginFromList({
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
      const existingIdx = findExistingByQuery(p.name, p.dev_id);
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
      if (existingIdx !== -1) {
        btn.innerHTML = `<span class="reg-default">✓ #${existingIdx + 1}</span><span class="reg-hover">× 제거</span>`;
        btn.title = "클릭해서 원형 메뉴에서 제거";
      } else {
        btn.textContent = "+ 등록";
        btn.title = "클릭해서 원형 메뉴에 추가";
      }
      btn.addEventListener("click", () => {
        togglePluginFromList({
          label: p.name,
          search_query: p.name,
          result_index: 1,
          color: p.color_hex || PALETTE[0],
          dev_id: p.dev_id || null,
          vendor: p.vendor || null,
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
    : "Ableton User Library를 찾지 못했습니다. [브릿지 · 설정]에서 경로를 지정해 주세요.";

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
    colorItemsList.innerHTML = `<div class="empty-msg">표시할 컬러 태그 항목이 없습니다.</div>`;
    return;
  }

  items.slice(0, 250).forEach((it) => {
    const existingIdx = findExistingByQuery(it.search_query, it.dev_id);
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
    if (existingIdx !== -1) {
      btn.innerHTML = `<span class="reg-default">✓ #${existingIdx + 1}</span><span class="reg-hover">× 제거</span>`;
      btn.title = "클릭해서 원형 메뉴에서 제거";
    } else {
      btn.textContent = "+ 등록";
      btn.title = "클릭해서 원형 메뉴에 추가";
    }
    btn.addEventListener("click", () => {
      togglePluginFromList({
        label: it.name,
        search_query: it.search_query,
        result_index: 1,
        color: it.color_hex,
        dev_id: it.dev_id || null,
        vendor: it.vendor || null,
      });
    });

    row.append(left, btn);
    colorItemsList.appendChild(row);
  });
}

function renderPrefs() {
  prefLoadMode.value = config.load_mode || "bridge";
  prefFallback.checked = config.fallback_to_macro !== false;
  prefTrigger.value = config.trigger || "middle_click";
  prefEsc.checked = Boolean(config.esc_closes_plugin);
  prefCloseAll.value = config.close_all_shortcut || "shift_esc";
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

bridgeStatusPill.addEventListener("click", () => switchTab("prefs"));

btnInstallBridge.addEventListener("click", async () => {
  btnInstallBridge.disabled = true;
  try {
    bridgeStatus = await invoke("install_ableton_bridge");
    renderBridgeStatus();
    showToast("BBB_Bridge 설치 완료! Ableton 재실행 후 Control Surface에서 선택해 주세요.");
  } catch (err) {
    showToast(String(err));
  } finally {
    btnInstallBridge.disabled = false;
  }
});

btnCheckBridge.addEventListener("click", () => refreshBridgeStatus(true));

btnRefreshBridge.addEventListener("click", async () => {
  try {
    const count = await invoke("refresh_bridge_cache");
    showToast(`브릿지 브라우저 캐시 갱신 완료 (${count}개 항목)`);
  } catch (err) {
    showToast("Ableton 브릿지가 연결되어 있지 않습니다.");
  }
});

previewHub.addEventListener("click", () => enterAddMode(true));
btnModeAdd.addEventListener("click", () => enterAddMode(true));

slotForm.addEventListener("submit", (e) => {
  e.preventDefault();
  const cleanQuery = inputQuery.value.trim();
  if (!cleanQuery) return;
  const cleanLabel = inputLabel.value.trim() || cleanQuery;
  const resIdx = Number(inputIndex.value) || 1;

  if (selectedSlot !== null && config.items[selectedSlot]) {
    const prevItem = config.items[selectedSlot];
    const queryChanged =
      (prevItem.search_query || "").trim().toLowerCase() !== cleanQuery.toLowerCase();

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
      dev_id: queryChanged ? null : prevItem.dev_id || null,
      vendor: queryChanged ? null : prevItem.vendor || null,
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
      dev_id: null,
      vendor: null,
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

btnTestSlot.addEventListener("click", async () => {
  if (selectedSlot === null || !config.items[selectedSlot]) return;
  const item = config.items[selectedSlot];
  btnTestSlot.disabled = true;
  try {
    const res = await invoke("test_load_plugin", {
      query: item.search_query,
      label: item.label,
      devId: item.dev_id || null,
      vendor: item.vendor || null,
      resultIndex: item.result_index || 1,
    });
    showToast(res.message);
  } catch (err) {
    showToast(String(err));
  } finally {
    btnTestSlot.disabled = false;
  }
});

btnDelSlot.addEventListener("click", () => {
  if (selectedSlot === null || !config.items[selectedSlot]) return;
  removePluginAt(selectedSlot);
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

prefLoadMode.addEventListener("change", () => {
  config.load_mode = prefLoadMode.value;
  persistConfig("로드 방식 저장됨");
});

prefFallback.addEventListener("change", () => {
  config.fallback_to_macro = prefFallback.checked;
  persistConfig("대체 모드 설정 저장됨");
});

prefTrigger.addEventListener("change", () => {
  config.trigger = prefTrigger.value;
  persistConfig("트리거 설정 저장됨");
});

prefEsc.addEventListener("change", () => {
  config.esc_closes_plugin = prefEsc.checked;
  persistConfig("Esc 역순 닫기 설정 저장됨");
});

prefCloseAll.addEventListener("change", () => {
  config.close_all_shortcut = prefCloseAll.value;
  persistConfig("플러그인 창 전부 닫기 단축키 저장됨");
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
  refreshBridgeStatus(false);
});

document.querySelectorAll(".tab").forEach((tabBtn) => {
  tabBtn.addEventListener("click", () => switchTab(tabBtn.dataset.tab));
});

window.addEventListener("keydown", (e) => {
  if (e.key === "Escape") {
    if (dragState && dragState.dragging) {
      finishDrag(false);
      return;
    }
    invoke("hide_settings");
  }
});

window.addEventListener("focus", () => {
  refreshBridgeStatus(false);
});

async function init() {
  config = await invoke("get_config");
  if (config.items.length > 0) {
    selectedSlot = 0;
  }
  renderAll();

  refreshBridgeStatus(false);
  loadScannedPlugins(false);
  loadColorCollections(false);

  setInterval(() => {
    if (!document.hidden) refreshBridgeStatus(false);
  }, 5000);

  await listen("config-updated", (event) => {
    config = event.payload;
    renderAll();
  });
}

init();
