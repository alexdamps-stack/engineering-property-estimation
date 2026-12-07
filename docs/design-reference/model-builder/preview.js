"use strict";

// Keep the names, types and topology aligned with ModuleAssemblySpec::heater_starter.
const classes = {
  boundary: { glyph: "I/O", label: "Boundary" },
  correlation: { glyph: "f", label: "Correlation" },
  balance: { glyph: "BAL", label: "Balance" },
  property: { glyph: "TP", label: "Property calculation" },
  authored: { glyph: "fx", label: "User-authored" },
};

const portTypes = {
  feed: { kind: "material", quantity: "Material", unit: "Material" },
  outlet: { kind: "material", quantity: "Material", unit: "Material" },
  T_in: { kind: "scalar", quantity: "Temperature", unit: "K" },
  T_out: { kind: "scalar", quantity: "Temperature", unit: "K" },
  p_out: { kind: "scalar", quantity: "Pressure", unit: "Pa" },
  Q: { kind: "energy", quantity: "Power", unit: "W" },
};

const modules = [
  { id: 1, name: "Process inlet", kind: "boundary", at: [28, 206], compact: [14, 206],
    input: [], output: ["feed", "T_in"] },
  { id: 2, name: "Heat-transfer law", kind: "correlation", at: [280, 343], compact: [198, 343],
    input: ["T_in", "T_out", "p_out"], output: ["Q"] },
  { id: 3, name: "Material/energy balance", kind: "balance", at: [532, 264], compact: [394, 264],
    input: ["feed", "outlet", "Q"], output: [] },
  { id: 4, name: "Outlet properties", kind: "property", at: [280, 75], compact: [198, 75],
    input: ["feed"], output: ["outlet", "T_out", "p_out"] },
  { id: 5, name: "Process outlet", kind: "boundary", at: [532, 64], compact: [394, 64],
    input: ["outlet"], output: [] },
];

const equation = {
  "built-in": "Q = UA * (T_utility - (T_in + T_out) / 2)",
  authored: "Q = UA * ((T_utility - T_in) + (T_utility - T_out)) / 2",
};

// Routes carry their own waypoints. Measured anchors move with labels and
// text size. Waypoints carry diagram positions, not port semantics.
const links = [
  { from: 1, to: 4, port: "feed", lanes: [228], compact: [178] },
  { from: 1, to: 3, port: "feed", lanes: [510], compact: [373] },
  { from: 1, to: 2, port: "T_in", lanes: [215], compact: [173] },
  { from: 4, to: 5, port: "outlet", lanes: [487], compact: [371] },
  { from: 4, to: 3, port: "outlet", lanes: [517], compact: [379] },
  { from: 4, to: 2, port: "T_out", lanes: [493, 325, 247], compact: [375, 322, 184] },
  { from: 4, to: 2, port: "p_out", lanes: [480, 305, 259], compact: [360, 304, 192] },
  { from: 2, to: 3, port: "Q", lanes: [493], compact: [366] },
];

const graph = document.querySelector("#graph");
const wires = document.querySelector("#wires");
const theme = document.querySelector("#theme");
const compact = document.querySelector("#compact");
const law = document.querySelector("#law");
const compactViewport = matchMedia("(max-width: 1210px)");

function portSymbol(kind, state = "normal") {
  const outlines = {
    scalar: '<circle r="4"/>',
    material: '<rect x="-4" y="-4" width="8" height="8"/>',
    energy: '<path d="M0 -5 5 0 0 5 -5 0 Z"/>',
  };
  const overlays = {
    normal: "",
    compatible: '<circle r="8" stroke="var(--selection)" stroke-width="1.5"/>',
    focus: '<rect x="-8" y="-8" width="16" height="16" rx="2" stroke="var(--focus)" stroke-width="2"/>',
    invalid: '<path d="M-4 -4 4 4 M-4 4 4 -4" stroke="var(--error)" stroke-width="2"/>',
  };
  return `<svg class="port-symbol ${kind}" viewBox="-10 -10 20 20" width="20" height="20" aria-hidden="true">
    <g fill="var(--canvas)" stroke="currentColor" stroke-width="1.5">${outlines[kind]}</g>
    <g fill="none">${overlays[state]}</g>
  </svg>`;
}

function portRow(id, name, direction) {
  const { kind, quantity, unit } = portTypes[name];
  return `<li class="port-row ${direction}" aria-label="${direction} ${name}, ${quantity}${kind === "material" ? "" : `, ${unit}`}">
    <span class="port-anchor" data-anchor="${id}-${name}">${portSymbol(kind)}</span>
    <code>${name}</code><small>${unit}</small>
  </li>`;
}

function moduleCard(module) {
  const { id, name, kind, at, compact: compactAt, input, output } = module;
  const moduleClass = classes[kind];
  const selected = id === 2;
  return `<article class="card${selected ? " selected" : ""}"
    style="--x:${at[0]}px;--y:${at[1]}px;--compact-x:${compactAt[0]}px;--compact-y:${compactAt[1]}px"
    aria-labelledby="module-${id}">
    <header>
      <span class="glyph" aria-hidden="true">${moduleClass.glyph}</span>
      <h4 id="module-${id}">${name}<span class="subtitle">${moduleClass.label}</span></h4>
    </header>
    <ul class="ports">
      ${input.map(port => portRow(id, port, "input")).join("")}
      ${output.map(port => portRow(id, port, "output")).join("")}
    </ul>
  </article>`;
}

function lineStyle(kind) {
  if (kind === "energy") return 'stroke-dasharray="7 4"';
  if (kind === "scalar") return 'stroke-dasharray="0 5" stroke-linecap="round"';
  return "";
}

function paintWire(points, kind, invalid = false) {
  const end = points.at(-1);
  const previous = points.slice(0, -1).reverse().find(point => point[0] !== end[0] || point[1] !== end[1]);
  const dx = end[0] - previous[0];
  const dy = end[1] - previous[1];
  const length = Math.hypot(dx, dy);
  const arrow = length >= 16
    ? `<polyline points="-5,2.5 0,0 -5,-2.5" transform="translate(${end[0]} ${end[1]})
      rotate(${Math.atan2(dy, dx) * 180 / Math.PI}) translate(-7 0)"/>`
    : "";
  const cross = invalid
    ? `<g transform="translate(${(end[0] + previous[0]) / 2} ${(end[1] + previous[1]) / 2})">
        <circle r="6" fill="var(--canvas)" stroke="none"/><path d="M-4 -4 4 4 M-4 4 4 -4"/>
      </g>`
    : "";
  return `<g class="${invalid ? "invalid" : kind}" fill="none" stroke="currentColor" stroke-width="2">
    <polyline points="${points.map(point => point.join(",")).join(" ")}" ${lineStyle(kind)}/>
    ${arrow}${cross}
  </g>`;
}

function drawWires() {
  const graphBounds = graph.getBoundingClientRect();
  const compactLayout = compact.checked || compactViewport.matches;
  function anchor(id, port) {
    const box = graph.querySelector(`[data-anchor="${id}-${port}"]`).getBoundingClientRect();
    return [box.left + box.width / 2 - graphBounds.left, box.top + box.height / 2 - graphBounds.top];
  }
  wires.innerHTML = links.map(link => {
    const source = anchor(link.from, link.port);
    const target = anchor(link.to, link.port);
    const lanes = compactLayout ? link.compact : link.lanes;
    const [exit, turn, returnLane] = lanes;
    const turns = lanes.length === 3
      ? [[exit, source[1]], [exit, turn], [returnLane, turn], [returnLane, target[1]]]
      : [[exit, source[1]], [exit, target[1]]];
    return paintWire([source, ...turns, target], portTypes[link.port].kind);
  }).join("");
}

function wireSample(kind, invalid = false) {
  const wire = paintWire([[1, 10], [44, 10]], kind, invalid);
  return `<svg class="wire-sample" viewBox="0 0 46 20" width="46" height="20" aria-hidden="true">${wire}</svg>`;
}

function cardSample(state) {
  const ink = state === "selected" ? "var(--selection)" : "var(--subtle)";
  const fill = state === "selected" ? "var(--selected-fill)" : "var(--canvas)";
  const focus = state === "focus"
    ? '<rect x="1" y="1" width="36" height="20" rx="4" fill="none" stroke="var(--focus)" stroke-width="2"/>'
    : "";
  return `<svg class="card-sample" viewBox="0 0 38 22" width="38" height="22" aria-hidden="true">
    <rect x="5" y="5" width="28" height="12" rx="4" fill="${fill}" stroke="${ink}" stroke-width="${state === "selected" ? 2 : 1}"/>
    ${focus}
  </svg>`;
}

function renderPreview() {
  const authored = law.value === "authored";
  document.documentElement.dataset.theme = theme.value;
  document.documentElement.toggleAttribute("data-compact", compact.checked);
  graph.querySelectorAll(".card").forEach(card => card.remove());
  graph.insertAdjacentHTML("beforeend", modules.map(module => {
    const visibleModule = authored && module.id === 2 ? { ...module, kind: "authored" } : module;
    return moduleCard(visibleModule);
  }).join(""));
  document.querySelector("#law-kind").textContent = authored ? "User-authored" : "Correlation";
  document.querySelector("#law-definition").hidden = !authored;
  document.querySelector("#law-relation").textContent = equation[law.value];
  drawWires();
}

const palette = [
  ["boundary", "Process inlet / outlet"],
  ["correlation", "Heat-transfer law"],
  ["balance", "Material/energy balance"],
  ["property", "Outlet properties"],
  ["authored", "Film correlation"],
];
document.querySelector("#palette-tiles").innerHTML = palette.map(([kind, name]) =>
  `<li><span class="glyph" aria-hidden="true">${classes[kind].glyph}</span><div>${classes[kind].label}<small>${name.replace("/", "/<wbr>")}</small></div></li>`
).join("");
document.querySelector("#parameters").innerHTML = [
  ["UA", "Conductance", 100, "W/K"],
  ["T_utility", "Utility temperature", 450, "K"],
].map(([name, label, value, unit]) =>
  `<div><dt>${label} <code>${name}</code></dt><dd><code>${value}</code><small>${unit}</small></dd></div>`
).join("");
document.querySelector("#type-samples").innerHTML = [
  ["material", "Material stream"],
  ["energy", "Energy duty"],
  ["scalar", "Scalar quantity"],
].map(([kind, label]) => `<li>${portSymbol(kind)}${wireSample(kind)}${label}</li>`).join("");
document.querySelector("#state-samples").innerHTML = [
  `<li>${cardSample("selected")}Selected module</li>`,
  `<li>${cardSample("focus")}${portSymbol("scalar", "focus")}Keyboard focus</li>`,
  `<li>${portSymbol("scalar", "compatible")}Compatible target</li>`,
  `<li>${portSymbol("scalar", "invalid")}${wireSample("scalar", true)}Invalid link</li>`,
].join("");

// Query parameters give each mode a direct URL. The preview also works from disk.
const settings = new URLSearchParams(location.search);
if (["light", "dark", "contrast"].includes(settings.get("theme"))) theme.value = settings.get("theme");
if (settings.get("law") === "authored") law.value = "authored";
compact.checked = settings.get("compact") === "1";
for (const input of [theme, compact, law]) input.addEventListener("change", renderPreview);
compactViewport.addEventListener("change", drawWires);
new ResizeObserver(drawWires).observe(graph);
renderPreview();
