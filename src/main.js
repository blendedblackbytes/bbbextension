const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const MAX_ITEMS = 12;
const CX = 270;
const CY = 232;
const R_INNER = 50;
const R_OUTER = 154;
const R_FLICK = 160;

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

const ABLETON_COLORS = [
  "#f87171",
  "#fb923c",
  "#facc15",
  "#4ade80",
  "#60a5fa",
  "#c084fc",
  "#94a3b8",
];

// DOM
const svg = document.getElementById("radial-svg");
const centerHub = document.getElementById("center-hub");
const hubLabel = document.getElementById("hub-label");
const hubSub = document.getElementById("hub-sub");
const hubEditBtn = document.getElementById("hub-edit-btn");
const btnAdd = document.getElementById("btn-add");
const countPill = document.getElementById("count-pill");
const btnPrefs = document.getElementById("btn-prefs");
const btnDone = document.getElementById("btn-done");
const searchPanel = document.getElementById("search-panel");
const searchInput = document.getElementById("search-input");
const colorDots = document.getElementById("color-dots");
const searchResults = document.getElementById("search-results");
const editPanel = document.getElementById("edit-panel");
const editLabel = document.getElementById("edit-label");
const editColors = document.getElementById("edit-colors");
const btnSlotDel = document.getElementById("btn-slot-del");
const dragGhost = document.getElementById("drag-ghost");
const dragGhostDot = document.getElementById("drag-ghost-dot");
const dragGhostLabel = document.getElementById("drag-ghost-label");

// State
let config = {
  trigger: "middle_click",
  flick_select: true,
  esc_closes_plugin: true,
  close_all_shortcut: "shift_esc",
  search_delay_ms: 350,
  load_mode: "bridge",
  fallback_to_macro: true,
  ableton_user_library: null,
  items: [],
};

let editMode = false;
let dockMode = "search"; // "search" | "edit" | "none"
let selectedSlot = null;
let hoveredIdx = -1;
let flickArmed = false;
let flickTriggered = false;
let armTimer = null;

// Insert drag-and-drop state
let dragState = null;

// Search state
let searchColorFilter = null; // null | 0..6
let searchItems = [];
let kbIdx = 0;
let searchDebounce = null;
let searchSeq = 0;

// =========================================================================
// Geometry Helpers
// =========================================================================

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

function truncateLabel(str, maxLen) {
  if (!str) return "";
  return str.length > maxLen ? str.slice(0, maxLen - 1) + "…" : str;
}

function pointToAngleAndDist(clientX, clientY) {
  const dx = clientX - CX;
  const dy = clientY - CY;
  const dist = Math.hypot(dx, dy);
  const deg = ((Math.atan2(dy, dx) * 180) / Math.PI + 90 + 360) % 360;
  return { deg, dist };
}

function angleToSliceIndex(deg, count) {
  if (count <= 0) return -1;
  if (count === 1) return 0;
  const step = 360 / count;
  const shifted = (deg + step / 2) % 360;
  return Math.floor(shifted / step) % count;
}

function reorderInsert(arr, fromIdx, toIdx) {
  const copy = arr.slice();
  const [moved] = copy.splice(fromIdx, 1);
  copy.splice(toIdx, 0, moved);
  return copy;
}

// =========================================================================
// Center Hub Preview
// =========================================================================

function showPreview(label, subText) {
  hubLabel.textContent = label || "";
  if (subText) {
    hubSub.textContent = subText;
    hubSub.classList.add("has-sub");
  } else {
    hubSub.textContent = "";
    hubSub.classList.remove("has-sub");
  }
  centerHub.classList.add("previewing");
}

function clearPreview() {
  centerHub.classList.remove("previewing");
}

// =========================================================================
// Load Item
// =========================================================================

function triggerLoadItem(item) {
  if (!item || flickTriggered) return;
  flickTriggered = true;
  flickArmed = false;
  invoke("load_plugin", {
    query: item.search_query,
    label: item.label || item.search_query,
    devId: item.dev_id || null,
    vendor: item.vendor || null,
    uri: item.uri || null,
    resultIndex: item.result_index || 1,
  });
}

// =========================================================================
// Radial Menu Rendering (Normal + Live Insert-Preview Drag)
// =========================================================================

function getRenderedItems() {
  const items = config.items || [];
  if (
    dragState &&
    dragState.dragging &&
    dragState.targetIdx !== null &&
    dragState.targetIdx !== dragState.fromIdx
  ) {
    return reorderInsert(items, dragState.fromIdx, dragState.targetIdx);
  }
  return items;
}

function renderWheel() {
  const items = getRenderedItems();
  const count = items.length;
  countPill.textContent = `${count} / ${MAX_ITEMS}`;
  svg.innerHTML = "";

  // Subtle flick boundary or edit guide ring
  if (editMode) {
    const ring = document.createElementNS("http://www.w3.org/2000/svg", "circle");
    ring.setAttribute("class", "edit-ring");
    ring.setAttribute("cx", CX);
    ring.setAttribute("cy", CY);
    ring.setAttribute("r", String(R_OUTER + 8));
    svg.appendChild(ring);
  } else if (config.flick_select && count > 0) {
    const ring = document.createElementNS("http://www.w3.org/2000/svg", "circle");
    ring.setAttribute("class", "flick-ring");
    ring.setAttribute("cx", CX);
    ring.setAttribute("cy", CY);
    ring.setAttribute("r", String(R_FLICK));
    svg.appendChild(ring);
  }

  // Empty wheel
  if (count === 0) {
    const g = document.createElementNS("http://www.w3.org/2000/svg", "g");
    g.setAttribute("class", "slice empty-slice");

    const path = document.createElementNS("http://www.w3.org/2000/svg", "path");
    path.setAttribute("d", describeFullDonut(CX, CY, R_INNER, R_OUTER));
    path.setAttribute("fill-rule", "evenodd");
    g.appendChild(path);

    const t = document.createElementNS("http://www.w3.org/2000/svg", "text");
    t.setAttribute("x", CX);
    t.setAttribute("y", CY - (R_INNER + R_OUTER) / 2);
    t.setAttribute("font-size", "16");
    t.textContent = "+";
    g.appendChild(t);

    g.addEventListener("click", () => {
      if (!editMode) {
        enterEditMode("search");
      } else {
        openDock("search");
      }
    });
    svg.appendChild(g);
    return;
  }

  // Single item
  if (count === 1) {
    const item = items[0];
    const g = document.createElementNS("http://www.w3.org/2000/svg", "g");
    let cls = "slice";
    if (!editMode && hoveredIdx === 0) cls += " hovered";
    if (editMode && selectedSlot === 0) cls += " selected";
    g.setAttribute("class", cls);
    g.dataset.idx = "0";

    const path = document.createElementNS("http://www.w3.org/2000/svg", "path");
    path.setAttribute("d", describeFullDonut(CX, CY, R_INNER, R_OUTER));
    path.setAttribute("fill-rule", "evenodd");
    g.appendChild(path);

    const dot = document.createElementNS("http://www.w3.org/2000/svg", "circle");
    dot.setAttribute("class", "slice-dot");
    dot.setAttribute("cx", CX);
    dot.setAttribute("cy", CY - R_OUTER + 16);
    dot.setAttribute("r", "4");
    dot.setAttribute("fill", item.color || "#e4e4e7");
    g.appendChild(dot);

    const text = document.createElementNS("http://www.w3.org/2000/svg", "text");
    text.setAttribute("x", CX);
    text.setAttribute("y", CY - (R_INNER + R_OUTER) / 2 + 4);
    text.setAttribute("font-size", "13");
    text.textContent = truncateLabel(item.label, 16);
    g.appendChild(text);

    g.addEventListener("click", () => {
      if (editMode) {
        selectSlotForEdit(0);
      } else {
        triggerLoadItem(item);
      }
    });
    svg.appendChild(g);
    return;
  }

  // 2..12 slices
  const step = 360 / count;
  const gap = count >= 10 ? 1.5 : 2.0;
  const fontSize = count >= 10 ? 10 : count >= 7 ? 11 : 12;
  const maxChars = count >= 10 ? 8 : count >= 7 ? 10 : 13;
  const textRadius = count >= 9 ? (R_INNER + R_OUTER) / 2 + 3 : (R_INNER + R_OUTER) / 2 - 2;

  const ghostIdx =
    dragState && dragState.dragging
      ? dragState.targetIdx !== null
        ? dragState.targetIdx
        : dragState.fromIdx
      : -1;

  items.forEach((item, idx) => {
    const offset = -step / 2;
    const startAngle = offset + idx * step + gap / 2;
    const endAngle = offset + (idx + 1) * step - gap / 2;
    const midAngle = (startAngle + endAngle) / 2;

    const g = document.createElementNS("http://www.w3.org/2000/svg", "g");
    let cls = "slice";
    if (idx === ghostIdx) {
      cls += " insert-ghost";
    } else if (!editMode && hoveredIdx === idx) {
      cls += " hovered";
    } else if (editMode && selectedSlot === idx && !(dragState && dragState.dragging)) {
      cls += " selected";
    }
    g.setAttribute("class", cls);
    g.dataset.idx = String(idx);

    const path = document.createElementNS("http://www.w3.org/2000/svg", "path");
    path.setAttribute("d", describeArcSlice(CX, CY, R_INNER, R_OUTER, startAngle, endAngle));
    g.appendChild(path);

    const dotPos = polarToCartesian(CX, CY, R_OUTER - 13, midAngle);
    const dot = document.createElementNS("http://www.w3.org/2000/svg", "circle");
    dot.setAttribute("class", "slice-dot");
    dot.setAttribute("cx", dotPos.x);
    dot.setAttribute("cy", dotPos.y);
    dot.setAttribute("r", "3.4");
    dot.setAttribute("fill", item.color || "#e4e4e7");
    g.appendChild(dot);

    const textPos = polarToCartesian(CX, CY, textRadius, midAngle);
    const text = document.createElementNS("http://www.w3.org/2000/svg", "text");
    text.setAttribute("x", textPos.x);
    text.setAttribute("y", textPos.y);
    text.setAttribute("font-size", String(fontSize));
    text.textContent = truncateLabel(item.label, maxChars);
    g.appendChild(text);

    g.addEventListener("pointerdown", (e) => {
      if (e.button !== 0) return;
      if (!editMode) {
        triggerLoadItem(item);
        return;
      }
      e.preventDefault();
      dragState = {
        fromIdx: idx,
        targetIdx: idx,
        startX: e.clientX,
        startY: e.clientY,
        dragging: false,
        item,
      };
    });

    g.addEventListener("contextmenu", (e) => {
      e.preventDefault();
      if (editMode) {
        removeSlot(idx);
      }
    });

    svg.appendChild(g);
  });
}

// =========================================================================
// Normal Mode: Direction Hover & Flick/Crossing Gesture
// =========================================================================

function updateNormalHover(clientX, clientY) {
  if (editMode || flickTriggered) return;
  const items = config.items || [];
  const count = items.length;
  if (count === 0) return;

  const { deg, dist } = pointToAngleAndDist(clientX, clientY);
  if (dist <= R_INNER) {
    if (hoveredIdx !== -1) {
      hoveredIdx = -1;
      clearPreview();
      syncHoverClasses();
    }
    return;
  }

  const idx = angleToSliceIndex(deg, count);
  if (idx !== hoveredIdx) {
    hoveredIdx = idx;
    const item = items[idx];
    if (item) {
      showPreview(item.label, item.vendor || "");
    }
    syncHoverClasses();
  }

  // Flick / Crossing select: moving past outer edge immediately loads that slice
  if (config.flick_select && flickArmed && dist >= R_FLICK && idx >= 0 && items[idx]) {
    triggerLoadItem(items[idx]);
  }
}

function syncHoverClasses() {
  svg.querySelectorAll(".slice").forEach((el) => {
    const idx = Number(el.dataset.idx);
    el.classList.toggle("hovered", idx === hoveredIdx);
  });
}

document.addEventListener("pointermove", (e) => {
  if (dragState) {
    const moved = Math.hypot(e.clientX - dragState.startX, e.clientY - dragState.startY);
    if (!dragState.dragging && moved >= 6) {
      dragState.dragging = true;
      document.body.classList.add("is-dragging");
      dragGhostDot.style.background = dragState.item.color || "#e4e4e7";
      dragGhostLabel.textContent = dragState.item.label;
      dragGhost.classList.add("visible");
      renderWheel();
    }
    if (dragState.dragging) {
      dragGhost.style.left = `${e.clientX}px`;
      dragGhost.style.top = `${e.clientY}px`;
      const { deg, dist } = pointToAngleAndDist(e.clientX, e.clientY);
      const count = config.items.length;
      if (dist > R_INNER * 0.7 && dist < R_OUTER + 95 && count >= 2) {
        const nextTarget = angleToSliceIndex(deg, count);
        if (nextTarget !== dragState.targetIdx) {
          dragState.targetIdx = nextTarget;
          showPreview(dragState.item.label, `#${nextTarget + 1}`);
          renderWheel();
        }
      }
    }
    return;
  }

  if (!editMode) {
    updateNormalHover(e.clientX, e.clientY);
  }
});

// Ultra-fast flick safety: if cursor whips out of window before pointermove at R_FLICK
document.addEventListener("mouseleave", (e) => {
  if (editMode || flickTriggered || !config.flick_select || !flickArmed) return;
  const items = config.items || [];
  if (items.length === 0) return;
  const { deg, dist } = pointToAngleAndDist(e.clientX, e.clientY);
  if (dist >= R_OUTER - 12) {
    const idx = angleToSliceIndex(deg, items.length);
    if (idx >= 0 && items[idx]) {
      triggerLoadItem(items[idx]);
    }
  }
});

function finishDrag(commit) {
  if (!dragState) return;
  const st = dragState;
  dragState = null;
  document.body.classList.remove("is-dragging");
  dragGhost.classList.remove("visible");
  clearPreview();

  if (!st.dragging) {
    selectSlotForEdit(st.fromIdx);
    return;
  }

  if (
    commit &&
    st.targetIdx !== null &&
    st.targetIdx !== st.fromIdx &&
    st.targetIdx < config.items.length
  ) {
    config.items = reorderInsert(config.items, st.fromIdx, st.targetIdx);
    selectedSlot = st.targetIdx;
    persistConfig();
  } else {
    renderWheel();
  }
}

window.addEventListener("pointerup", () => finishDrag(true));
window.addEventListener("pointercancel", () => finishDrag(false));

// =========================================================================
// Layout Mode & Bottom Dock (1-Line Spotlight Search + Inline Micro-Editor)
// =========================================================================

function enterEditMode(initialDock = "search") {
  editMode = true;
  flickArmed = false;
  flickTriggered = false;
  hoveredIdx = -1;
  clearPreview();
  document.body.classList.add("edit-mode");
  invoke("set_editing_mode", { editing: true });
  renderWheel();
  openDock(initialDock);
}

function exitEditMode(hideAfter = true) {
  editMode = false;
  dragState = null;
  selectedSlot = null;
  dockMode = "none";
  document.body.classList.remove("edit-mode", "is-dragging");
  dragGhost.classList.remove("visible");
  searchPanel.classList.remove("active");
  editPanel.classList.remove("active");
  clearPreview();
  invoke("set_editing_mode", { editing: false });
  if (hideAfter) {
    invoke("hide_menu");
  } else {
    renderWheel();
  }
}

function openDock(mode) {
  dockMode = mode;
  searchPanel.classList.toggle("active", mode === "search");
  editPanel.classList.toggle("active", mode === "edit");

  if (mode === "search") {
    selectedSlot = null;
    renderWheel();
    renderSearchColorDots();
    searchInput.focus();
    searchInput.select();
    runSearch();
  } else if (mode === "edit" && selectedSlot !== null && config.items[selectedSlot]) {
    const item = config.items[selectedSlot];
    editLabel.value = item.label || "";
    renderEditColorDots(item.color || PALETTE[0]);
    renderWheel();
  }
}

function selectSlotForEdit(idx) {
  if (idx < 0 || idx >= config.items.length) return;
  selectedSlot = idx;
  openDock("edit");
}

function findExistingIdx(searchQuery, devId, uri) {
  if (uri) {
    const u = uri.trim().toLowerCase();
    const byUri = config.items.findIndex((it) => it.uri && it.uri.trim().toLowerCase() === u);
    if (byUri !== -1) return byUri;
  }
  if (devId) {
    const d = devId.trim().toLowerCase();
    const byDev = config.items.findIndex((it) => it.dev_id && it.dev_id.trim().toLowerCase() === d);
    if (byDev !== -1) return byDev;
  }
  const q = (searchQuery || "").trim().toLowerCase();
  if (!q) return -1;
  return config.items.findIndex((it) => (it.search_query || "").trim().toLowerCase() === q);
}

async function persistConfig() {
  try {
    config = await invoke("save_config", { newConfig: config });
    renderWheel();
    if (dockMode === "search") renderSearchResults();
  } catch (_) {}
}

function removeSlot(idx) {
  if (idx < 0 || idx >= config.items.length) return;
  config.items.splice(idx, 1);
  if (config.items.length === 0) {
    selectedSlot = null;
    if (editMode) openDock("search");
  } else if (selectedSlot !== null) {
    if (selectedSlot === idx) {
      selectedSlot = null;
      openDock("search");
    } else if (idx < selectedSlot) {
      selectedSlot -= 1;
    }
  }
  persistConfig();
}

function toggleCatalogItem(cat) {
  const existing = findExistingIdx(cat.search_query, cat.dev_id, cat.uri);
  if (existing !== -1) {
    removeSlot(existing);
    return;
  }
  if (config.items.length >= MAX_ITEMS) return;

  config.items.push({
    label: cat.name,
    search_query: cat.search_query,
    result_index: 1,
    color: cat.color_hex || PALETTE[0],
    dev_id: cat.dev_id || null,
    vendor: cat.vendor || null,
    uri: cat.uri || null,
  });
  persistConfig();
}

// Color Filter Dots (Search)
function renderSearchColorDots() {
  colorDots.innerHTML = "";
  ABLETON_COLORS.forEach((hex, idx) => {
    const d = document.createElement("span");
    d.className = "c-dot" + (searchColorFilter === idx ? " active" : "");
    d.style.background = hex;
    d.addEventListener("click", () => {
      searchColorFilter = searchColorFilter === idx ? null : idx;
      renderSearchColorDots();
      runSearch();
    });
    colorDots.appendChild(d);
  });
}

// Color Picker Dots (Inline Slot Edit)
function renderEditColorDots(activeHex) {
  editColors.innerHTML = "";
  PALETTE.forEach((hex) => {
    const d = document.createElement("span");
    d.className = "c-dot" + (hex === activeHex ? " active" : "");
    d.style.background = hex;
    d.addEventListener("click", () => {
      if (selectedSlot === null || !config.items[selectedSlot]) return;
      config.items[selectedSlot].color = hex;
      renderEditColorDots(hex);
      persistConfig();
    });
    editColors.appendChild(d);
  });
}

async function runSearch() {
  const seq = ++searchSeq;
  const q = searchInput.value.trim();
  if (!q && searchColorFilter === null) {
    searchItems = [];
    searchResults.innerHTML = "";
    return;
  }
  try {
    const items = await invoke("search_catalog", {
      query: q,
      colorIndex: searchColorFilter,
    });
    if (seq !== searchSeq) return;
    searchItems = items || [];
    kbIdx = 0;
    renderSearchResults();
  } catch (_) {}
}

function renderSearchResults() {
  searchResults.innerHTML = "";
  if (!searchItems.length) return;

  searchItems.forEach((item, i) => {
    const existing = findExistingIdx(item.search_query, item.dev_id, item.uri);
    const row = document.createElement("div");
    row.className =
      "res-row" +
      (existing !== -1 ? " registered" : "") +
      (i === kbIdx ? " kb-active" : "");

    const left = document.createElement("div");
    left.className = "res-left";

    const dot = document.createElement("span");
    dot.className = "dot";
    dot.style.background = item.color_hex || "#52525b";
    left.appendChild(dot);

    const name = document.createElement("span");
    name.className = "res-name";
    name.textContent = item.name;
    left.appendChild(name);

    const sub = document.createElement("span");
    sub.className = "res-sub";
    sub.textContent = item.sub || item.kind || "";

    const mark = document.createElement("span");
    mark.className = "res-mark";
    mark.textContent = existing !== -1 ? "✓" : "+";

    row.append(left, sub, mark);
    row.addEventListener("mouseenter", () => {
      kbIdx = i;
      searchResults.querySelectorAll(".res-row").forEach((el, idx) => {
        el.classList.toggle("kb-active", idx === kbIdx);
      });
    });
    row.addEventListener("click", () => toggleCatalogItem(item));
    searchResults.appendChild(row);
  });
}

// =========================================================================
// Event Bindings
// =========================================================================

hubEditBtn.addEventListener("click", (e) => {
  e.stopPropagation();
  enterEditMode("search");
});

centerHub.addEventListener("click", () => {
  if (editMode) {
    openDock("search");
  } else {
    invoke("hide_menu");
  }
});

centerHub.addEventListener("contextmenu", (e) => {
  e.preventDefault();
  if (!editMode) {
    enterEditMode("search");
  }
});

btnAdd.addEventListener("click", () => openDock("search"));
btnPrefs.addEventListener("click", () => {
  editMode = false;
  document.body.classList.remove("edit-mode");
  invoke("set_editing_mode", { editing: false });
  invoke("open_settings");
});
btnDone.addEventListener("click", () => exitEditMode(true));

searchInput.addEventListener("input", () => {
  clearTimeout(searchDebounce);
  searchDebounce = setTimeout(runSearch, 70);
});

searchInput.addEventListener("keydown", (e) => {
  if (e.key === "ArrowDown") {
    e.preventDefault();
    if (searchItems.length) {
      kbIdx = (kbIdx + 1) % searchItems.length;
      renderSearchResults();
      const activeEl = searchResults.children[kbIdx];
      if (activeEl) activeEl.scrollIntoView({ block: "nearest" });
    }
  } else if (e.key === "ArrowUp") {
    e.preventDefault();
    if (searchItems.length) {
      kbIdx = (kbIdx - 1 + searchItems.length) % searchItems.length;
      renderSearchResults();
      const activeEl = searchResults.children[kbIdx];
      if (activeEl) activeEl.scrollIntoView({ block: "nearest" });
    }
  } else if (e.key === "Enter") {
    e.preventDefault();
    if (searchItems[kbIdx]) {
      toggleCatalogItem(searchItems[kbIdx]);
    } else if (searchInput.value.trim()) {
      const q = searchInput.value.trim();
      toggleCatalogItem({
        name: q,
        search_query: q,
        sub: "",
        kind: "Item",
        vendor: null,
        dev_id: null,
        uri: null,
        color_hex: PALETTE[0],
      });
    }
  }
});

function commitLabelEdit() {
  if (selectedSlot === null || !config.items[selectedSlot]) return;
  const val = editLabel.value.trim();
  if (val && val !== config.items[selectedSlot].label) {
    config.items[selectedSlot].label = val;
    persistConfig();
  }
}

editLabel.addEventListener("keydown", (e) => {
  if (e.key === "Enter") {
    e.preventDefault();
    commitLabelEdit();
    editLabel.blur();
  }
});
editLabel.addEventListener("blur", commitLabelEdit);

btnSlotDel.addEventListener("click", () => {
  if (selectedSlot !== null) removeSlot(selectedSlot);
});

window.addEventListener("blur", () => {
  if (!editMode) {
    invoke("hide_menu");
  }
});

function handleEscInWindow() {
  if (dragState && dragState.dragging) {
    finishDrag(false);
    return;
  }
  if (editMode) {
    if (dockMode === "search" && (searchInput.value || searchColorFilter !== null)) {
      searchInput.value = "";
      searchColorFilter = null;
      renderSearchColorDots();
      searchResults.innerHTML = "";
      searchItems = [];
      return;
    }
    exitEditMode(true);
    return;
  }
  invoke("hide_menu");
}

window.addEventListener("keydown", (e) => {
  if (e.key === "Escape") {
    e.preventDefault();
    handleEscInWindow();
  }
});

// =========================================================================
// Init & Tauri Listeners
// =========================================================================

async function init() {
  config = await invoke("get_config");
  renderWheel();

  await listen("config-updated", (event) => {
    config = event.payload;
    renderWheel();
  });

  await listen("radial-opened", (event) => {
    const isEdit = Boolean(event.payload && event.payload.edit);
    clearTimeout(armTimer);
    flickArmed = false;
    flickTriggered = false;
    hoveredIdx = -1;
    clearPreview();

    if (isEdit) {
      enterEditMode("search");
    } else {
      editMode = false;
      document.body.classList.remove("edit-mode", "is-dragging");
      searchPanel.classList.remove("active");
      editPanel.classList.remove("active");
      renderWheel();
      armTimer = setTimeout(() => {
        flickArmed = true;
      }, 90);
    }
  });

  await listen("radial-esc", () => {
    handleEscInWindow();
  });

  // OS File Explorer / Finder drag-and-drop (.adg / .adv / .amxd / .vstpreset)
  await listen("files-dropped", (event) => {
    if (!editMode) return;
    const dropped = event.payload || [];
    let added = false;
    for (const [name, kind] of dropped) {
      if (config.items.length >= MAX_ITEMS) break;
      if (findExistingIdx(name, null, null) !== -1) continue;
      config.items.push({
        label: name,
        search_query: name,
        result_index: 1,
        color: kind === "Rack" ? "#f87171" : PALETTE[0],
        dev_id: null,
        vendor: null,
        uri: null,
      });
      added = true;
    }
    if (added) persistConfig();
  });
}

init();
