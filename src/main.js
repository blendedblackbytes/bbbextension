const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const svg = document.getElementById("radial-svg");
const centerHub = document.getElementById("center-hub");
const hubLabel = document.getElementById("hub-label");
const hubSub = document.getElementById("hub-sub");
const managePill = document.getElementById("manage-pill");

const CX = 220;
const CY = 220;
const R_INNER = 56;
const R_OUTER = 176;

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
  // Two 180-degree arcs for outer circle + two 180-degree arcs for inner cutout (even-odd)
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

function showPreview(label, subText) {
  hubLabel.textContent = label;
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

function renderMenu(items) {
  svg.innerHTML = "";
  clearPreview();

  const count = items ? items.length : 0;

  // Empty state: prompt to register first plugin
  if (count === 0) {
    const g = document.createElementNS("http://www.w3.org/2000/svg", "g");
    g.setAttribute("class", "slice empty-slice");

    const path = document.createElementNS("http://www.w3.org/2000/svg", "path");
    path.setAttribute("d", describeFullDonut(CX, CY, R_INNER, R_OUTER));
    path.setAttribute("fill-rule", "evenodd");
    g.appendChild(path);

    const textTop = document.createElementNS("http://www.w3.org/2000/svg", "text");
    textTop.setAttribute("x", CX);
    textTop.setAttribute("y", CY - (R_INNER + R_OUTER) / 2);
    textTop.setAttribute("font-size", "13");
    textTop.textContent = "+ 플러그인 등록하기";
    g.appendChild(textTop);

    const textBot = document.createElementNS("http://www.w3.org/2000/svg", "text");
    textBot.setAttribute("x", CX);
    textBot.setAttribute("y", CY + (R_INNER + R_OUTER) / 2);
    textBot.setAttribute("font-size", "11");
    textBot.setAttribute("fill", "#a1a1aa");
    textBot.textContent = "클릭해서 메뉴 구성 (최대 12개)";
    g.appendChild(textBot);

    g.addEventListener("mouseenter", () => showPreview("플러그인 추가", "0 / 12"));
    g.addEventListener("mouseleave", clearPreview);
    g.addEventListener("click", () => invoke("open_settings"));

    svg.appendChild(g);
    return;
  }

  // Single item: full ring
  if (count === 1) {
    const item = items[0];
    const g = document.createElementNS("http://www.w3.org/2000/svg", "g");
    g.setAttribute("class", "slice");

    const path = document.createElementNS("http://www.w3.org/2000/svg", "path");
    path.setAttribute("d", describeFullDonut(CX, CY, R_INNER, R_OUTER));
    path.setAttribute("fill-rule", "evenodd");
    g.appendChild(path);

    const dot = document.createElementNS("http://www.w3.org/2000/svg", "circle");
    dot.setAttribute("class", "slice-dot");
    dot.setAttribute("cx", CX);
    dot.setAttribute("cy", CY - R_OUTER + 18);
    dot.setAttribute("r", "4.5");
    dot.setAttribute("fill", item.color || "#e4e4e7");
    g.appendChild(dot);

    const text = document.createElementNS("http://www.w3.org/2000/svg", "text");
    text.setAttribute("x", CX);
    text.setAttribute("y", CY - (R_INNER + R_OUTER) / 2 + 4);
    text.setAttribute("font-size", "13.5");
    text.textContent = truncateLabel(item.label, 16);
    g.appendChild(text);

    const sub = item.result_index > 1 ? `#${item.result_index} 결과` : "";
    g.addEventListener("mouseenter", () => showPreview(item.label, sub));
    g.addEventListener("mouseleave", clearPreview);
    g.addEventListener("click", () => {
      invoke("load_plugin", {
        query: item.search_query,
        resultIndex: item.result_index || 1,
      });
    });

    svg.appendChild(g);
    return;
  }

  // 2..12 items: dynamically divided equally
  const step = 360 / count;
  const gap = count >= 10 ? 1.5 : 2.0;
  const fontSize = count >= 10 ? 10.5 : count >= 7 ? 11.5 : 12.5;
  const maxChars = count >= 10 ? 9 : count >= 7 ? 11 : 14;
  const textRadius = count >= 9 ? (R_INNER + R_OUTER) / 2 + 2 : (R_INNER + R_OUTER) / 2 - 4;

  items.forEach((item, idx) => {
    // Center first slice cleanly at 12 o'clock (-step/2 offset)
    const offset = -step / 2;
    const startAngle = offset + idx * step + gap / 2;
    const endAngle = offset + (idx + 1) * step - gap / 2;
    const midAngle = (startAngle + endAngle) / 2;

    const g = document.createElementNS("http://www.w3.org/2000/svg", "g");
    g.setAttribute("class", "slice");

    const path = document.createElementNS("http://www.w3.org/2000/svg", "path");
    path.setAttribute("d", describeArcSlice(CX, CY, R_INNER, R_OUTER, startAngle, endAngle));
    g.appendChild(path);

    const dotPos = polarToCartesian(CX, CY, R_OUTER - 14, midAngle);
    const dot = document.createElementNS("http://www.w3.org/2000/svg", "circle");
    dot.setAttribute("class", "slice-dot");
    dot.setAttribute("cx", dotPos.x);
    dot.setAttribute("cy", dotPos.y);
    dot.setAttribute("r", "3.8");
    dot.setAttribute("fill", item.color || "#e4e4e7");
    g.appendChild(dot);

    const textPos = polarToCartesian(CX, CY, textRadius, midAngle);
    const text = document.createElementNS("http://www.w3.org/2000/svg", "text");
    text.setAttribute("x", textPos.x);
    text.setAttribute("y", textPos.y);
    text.setAttribute("font-size", String(fontSize));
    text.textContent = truncateLabel(item.label, maxChars);
    g.appendChild(text);

    const sub = item.result_index > 1 ? `#${item.result_index} 결과` : "";
    g.addEventListener("mouseenter", () => showPreview(item.label, sub));
    g.addEventListener("mouseleave", clearPreview);
    g.addEventListener("click", () => {
      invoke("load_plugin", {
        query: item.search_query,
        resultIndex: item.result_index || 1,
      });
    });

    svg.appendChild(g);
  });
}

centerHub.addEventListener("click", () => invoke("hide_menu"));
centerHub.addEventListener("contextmenu", (e) => {
  e.preventDefault();
  invoke("open_settings");
});
managePill.addEventListener("click", () => invoke("open_settings"));

window.addEventListener("blur", () => invoke("hide_menu"));
window.addEventListener("keydown", (e) => {
  if (e.key === "Escape") invoke("hide_menu");
});

async function init() {
  const cfg = await invoke("get_config");
  renderMenu(cfg.items);

  await listen("config-updated", (event) => {
    renderMenu(event.payload.items);
  });
}

init();
