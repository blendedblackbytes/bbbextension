const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const svg = document.getElementById("radial-svg");
const hubLabel = document.getElementById("hub-label");
const centerHub = document.getElementById("center-hub");

const CX = 210;
const CY = 210;
const R_INNER = 52;
const R_OUTER = 178;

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

function renderMenu(items) {
  svg.innerHTML = "";
  if (!items || items.length === 0) return;

  const step = 360 / items.length;
  const gap = 1.8;

  items.forEach((item, idx) => {
    const startAngle = idx * step + gap / 2;
    const endAngle = (idx + 1) * step - gap / 2;
    const midAngle = (startAngle + endAngle) / 2;

    const g = document.createElementNS("http://www.w3.org/2000/svg", "g");
    g.setAttribute("class", "slice");

    const path = document.createElementNS("http://www.w3.org/2000/svg", "path");
    path.setAttribute("d", describeArcSlice(CX, CY, R_INNER, R_OUTER, startAngle, endAngle));
    g.appendChild(path);

    // Color indicator dot
    const dotPos = polarToCartesian(CX, CY, R_OUTER - 16, midAngle);
    const dot = document.createElementNS("http://www.w3.org/2000/svg", "circle");
    dot.setAttribute("class", "slice-dot");
    dot.setAttribute("cx", dotPos.x);
    dot.setAttribute("cy", dotPos.y);
    dot.setAttribute("r", "4");
    dot.setAttribute("fill", item.color || "#e4e4e7");
    g.appendChild(dot);

    // Label
    const textPos = polarToCartesian(CX, CY, (R_INNER + R_OUTER) / 2 - 4, midAngle);
    const text = document.createElementNS("http://www.w3.org/2000/svg", "text");
    text.setAttribute("x", textPos.x);
    text.setAttribute("y", textPos.y);
    text.textContent = item.label;
    g.appendChild(text);

    g.addEventListener("mouseenter", () => {
      hubLabel.textContent = item.label.toUpperCase();
    });
    g.addEventListener("mouseleave", () => {
      hubLabel.textContent = "PLUGINS";
    });
    g.addEventListener("click", () => {
      invoke("load_plugin", { query: item.search_query });
    });

    svg.appendChild(g);
  });
}

centerHub.addEventListener("click", () => invoke("hide_menu"));
window.addEventListener("blur", () => invoke("hide_menu"));
window.addEventListener("keydown", (e) => {
  if (e.key === "Escape") invoke("hide_menu");
});

async function init() {
  const cfg = await invoke("get_config");
  renderMenu(cfg.items);

  await listen("config-reloaded", (event) => {
    renderMenu(event.payload.items);
  });
}

init();
