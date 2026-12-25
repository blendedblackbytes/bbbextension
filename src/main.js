const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const MAX_ITEMS = 12;
const LAYOUT_W = 600;
const LAYOUT_H = 620;
const LAYOUT_CX = 300;
const LAYOUT_CY = 264;
const R_INNER = 50;
const R_OUTER = 154;

let winW = LAYOUT_W;
let winH = LAYOUT_H;
let CX = LAYOUT_CX;
let CY = LAYOUT_CY;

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
const stageEl = document.getElementById("stage");
const radialSvg = document.getElementById("radial-svg");
const guideLayer = document.getElementById("guide-layer");
const slicesLayer = document.getElementById("slices-layer");
const pointerLayer = document.getElementById("pointer-layer");
const ptrLine = document.getElementById("ptr-line");
const ptrHalo = document.getElementById("ptr-halo");
const ptrTip = document.getElementById("ptr-tip");
const centerHub = document.getElementById("center-hub");
const hubLabel = document.getElementById("hub-label");
const hubSub = document.getElementById("hub-sub");
const hubEditBtn = document.getElementById("hub-edit-btn");
const btnAdd = document.getElementById("btn-add");
const countPill = document.getElementById("count-pill");
const btnSplitDrum = document.getElementById("btn-split-drum");
const btnPrefs = document.getElementById("btn-prefs");
const radialToast = document.getElementById("radial-toast");
let toastTimer = null;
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
  esc_closes_plugin: true,
  close_all_shortcut: "shift_esc",
  search_delay_ms: 350,
  load_mode: "bridge",
  fallback_to_macro: true,
  sync_with_ableton: true,
  ableton_user_library: null,
  items: [],
};

let uidCounter = 1;
let itemUids = []; // parallel array of runtime UIDs for config.items
let sliceNodes = new Map(); // uid -> { g, labelWrap, angle }

let editMode = false;
let dockMode = "search"; // "search" | "edit" | "none"
let selectedSlot = null;
let hoveredIdx = -1;
let loadPending = false;
let hubDragActive = false;

// Insert drag-and-drop state
let dragState = null;

// Native-VSync rAF pointer coalescing (automatically matches any monitor Hz / VRR)
let pendingPointer = null;
let pointerRafId = 0;
let lastPtrLen = -1;
let lastPtrColor = "";

// Search state
let searchColorFilter = null;
let searchItems = [];
let kbIdx = 0;
let searchDebounce = null;
let searchSeq = 0;

// =========================================================================
// Geometry & Helpers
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

function syncItemUids(count) {
  while (itemUids.length < count) {
    itemUids.push(uidCounter++);
  }
  if (itemUids.length > count) {
    itemUids.length = count;
  }
}

// =========================================================================
// Center Hub Preview & Directional Stick Pointer
// =========================================================================

function applyCanvasGeometry() {
  stageEl.style.width = `${winW}px`;
  stageEl.style.height = `${winH}px`;
  radialSvg.setAttribute("viewBox", `0 0 ${winW} ${winH}`);
  radialSvg.style.width = `${winW}px`;
  radialSvg.style.height = `${winH}px`;
  centerHub.style.left = `${CX - 48}px`;
  centerHub.style.top = `${CY - 48}px`;
}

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

function cancelPointerRaf() {
  pendingPointer = null;
  if (pointerRafId) {
    cancelAnimationFrame(pointerRafId);
    pointerRafId = 0;
  }
}

function hidePointerStick() {
  pointerLayer.classList.remove("visible");
}

function updatePointerStick(deg, dist, color) {
  // Short directional needle (60..74px): shorter than items (154px) & cleanly below text (~102px)
  const t = Math.min(1, Math.max(0, (dist - R_INNER) / 90));
  const tipLen = Math.round(60 + t * 14);
  if (tipLen !== lastPtrLen) {
    lastPtrLen = tipLen;
    const neg = String(-tipLen);
    ptrLine.setAttribute("y2", neg);
    ptrHalo.setAttribute("cy", neg);
    ptrTip.setAttribute("cy", neg);
  }
  const fillCol = color || "#ffffff";
  if (fillCol !== lastPtrColor) {
    lastPtrColor = fillCol;
    ptrTip.setAttribute("fill", fillCol);
  }
  pointerLayer.style.transform = `translate3d(${CX}px, ${CY}px, 0) rotate(${deg.toFixed(2)}deg)`;
  pointerLayer.classList.add("visible");
}

// =========================================================================
// Load Item
// =========================================================================

function triggerLoadItem(item) {
  if (!item || loadPending) return;
  loadPending = true;
  cancelPointerRaf();
  hidePointerStick();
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
// Persistent Animated Radial Wheel Renderer
// =========================================================================

function renderGuideRing() {
  guideLayer.innerHTML = "";
  if (editMode) {
    const ring = document.createElementNS("http://www.w3.org/2000/svg", "circle");
    ring.setAttribute("class", "edit-ring");
    ring.setAttribute("cx", CX);
    ring.setAttribute("cy", CY);
    ring.setAttribute("r", String(R_OUTER + 8));
    guideLayer.appendChild(ring);
  }
}

function setNodeRotation(node, targetAngleDeg, animate) {
  if (!animate) {
    node.g.classList.add("no-anim");
    node.angle = targetAngleDeg;
    node.g.style.transform = `rotate(${node.angle}deg)`;
    node.labelWrap.style.transform = `rotate(${-node.angle}deg)`;
    // Force reflow so subsequent changes animate cleanly
    node.g.getBoundingClientRect();
    node.g.classList.remove("no-anim");
    return;
  }

  // Shortest-path angular delta across 0°/360° seam
  const delta = ((targetAngleDeg - node.angle + 540) % 360) - 180;
  node.angle += delta;
  node.g.style.transform = `rotate(${node.angle}deg)`;
  node.labelWrap.style.transform = `rotate(${-node.angle}deg)`;
}

function rebuildWheel() {
  const items = config.items || [];
  const count = items.length;
  syncItemUids(count);
  countPill.textContent = `${count} / ${MAX_ITEMS}`;

  renderGuideRing();
  slicesLayer.innerHTML = "";
  sliceNodes.clear();

  // Empty wheel
  if (count === 0) {
    const g = document.createElementNS("http://www.w3.org/2000/svg", "g");
    g.setAttribute("class", "slice empty-slice no-anim");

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

    g.addEventListener("click", (e) => {
      e.stopPropagation();
      if (!editMode) {
        enterEditMode("search");
      } else {
        openDock("search");
      }
    });
    slicesLayer.appendChild(g);
    return;
  }

  // Single item
  if (count === 1) {
    const item = items[0];
    const uid = itemUids[0];
    const g = document.createElementNS("http://www.w3.org/2000/svg", "g");
    let cls = "slice no-anim";
    if (!editMode && hoveredIdx === 0) cls += " hovered";
    if (editMode && selectedSlot === 0) cls += " selected";
    g.setAttribute("class", cls);
    g.dataset.uid = String(uid);
    g.style.transformOrigin = `${CX}px ${CY}px`;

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

    const labelY = CY - (R_INNER + R_OUTER) / 2 + 4;
    const labelWrap = document.createElementNS("http://www.w3.org/2000/svg", "g");
    labelWrap.setAttribute("class", "slice-label-wrap");
    labelWrap.style.transformOrigin = `${CX}px ${labelY}px`;

    const text = document.createElementNS("http://www.w3.org/2000/svg", "text");
    text.setAttribute("x", CX);
    text.setAttribute("y", labelY);
    text.setAttribute("font-size", "13");
    text.textContent = truncateLabel(item.label, 16);
    labelWrap.appendChild(text);
    g.appendChild(labelWrap);

    g.addEventListener("pointerdown", (e) => {
      if (e.button !== 0) return;
      if (editMode) {
        e.stopPropagation();
        selectSlotForEdit(0);
      }
    });
    g.addEventListener("contextmenu", (e) => {
      e.preventDefault();
      if (editMode) removeSlot(0);
    });

    slicesLayer.appendChild(g);
    sliceNodes.set(uid, { g, labelWrap, angle: 0 });
    return;
  }

  // 2..12 slices: draw every wedge centered at 12 o'clock (0°) and rotate via CSS transform!
  const step = 360 / count;
  const gap = count >= 10 ? 1.5 : 2.0;
  const fontSize = count >= 10 ? 10 : count >= 7 ? 11 : 12;
  const maxChars = count >= 10 ? 8 : count >= 7 ? 10 : 13;
  const textRadius = count >= 9 ? (R_INNER + R_OUTER) / 2 + 3 : (R_INNER + R_OUTER) / 2 - 2;
  const wedgeD = describeArcSlice(CX, CY, R_INNER, R_OUTER, -step / 2 + gap / 2, step / 2 - gap / 2);
  const labelY = CY - textRadius;

  items.forEach((item, idx) => {
    const uid = itemUids[idx];
    const angle = idx * step;

    const g = document.createElementNS("http://www.w3.org/2000/svg", "g");
    let cls = "slice";
    if (!editMode && hoveredIdx === idx) cls += " hovered";
    if (editMode && selectedSlot === idx) cls += " selected";
    g.setAttribute("class", cls);
    g.dataset.uid = String(uid);
    g.style.transformOrigin = `${CX}px ${CY}px`;

    const path = document.createElementNS("http://www.w3.org/2000/svg", "path");
    path.setAttribute("d", wedgeD);
    g.appendChild(path);

    const dot = document.createElementNS("http://www.w3.org/2000/svg", "circle");
    dot.setAttribute("class", "slice-dot");
    dot.setAttribute("cx", CX);
    dot.setAttribute("cy", CY - (R_OUTER - 13));
    dot.setAttribute("r", "3.4");
    dot.setAttribute("fill", item.color || "#e4e4e7");
    g.appendChild(dot);

    const labelWrap = document.createElementNS("http://www.w3.org/2000/svg", "g");
    labelWrap.setAttribute("class", "slice-label-wrap");
    labelWrap.style.transformOrigin = `${CX}px ${labelY}px`;

    const text = document.createElementNS("http://www.w3.org/2000/svg", "text");
    text.setAttribute("x", CX);
    text.setAttribute("y", labelY);
    text.setAttribute("font-size", String(fontSize));
    text.textContent = truncateLabel(item.label, maxChars);
    labelWrap.appendChild(text);
    g.appendChild(labelWrap);

    g.addEventListener("pointerdown", (e) => {
      if (e.button !== 0 || !editMode) return;
      e.preventDefault();
      e.stopPropagation();
      const curIdx = itemUids.indexOf(uid);
      if (curIdx === -1) return;
      dragState = {
        uid,
        fromIdx: curIdx,
        targetIdx: curIdx,
        startX: e.clientX,
        startY: e.clientY,
        dragging: false,
        item: config.items[curIdx],
      };
    });

    g.addEventListener("contextmenu", (e) => {
      e.preventDefault();
      if (!editMode) return;
      const curIdx = itemUids.indexOf(uid);
      if (curIdx !== -1) removeSlot(curIdx);
    });

    slicesLayer.appendChild(g);
    const node = { g, labelWrap, angle: 0 };
    sliceNodes.set(uid, node);
    setNodeRotation(node, angle, false);
  });
}

// Smoothly slide slices into their virtual or committed positions WITHOUT rebuilding DOM
function animateSliceOrder(orderedUids, ghostUid = null) {
  const count = orderedUids.length;
  if (count < 2) return;
  const step = 360 / count;

  orderedUids.forEach((uid, slotIdx) => {
    const node = sliceNodes.get(uid);
    if (!node) return;
    setNodeRotation(node, slotIdx * step, true);
    node.g.classList.toggle("insert-ghost", ghostUid !== null && uid === ghostUid);
    node.g.classList.toggle(
      "selected",
      ghostUid === null && editMode && selectedSlot === slotIdx
    );
  });
}

function syncSliceStates() {
  itemUids.forEach((uid, idx) => {
    const node = sliceNodes.get(uid);
    if (!node) return;
    node.g.classList.toggle("hovered", !editMode && idx === hoveredIdx);
    node.g.classList.toggle(
      "selected",
      editMode && !(dragState && dragState.dragging) && idx === selectedSlot
    );
  });
}

// =========================================================================
// Normal Mode: Infinite Directional Hover + Stick Pointer + Click Anywhere
// =========================================================================

function updateNormalDirection(clientX, clientY) {
  if (editMode || loadPending) return;
  const items = config.items || [];
  const count = items.length;
  if (count === 0) {
    hidePointerStick();
    return;
  }

  const { deg, dist } = pointToAngleAndDist(clientX, clientY);
  if (dist <= R_INNER) {
    hidePointerStick();
    if (hoveredIdx !== -1) {
      hoveredIdx = -1;
      clearPreview();
      syncSliceStates();
    }
    return;
  }

  const idx = angleToSliceIndex(deg, count);
  const item = items[idx];

  if (idx !== hoveredIdx) {
    hoveredIdx = idx;
    if (item) {
      showPreview(item.label, item.vendor || "");
    }
    syncSliceStates();
  }

  if (item) {
    updatePointerStick(deg, dist, item.color || "#ffffff");
  }
}

function processPointerFrame() {
  pointerRafId = 0;
  if (!pendingPointer) return;
  const { x, y } = pendingPointer;
  pendingPointer = null;

  // Layout Mode: Insert Drag-and-Drop with live animated reflow
  if (dragState) {
    const moved = Math.hypot(x - dragState.startX, y - dragState.startY);
    if (!dragState.dragging && moved >= 6) {
      dragState.dragging = true;
      document.body.classList.add("is-dragging");
      dragGhostDot.style.background = dragState.item.color || "#e4e4e7";
      dragGhostLabel.textContent = dragState.item.label;
      dragGhost.classList.add("visible");
      const node = sliceNodes.get(dragState.uid);
      if (node) {
        node.g.classList.remove("selected");
        node.g.classList.add("insert-ghost");
      }
      showPreview(dragState.item.label, `#${dragState.fromIdx + 1}`);
    }
    if (dragState.dragging) {
      dragGhost.style.transform = `translate3d(${x}px, ${y}px, 0) translate(-50%, -50%)`;
      const { deg, dist } = pointToAngleAndDist(x, y);
      const count = itemUids.length;
      if (dist > R_INNER * 0.65 && dist < R_OUTER + 115 && count >= 2) {
        const nextTarget = angleToSliceIndex(deg, count);
        if (nextTarget !== dragState.targetIdx) {
          dragState.targetIdx = nextTarget;
          showPreview(dragState.item.label, `#${nextTarget + 1}`);
          const virtualUids = reorderInsert(itemUids, dragState.fromIdx, nextTarget);
          animateSliceOrder(virtualUids, dragState.uid);
        }
      }
    }
    return;
  }

  if (!editMode) {
    updateNormalDirection(x, y);
  }
}

document.addEventListener("pointermove", (e) => {
  pendingPointer = { x: e.clientX, y: e.clientY };
  if (!pointerRafId) {
    pointerRafId = requestAnimationFrame(processPointerFrame);
  }
});

// Normal mode: clicking ANYWHERE outside center hub confirms the hovered directional slice!
document.addEventListener("pointerdown", (e) => {
  if (editMode || e.button !== 0 || loadPending) return;
  if (e.target && e.target.closest && e.target.closest("#hub-edit-btn")) return;

  const items = config.items || [];
  if (items.length === 0) return;

  const { deg, dist } = pointToAngleAndDist(e.clientX, e.clientY);
  if (dist <= R_INNER) {
    // Allow press-on-hub and drag-out-to-select, or plain click-on-hub to cancel
    hubDragActive = true;
    return;
  }

  const idx = angleToSliceIndex(deg, items.length);
  if (idx >= 0 && items[idx]) {
    triggerLoadItem(items[idx]);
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
    itemUids = reorderInsert(itemUids, st.fromIdx, st.targetIdx);
    selectedSlot = st.targetIdx;
    // Slices are already at their animated target positions — just clear ghost & save!
    animateSliceOrder(itemUids, null);
    persistConfig(false);
  } else {
    // Smoothly glide everything back to original slots on cancel
    animateSliceOrder(itemUids, null);
  }
}

window.addEventListener("pointerup", (e) => {
  if (dragState) {
    finishDrag(true);
    return;
  }
  if (hubDragActive) {
    hubDragActive = false;
    if (!editMode && !loadPending) {
      const { deg, dist } = pointToAngleAndDist(e.clientX, e.clientY);
      const items = config.items || [];
      if (dist > R_INNER && items.length > 0) {
        const idx = angleToSliceIndex(deg, items.length);
        if (idx >= 0 && items[idx]) {
          triggerLoadItem(items[idx]);
          return;
        }
      }
      invoke("hide_menu");
    }
  }
});

window.addEventListener("pointercancel", () => {
  hubDragActive = false;
  finishDrag(false);
});

// =========================================================================
// Layout Mode & Bottom Dock
// =========================================================================

async function enterEditMode(initialDock = "search", alreadySized = false) {
  editMode = true;
  loadPending = false;
  hubDragActive = false;
  hoveredIdx = -1;
  cancelPointerRaf();
  hidePointerStick();
  clearPreview();
  if (!alreadySized) {
    // Resize & center native window first to avoid a 1-frame jump on the full-monitor canvas
    await invoke("set_editing_mode", { editing: true });
    if (!editMode) return;
  }
  document.body.classList.add("edit-mode");
  winW = LAYOUT_W;
  winH = LAYOUT_H;
  CX = LAYOUT_CX;
  CY = LAYOUT_CY;
  applyCanvasGeometry();
  rebuildWheel();
  openDock(initialDock);
}

function exitEditMode(hideAfter = true) {
  editMode = false;
  dragState = null;
  selectedSlot = null;
  dockMode = "none";
  cancelPointerRaf();
  hidePointerStick();
  document.body.classList.remove("edit-mode", "is-dragging");
  dragGhost.classList.remove("visible");
  searchPanel.classList.remove("active");
  editPanel.classList.remove("active");
  clearPreview();
  invoke("set_editing_mode", { editing: false });
  if (hideAfter) {
    invoke("hide_menu");
  } else {
    rebuildWheel();
  }
}

function openDock(mode) {
  dockMode = mode;
  searchPanel.classList.toggle("active", mode === "search");
  editPanel.classList.toggle("active", mode === "edit");

  if (mode === "search") {
    selectedSlot = null;
    syncSliceStates();
    renderSearchColorDots();
    searchInput.focus();
    searchInput.select();
    runSearch();
  } else if (mode === "edit" && selectedSlot !== null && config.items[selectedSlot]) {
    const item = config.items[selectedSlot];
    editLabel.value = item.label || "";
    renderEditColorDots(item.color || PALETTE[0]);
    syncSliceStates();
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

let pendingLocalConfigEvents = 0;
let saveInFlight = false;
let saveQueued = false;

function persistConfig(rebuild = true) {
  // Update UI immediately from local optimistic state
  if (rebuild) rebuildWheel();
  if (dockMode === "search") renderSearchResults();

  if (saveInFlight) {
    saveQueued = true;
    return;
  }
  void flushConfigSave();
}

async function flushConfigSave() {
  saveInFlight = true;
  try {
    do {
      saveQueued = false;
      const snapshot = JSON.parse(JSON.stringify(config));
      pendingLocalConfigEvents += 1;
      try {
        const saved = await invoke("save_config", { newConfig: snapshot });
        if (!saveQueued) {
          config = saved;
        }
      } catch (_) {
        pendingLocalConfigEvents = Math.max(0, pendingLocalConfigEvents - 1);
      }
    } while (saveQueued);
  } finally {
    saveInFlight = false;
  }
}

function removeSlot(idx) {
  if (idx < 0 || idx >= config.items.length) return;
  config.items.splice(idx, 1);
  itemUids.splice(idx, 1);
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
  persistConfig(true);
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
  itemUids.push(uidCounter++);
  persistConfig(true);
}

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
      persistConfig(true);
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

function updateSearchHighlight(scrollIntoView = false) {
  const rows = searchResults.children;
  for (let idx = 0; idx < rows.length; idx++) {
    rows[idx].classList.toggle("kb-active", idx === kbIdx);
  }
  if (scrollIntoView && rows[kbIdx]) {
    rows[kbIdx].scrollIntoView({ block: "nearest" });
  }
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
      updateSearchHighlight(false);
    });
    row.addEventListener("click", () => toggleCatalogItem(item));
    searchResults.appendChild(row);
  });
}

// =========================================================================
// Event Bindings
// =========================================================================

hubEditBtn.addEventListener("pointerdown", (e) => {
  e.stopPropagation();
});
hubEditBtn.addEventListener("click", (e) => {
  e.stopPropagation();
  enterEditMode("search");
});

centerHub.addEventListener("click", () => {
  if (editMode) {
    openDock("search");
  }
});

document.addEventListener("contextmenu", (e) => {
  if (!editMode) {
    e.preventDefault();
    enterEditMode("search");
  }
});

function showRadialToast(msg) {
  radialToast.textContent = msg;
  radialToast.classList.add("show");
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => radialToast.classList.remove("show"), 2000);
}

btnSplitDrum.addEventListener("click", async () => {
  if (btnSplitDrum.disabled) return;
  btnSplitDrum.disabled = true;
  const origText = btnSplitDrum.textContent;
  btnSplitDrum.textContent = "분리 중...";
  try {
    const res = await invoke("split_drum_rack");
    if (!res.ok) {
      showRadialToast(res.message || "분리 실패");
    }
  } catch (err) {
    showRadialToast(String(err));
  } finally {
    btnSplitDrum.disabled = false;
    btnSplitDrum.textContent = origText;
  }
});

btnAdd.addEventListener("click", () => openDock("search"));
btnPrefs.addEventListener("click", () => {
  editMode = false;
  dragState = null;
  selectedSlot = null;
  dockMode = "none";
  cancelPointerRaf();
  hidePointerStick();
  document.body.classList.remove("edit-mode", "is-dragging");
  dragGhost.classList.remove("visible");
  searchPanel.classList.remove("active");
  editPanel.classList.remove("active");
  clearPreview();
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
      updateSearchHighlight(true);
    }
  } else if (e.key === "ArrowUp") {
    e.preventDefault();
    if (searchItems.length) {
      kbIdx = (kbIdx - 1 + searchItems.length) % searchItems.length;
      updateSearchHighlight(true);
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
    persistConfig(true);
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
    cancelPointerRaf();
    hidePointerStick();
    invoke("hide_menu");
  }
});

let lastEscHandledAt = 0;

function handleEscInWindow() {
  const now = performance.now();
  if (now - lastEscHandledAt < 50) return;
  lastEscHandledAt = now;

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
  hidePointerStick();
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
  rebuildWheel();

  await listen("config-updated", (event) => {
    if (pendingLocalConfigEvents > 0) {
      pendingLocalConfigEvents -= 1;
      if (!saveInFlight && !saveQueued) {
        config = event.payload;
      }
      return;
    }
    config = event.payload;
    rebuildWheel();
    if (dockMode === "search") renderSearchResults();
  });

  await listen("radial-opened", (event) => {
    const p = event.payload || {};
    const isEdit = Boolean(p.edit);
    loadPending = false;
    hubDragActive = false;
    hoveredIdx = -1;
    hidePointerStick();
    clearPreview();

    if (isEdit) {
      enterEditMode("search", true);
    } else {
      editMode = false;
      document.body.classList.remove("edit-mode", "is-dragging");
      searchPanel.classList.remove("active");
      editPanel.classList.remove("active");

      winW = Number(p.winW) || window.innerWidth || LAYOUT_W;
      winH = Number(p.winH) || window.innerHeight || LAYOUT_H;
      const rawCx = typeof p.cx === "number" ? p.cx : winW / 2;
      const rawCy = typeof p.cy === "number" ? p.cy : winH / 2;
      const pad = R_OUTER + 24;
      CX = Math.max(pad, Math.min(winW - pad, rawCx));
      CY = Math.max(pad, Math.min(winH - pad, rawCy));
      applyCanvasGeometry();
      rebuildWheel();
    }
  });

  await listen("radial-esc", () => {
    handleEscInWindow();
  });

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
      itemUids.push(uidCounter++);
      added = true;
    }
    if (added) persistConfig(true);
  });
}

init();
