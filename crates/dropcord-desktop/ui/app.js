// Okno nedrží žádný vlastní stav o sdílení: vše čte z jádra a mění přes jeho příkazy.

import { HELP } from "./help.js";
import { popoverOpen } from "./older.js";

const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

let state;
/// `home` se překresluje při každé změně stavu, `usage` se obnovuje sama. `setup` a `settings` jsou formuláře, ty ne.
let view = "home";
let autostart = false;
/// Zda engine hlásí, co dělá. `null`, dokud se to neví.
let reports = null;
let engine = { models: null, name: null, error: null };
/// Model, na který toto okno právě přechází.
let switching = null;
/// Vytížení a odezva serverů z nabídky podle jejich označení, `null` u serveru, který neodpovídá.
const loads = {};

const $ = (id) => document.getElementById(id);
const number = new Intl.NumberFormat("en");
const short = new Intl.NumberFormat("en", { notation: "compact", maximumFractionDigits: 1 });
const plural = (count, word) => `${number.format(count)} ${word}${count === 1 ? "" : "s"}`;
const sentence = (text) => text.charAt(0).toUpperCase() + text.slice(1);

/// Vytvoří prvek. Text se vkládá jako text, takže název od druhé strany nic nespustí.
function h(name, props = {}, ...children) {
  const element = document.createElement(name);
  for (const [key, value] of Object.entries(props ?? {})) {
    if (value === undefined || value === null || value === false) continue;
    if (key.startsWith("on")) element.addEventListener(key.slice(2), value);
    else if (key === "class") element.className = value;
    else if (["value", "checked", "selected"].includes(key)) element[key] = value;
    else element.setAttribute(key, value === true ? "" : value);
  }
  element.append(...children.flat(2).filter((child) => child !== null && child !== undefined && child !== false));
  return element;
}

const ICONS = {
  back: "M10 3 5 8l5 5",
  up: "M3.5 10 8 5.5 12.5 10",
  down: "M3.5 6 8 10.5 12.5 6",
  check: "M3.5 8.5 6.5 11.5 12.5 4.5",
  more: "M3.5 8h.01M8 8h.01M12.5 8h.01",
  pause: "M5.5 3.5v9M10.5 3.5v9",
  play: "M5 3.5v9l7.5-4.5z",
};
function icon(name) {
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  svg.setAttribute("viewBox", "0 0 16 16");
  svg.setAttribute("aria-hidden", "true");
  const path = document.createElementNS("http://www.w3.org/2000/svg", "path");
  path.setAttribute("d", ICONS[name]);
  if (name === "more" || name === "pause") path.setAttribute("stroke-width", "2.4");
  if (name === "play") path.setAttribute("fill", "currentColor");
  svg.append(path);
  return svg;
}

let toastTimer;
function toast(text, bad = false) {
  $("toast").textContent = text;
  $("toast").className = bad ? "on bad" : "on";
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => ($("toast").className = bad ? "bad" : ""), bad ? 7000 : 2500);
}

/// Chyba předchozího kroku už neplatí.
function clearError() {
  if ($("toast").className === "on bad") $("toast").className = "";
}

/// Zavolá jádro. Chybu ukáže a vrátí `undefined`.
async function call(command, args) {
  try {
    return (await invoke(command, args)) ?? null;
  } catch (error) {
    toast(sentence(String(error)), true);
    return undefined;
  }
}

function button(text, action, kind = "", props = {}) {
  return h("button", {
    type: "button",
    class: kind,
    ...props,
    onclick: async (event) => {
      const target = event.currentTarget;
      target.disabled = true;
      try { await action(target); } finally { target.disabled = false; }
    },
  }, text);
}

async function copy(text) {
  await navigator.clipboard.writeText(text);
  toast("Copied");
}

const dot = (kind) => h("span", { class: `dot ${kind}` });
let fields = 0;
/// Nápověda stojí vedle popisku, ne v něm: klepnutí na popisek by jinak mířilo na ni.
function field(label, input, hint, about) {
  input.id ||= `field-${++fields}`;
  return h("div", { class: "field" }, h("div", { class: "name" }, h("label", { for: input.id }, label), about && help(about)),
    input, hint && h("p", { class: "muted small" }, hint));
}
const check = (name, label, checked, hint, onchange) =>
  h("div", { class: "check" }, h("div", { class: "name" },
    h("label", {}, h("input", { type: "checkbox", name, checked, onchange }), label), help(name)),
  h("p", { class: "muted small" }, hint));
/// Nadpis s nápovědou.
const named = (level, text, about) => h("div", { class: "name" }, h(level, {}, text), help(about));
const submitButton = (text) => h("button", { type: "submit", class: "main" }, text);

function onSubmit(form, action) {
  form.addEventListener("submit", async (event) => {
    event.preventDefault();
    const send = form.querySelector("[type=submit]");
    send.disabled = true;
    try { await action(form); } finally { send.disabled = false; }
  });
  return form;
}

// Nápověda

/// Jediná bublina pro všechny ikonky. `key` říká, čí text ukazuje, `pinned` zda ji otevřelo klepnutí.
const bubble = h("aside", { id: "help", popover: "auto", role: "status" });
const shown = { key: null, pinned: false, timer: 0 };
const helpOpen = () => popoverOpen(bubble);

function help(key) {
  const [name] = HELP[key];
  let wasPinned = false;
  const mine = () => helpOpen() && shown.key === key;
  return h("button", {
    type: "button", class: "help", "data-help": key, "aria-label": `Help: ${name}`,
    // Klepnutí mimo bublinu ji zavře dřív, než přijde `click`, proto se stav čte už tady.
    onpointerdown: () => { wasPinned = mine() && shown.pinned; },
    onclick: (event) => {
      const close = event.detail === 0 ? mine() : wasPinned;
      if (close) hideHelp();
      else showHelp(event.currentTarget, key, true);
    },
    onpointerenter: (event) => {
      if (event.pointerType !== "mouse" || mine()) return;
      const anchor = event.currentTarget;
      clearTimeout(shown.timer);
      shown.timer = setTimeout(() => { if (anchor.isConnected && !(helpOpen() && shown.pinned)) showHelp(anchor, key, false); }, 200);
    },
    onpointerleave: () => {
      clearTimeout(shown.timer);
      if (mine() && !shown.pinned) hideHelp();
    },
  }, "?");
}

/// Podrobná nápověda na webu, otevře se v prohlížeči.
const openHelp = (topic = null) => call("open_help", { topic });

function hideHelp() {
  clearTimeout(shown.timer);
  if (helpOpen()) bubble.hidePopover();
}

function showHelp(anchor, key, pinned) {
  hideHelp();
  Object.assign(shown, { key, pinned });
  const [name, points] = HELP[key];
  // Dialog zakryje vše mimo sebe, bublina proto patří do něj.
  (anchor.closest("dialog") ?? document.body).append(bubble);
  // Při pouhém najetí myší bublina zmizí dřív, než by na odkaz šlo klepnout.
  const more = pinned && button("More on the web", () => openHelp(key), "plain");
  bubble.replaceChildren(h("div", { class: "head" }, h("h2", {}, name), more), h("dl", {}, points.map(([about, text]) =>
    [h("dt", {}, about), h("dd", {}, typeof text === "function" ? text() : text)])));
  bubble.showPopover();
  place(bubble, anchor.getBoundingClientRect(), "left");
}

/// Umístí bublinu nebo nabídku pod prvek, a když se tam nevejde, nad něj.
function place(element, edge, side) {
  const { width, height } = element.getBoundingClientRect();
  const left = side === "left" ? edge.left - 8 : edge.right - width;
  const top = edge.bottom + 4 + height <= innerHeight - 8 ? edge.bottom + 4 : edge.top - 4 - height;
  element.style.left = `${Math.max(8, Math.min(left, innerWidth - width - 8))}px`;
  element.style.top = `${Math.max(8, Math.min(top, innerHeight - height - 8))}px`;
}

// Dialogy a nabídky

const title = (text, about) => h("div", { class: "name" }, h("h2", { id: "dialog-title" }, text), about && help(about));

function openDialog(content) {
  const dialog = $("dialog");
  clearError();
  dialog.replaceChildren(content);
  if (!dialog.open) dialog.showModal();
}
const closeDialog = () => $("dialog").close();
$("dialog").addEventListener("close", () => {
  $("dialog").replaceChildren();
  awaited = null;
});

const confirmDialog = (question, text, label, action) => openDialog(h("div", {}, title(question), h("p", {}, text),
  h("div", { class: "row end" }, button("Cancel", closeDialog),
    button(label, async () => { if ((await action()) !== undefined) closeDialog(); }, "danger"))));

/// Nabídka leží mimo stránku, takže ji změna stavu nezavře. Položka je název, akce, vysvětlení a vzhled.
function openMenu(anchor, items, note) {
  const menu = $("menu");
  menu.replaceChildren(...items.map(([label, action, hint, kind = ""]) =>
    h("button", { type: "button", role: "menuitem", class: kind, onclick: () => { menu.hidePopover(); action(); } },
      h("span", {}, label), hint && h("span", { class: "muted small" }, hint))),
  ...(note ? [h("p", { class: "muted small" }, note)] : []));
  menu.showPopover();
  place(menu, anchor.getBoundingClientRect(), "right");
  menu.firstChild.focus();
}
$("menu").addEventListener("keydown", (event) => {
  const step = { ArrowDown: 1, ArrowUp: -1 }[event.key];
  if (!step) return;
  event.preventDefault();
  const items = [...$("menu").querySelectorAll("button")];
  items[(items.indexOf(document.activeElement) + step + items.length) % items.length].focus();
});

const more = (name, items) => h("button", {
  type: "button", class: "icon", "aria-label": `Options for ${name}`, "aria-haspopup": "menu",
  onclick: (event) => openMenu(event.currentTarget, items),
}, icon("more"));

// Vytížení serveru

/// Vytížení, od kterého server brzdí.
const BUSY = 80;
const brakes = (id) => Boolean(loads[id] && (loads[id].slowed || loads[id].limited || loads[id].load >= BUSY));

/// Vytížení a odezva jednoho serveru v seznamu.
function loadView(id) {
  const server = loads[id];
  if (server === undefined) return [h("span", { class: "muted" }, "Checking\u2026")];
  if (server === null) return [h("span", { class: "muted" }, "Load unknown right now")];
  const bar = h("span", { class: `bar ${brakes(id) ? "bad" : server.load >= 50 ? "wait" : "good"}` }, h("span"));
  bar.firstChild.style.width = `${server.load}%`;
  return [
    h("span", { class: "row" }, bar, `${server.load}% load`),
    h("span", { class: server.slowed || server.limited ? "bad" : "muted" },
      server.slowed ? "Slowed down until next month" : server.limited ? "Slows you down today" : `${server.ping} ms away`),
  ];
}

/// Servery od nejbližšího, neznámé na konci. Stejně řadí i `dropcord relays`.
const byDistance = (relays) => [...relays].sort((a, b) => (loads[a.id]?.ping ?? Infinity) - (loads[b.id]?.ping ?? Infinity) || 0);
const measured = (relays) => relays.every(({ id }) => loads[id] !== undefined);

/// Kolikrát po sobě server neodpověděl.
const missed = {};
const MISSED = 4;

async function askLoads() {
  if (document.hidden || !(state.host || state.clients.length || view !== "home")) return;
  const before = JSON.stringify(loads);
  const fresh = await invoke("relay_loads").catch(() => ({}));
  for (const { id } of state.offered_relays) {
    missed[id] = fresh[id] ? 0 : (missed[id] ?? 0) + 1;
    // Jedna ztracená odpověď nic neznamená, poslední údaj zatím platí.
    if (fresh[id]) loads[id] = fresh[id];
    else if (!loads[id] || missed[id] >= MISSED) loads[id] = null;
  }
  if (JSON.stringify(loads) === before) return;
  render();
  document.dispatchEvent(new Event("loads"));
}

const wayText = (way) => way === "direct" ? "directly" : "through the relay";
const pingText = (ping) => ping && `${ping} ms`;

// Sdílení

const { hourCycle } = new Intl.DateTimeFormat(undefined, { hour: "numeric" }).resolvedOptions();
function time(seconds) {
  const date = new Date(seconds * 1000);
  const today = date.toDateString() === new Date().toDateString();
  // Název dne stačí na týden dopředu, potom by nebylo jasné, který to je.
  const day = date - Date.now() < 6 * 86_400_000 ? { weekday: "long" } : { day: "numeric", month: "long" };
  return new Intl.DateTimeFormat("en", { hour: "numeric", minute: "2-digit", hourCycle, ...(today ? {} : day) }).format(date);
}

const dateText = new Intl.DateTimeFormat("en", { day: "numeric", month: "long", year: "numeric" });
/// Konec přístupu. O půlnoci končí předchozí den.
function endText(seconds) {
  const end = new Date(seconds * 1000);
  const midnight = !(end.getHours() || end.getMinutes() || end.getSeconds());
  return midnight ? dateText.format(end - 1)
    : new Intl.DateTimeFormat("en", { ...dateText.resolvedOptions(), hour: "numeric", minute: "2-digit", hourCycle }).format(end);
}
const hasEnded = ({ ends }) => Boolean(ends) && ends * 1000 <= Date.now();

const minutesToMorning = () => {
  const morning = new Date();
  morning.setDate(morning.getDate() + 1);
  morning.setHours(8, 0, 0, 0);
  return Math.ceil((morning - Date.now()) / 60_000);
};

/// Běží sdílení? Vrací barvu, větu a případně co s tím.
function sharing(host) {
  if (host.error) return ["bad", "Sharing is not running", sentence(host.error)];
  if (host.paused?.reason === "battery") {
    return ["wait", "Paused while on battery", "Resumes when you plug in. You can change this in Settings."];
  }
  if (host.paused?.reason === "schedule") {
    const start = time(host.paused.until);
    return ["wait", `Sharing starts ${/^\d/.test(start) ? "at " : ""}${start}`, "You can change it in Settings."];
  }
  if (host.paused) {
    return ["wait", "Sharing is paused", `${host.paused.until ? `Resumes at ${time(host.paused.until)}` : "Until you resume it"}. New requests get a message to try later.`];
  }
  const relay = host.relay_state;
  if (relay.state === "denied") return ["bad", "The relay rejected your token", "Check it in Settings."];
  if (relay.state === "outdated") return ["bad", "Update Dropcord to keep sharing", "This version is too old for the relay server. Click Check for updates in Settings. Nobody has to be invited again."];
  if (relay.state === "unreachable") return ["bad", "The relay is not reachable", "Still trying. Check your internet connection and the relay address in Settings."];
  if (relay.state === "connecting") return ["wait", "Connecting to the relay", null];
  return ["good", "Sharing is on", !state.slowed.length && brakes(host.relay_address) ? "The relay server is slow right now. Devices connected through it may wait longer." : null];
}

function bar() {
  const { host } = state;
  const help = button("Help", () => openHelp(), "", { title: "Opens the complete help in your browser" });
  if (view !== "home") {
    return [button(icon("back"), () => show("home"), "icon", { "aria-label": "Back" }),
      h("h1", { class: "grow" }, { setup: "Share a model from this computer", usage: "Usage", settings: "Settings" }[view]), help];
  }
  const settings = [(host || state.clients.length > 0) && button("Usage", () => show("usage")), button("Settings", () => show("settings")), help];
  if (!host) return [h("div", { class: "grow" }, named("h1", "Dropcord", "about")), ...settings];
  const [kind, text, detail] = sharing(host);
  return [dot(kind), h("div", { class: "grow" }, named("h1", text, "sharing"), detail && h("p", { class: "muted small" }, detail)),
    host.paused?.reason === "manual" ? button([icon("play"), "Resume"], () => call("resume"), "switch wait")
      : !host.error && button([icon("pause"), "Pause"], pauseMenu, kind === "good" ? "switch good" : "switch", { "aria-haspopup": "menu" }),
    ...settings];
}

const pauseMenu = (anchor) => openMenu(anchor, [
  ["For 1 hour", () => call("pause", { minutes: 60 })],
  ["Until tomorrow morning", () => call("pause", { minutes: minutesToMorning() })],
  ["Until I resume it", () => call("pause", { minutes: null })],
], "Answers in progress finish. New requests get a message to try later.");

const rounded = new Intl.NumberFormat("en", { notation: "compact", maximumFractionDigits: 0 });
const contextText = (context) => context ? `${rounded.format(context)} context` : null;
const joined = (...parts) => parts.filter(Boolean).join(", ");

/// Nechá engine načíst jiný model. Okno mezitím ukazuje, že se mění, chybu ohlásí `call`.
async function switchModel(model) {
  closeDialog();
  switching = model;
  render();
  const done = await call("switch_model", { model });
  switching = null;
  await askEngine();
  render();
  if (done !== undefined) toast(`You are now sharing ${model}`);
}

function modelDialog(current, others) {
  const name = engine.name ?? "your engine";
  const select = h("select", {}, others.map((model) => h("option", { value: model.name }, joined(model.name, contextText(model.context)))));
  openDialog(onSubmit(h("form", {}, title("Change the model you share", "model"),
    field("New model", select),
    h("p", {}, `${sentence(name)} loads it now${current ? ` instead of ${current.name}` : ""}. Everyone you invited gets the new model automatically, their links and limits stay.`),
    h("p", { class: "muted small" }, "Answers in progress finish first. New requests wait until the model is loaded, which can take a few minutes."),
    h("div", { class: "row end" }, button("Cancel", closeDialog), submitButton("Load and share"))),
  () => switchModel(select.value)));
}

/// Co se právě nabízí. Nic jiného než načtený model to být nemůže.
function modelSection(host) {
  const name = engine.name ?? "your engine";
  const section = (...content) => h("section", {}, h("div", { class: "head" }, named("h2", "Model you are sharing", "model")), content);
  if (engine.error) {
    return section(h("ul", { class: "list" }, h("li", {}, dot("bad"),
      h("div", { class: "grow" }, h("h3", {}, "Your engine is not responding"),
        h("p", { class: "muted" }, `Start it, or change its address in Settings. Now looking at ${host.engine}.`)))));
  }
  if (!engine.models) return section(h("p", { class: "empty" }, "Checking which model is loaded"));

  const next = switching ?? host.switching;
  if (next) {
    return section(h("ul", { class: "list" }, h("li", {}, h("div", { class: "grow" }, h("h3", {}, next),
      h("p", { class: "muted" }, `Loading in ${name}. Requests wait until it is ready.`)), h("span", { class: "tag wait" }, "Loading"))));
  }
  const loaded = engine.models.filter((model) => model.loaded === true);
  const silent = engine.models.length > 0 && engine.models.every((model) => model.loaded === null);
  const chosen = loaded.find((model) => model.name === host.model) ?? loaded[0];
  const [kind] = sharing(host);
  const tag = { good: "Available", wait: "Paused", bad: "Not available" }[kind];
  const choices = silent || (host.model && !engine.models.some((model) => model.loaded === false)) ? engine.models : loaded;
  const waiting = engine.models.filter((model) => model.loaded === false);
  const change = waiting.length > 0 && button(chosen ? "Change model" : "Load a model", () => modelDialog(chosen, waiting));
  return section(
    chosen ? h("ul", { class: "list" }, h("li", {}, h("div", { class: "grow" }, h("h3", {}, chosen.name),
      h("p", { class: "muted" }, joined(`Loaded in ${name}`, contextText(chosen.context)))),
      h("span", { class: `tag ${kind}` }, kind === "wait" && !host.paused ? "Connecting" : tag), change))
      : h("p", { class: "empty" }, silent ? `Choose the model to share. ${sentence(name)} does not say which one is loaded.`
        : `No model is loaded, so nothing is shared. Load one and it is shared automatically.`),
    !chosen && change && h("div", {}, change),
    choices.length > 1 && field(silent ? "Model to share" : "Several models are loaded. Share this one:", h("select", {
      onchange: (event) => call("choose_model", { model: event.target.value || null }),
    }, !chosen && h("option", { value: "" }, "Not chosen"), choices.map((model) =>
      h("option", { value: model.name, selected: model.name === chosen?.name }, model.name)))),
    chosen && !silent && waiting.length === 0 && h("p", { class: "muted small" }, `Load a different model in ${name} and it is shared automatically.`));
}

function deviceStatus({ policy, route, active }) {
  if (hasEnded(policy)) return ["wait", `Access ended ${endText(policy.ends)}`];
  if (policy.paused) return ["wait", "Access paused"];
  if (!route) return ["", "Offline"];
  return ["good", active ? `Answering ${plural(active, "request")}` : `Connected ${wayText(route)}`];
}

function deviceRow(device) {
  const { name, policy, usage, ping } = device;
  const [kind, text] = deviceStatus(device);
  const tokens = short.format(usage.input_tokens + usage.output_tokens);
  const spent = policy.tokens_per_day ? `${tokens} of ${short.format(policy.tokens_per_day)} tokens today` : `${tokens} tokens today`;
  return h("li", {}, dot(kind), h("div", { class: "grow" }, h("h3", {}, name),
    h("p", { class: "muted" }, joined(text, pingText(ping), spent, policy.ends && !hasEnded(policy) && `access until ${endText(policy.ends)}`))),
  more(name, [
    ["Limits", () => limitsDialog(device), hasEnded(policy) ? "Extend its access here" : "How much it can use, and until when"],
    [policy.paused ? "Resume access" : "Pause access", () => call("pause_device", { name, paused: !policy.paused }),
      policy.paused ? "It can use the model again" : "Its requests are refused until you resume"],
    ["Remove", () => confirmDialog(`Remove ${name}?`, "It loses access right away, even in the middle of an answer. To come back, it needs a new invite link.",
      "Remove", () => call("remove_device", { name })), "Ends access for good", "danger"],
  ]));
}

const expiredRow = (invite) => h("li", {}, dot(""),
  h("div", { class: "grow muted" }, h("h3", {}, invite.name), h("p", {}, "The invite link expired, nobody used it")),
  button("Create a new link", () => inviteDialog(invite)),
  more(invite.name, [["Remove", () => call("remove_device", { name: invite.name }), "Takes it off this list", "danger"]]));

const inviteRow = ({ name, expires }) => h("li", {}, dot("wait"),
  h("div", { class: "grow" }, h("h3", {}, name), h("p", { class: "muted" }, `Has not used the invite link yet, valid until ${time(expires)}`)),
  more(name, [["Cancel invite", () => call("remove_device", { name }), "The link stops working", "danger"]]));

function devicesSection(host) {
  const rows = [...host.devices.map(deviceRow), ...host.invites.map((invite) => invite.expired ? expiredRow(invite) : inviteRow(invite))];
  return h("section", {},
    h("div", { class: "head" }, named("h2", "Who can use it", "devices"), button("Invite device", () => inviteDialog(), rows.length ? "" : "main")),
    rows.length ? h("ul", { class: "list" }, rows)
      : h("div", { class: "empty" }, h("p", {}, h("strong", {}, "Next step: "), "invite the first device. Nobody can use your model until you do."),
        h("p", {}, "You get a link to send to your other computer or to a friend. They paste it into Dropcord and it works.")));
}

const LIMITS = ["tokens_per_day", "requests_per_minute", "max_output_tokens", "max_concurrent"];
const limitInput = (name, value, extra = {}) =>
  h("input", { type: "number", name, min: 0, step: 1, value: value ?? "", placeholder: "No limit", ...extra });
const limitFields = (policy) => h("div", { class: "two" },
  field("Tokens per day", limitInput(LIMITS[0], policy?.tokens_per_day), "Coding agents can use millions a day.", LIMITS[0]),
  field("Requests per minute", limitInput(LIMITS[1], policy?.requests_per_minute, { max: 4294967295 }), null, LIMITS[1]),
  field("Tokens per answer", limitInput(LIMITS[2], policy?.max_output_tokens), null, LIMITS[2]),
  field("Requests at once", limitInput(LIMITS[3], policy?.max_concurrent ?? 2, { min: 1, max: 4294967295, required: true }), null, LIMITS[3]));

const dayValue = (date) => [String(date.getFullYear()).padStart(4, "0"), date.getMonth() + 1, date.getDate()].map((part) => String(part).padStart(2, "0")).join("-");
const inDays = (days) => { const date = new Date(); date.setDate(date.getDate() + days); return dayValue(date); };
/// Poslední den přístupu. Co uživatel nezmění, se neposílá, příkazem totiž jde nastavit i hodina.
function endField(policy, renew = false) {
  const over = policy ? hasEnded(policy) : false;
  // Nový odkaz místo prošlého nemá začínat už skončeným přístupem.
  const value = policy?.ends && !(over && renew) ? dayValue(new Date(policy.ends * 1000 - 1)) : "";
  const day = h("input", { type: "date", name: "ends", value, min: over ? null : dayValue(new Date()), max: "9998-12-31", placeholder: "2027-01-31",
    "data-before": over && renew ? "ended" : value });
  const quick = [["1 week", inDays(7)], ["1 month", inDays(30)], ["1 year", inDays(365)], ["Never", ""]];
  return h("div", { class: "field" }, field("Access ends", day, null, "ends"),
    h("div", { class: "row quick" }, quick.map(([label, end]) => button(label, () => { day.value = end; }))),
    h("p", { class: "muted small" }, "It works until the end of this day. Leave it empty if it should not end."));
}
const readLimits = ({ elements }) => ({
  ...Object.fromEntries(LIMITS.map((name) => [name, elements[name].value === "" ? null : Number(elements[name].value)])),
  ends: elements.ends.value === elements.ends.dataset.before ? null : elements.ends.value,
});

const limitsDialog = (device) => openDialog(onSubmit(h("form", {},
  title(`Limits for ${device.name}`, "limits"), h("p", { class: "muted" }, "Leave a field empty for no limit. Changes apply right away."), limitFields(device.policy), endField(device.policy),
  h("div", { class: "row end" }, button("Cancel", closeDialog), submitButton("Save"))),
async (form) => {
  if ((await call("set_limits", { name: device.name, limits: readLimits(form) })) !== undefined) closeDialog();
}));

const VALIDITY = [[10, "10 minutes"], [60, "1 hour"], [1440, "1 day"], [10080, "7 days"], [43200, "30 days"]];

/// `expired` je prošlá pozvánka, kterou má nový odkaz nahradit.
const inviteDialog = (expired) => openDialog(onSubmit(h("form", {},
  title("Invite a device", "invite"),
  field("Name the device", h("input", { name: "name", required: true, maxlength: 64, autofocus: true, placeholder: "Work laptop", value: expired?.name }),
    "Only for your list, so you can tell devices apart. They do not see it."),
  field("The link works for", h("select", { name: "minutes" }, VALIDITY.map(([value, label]) => h("option", { value, selected: value === 1440 }, label))),
    "Long enough for them to use it. After that you can create a new one."),
  endField(expired?.policy, true),
  h("details", {}, h("summary", {}, "Set limits (optional)"), limitFields(expired?.policy)),
  h("div", { class: "row end" }, button("Cancel", closeDialog), submitButton("Create link"))),
async (form) => {
  const name = form.elements.name.value.trim();
  const invite = await call("invite", { name, minutes: Number(form.elements.minutes.value), limits: readLimits(form) });
  if (invite) linkDialog(name, invite);
}));

/// Zařízení, na jehož připojení okno s odkazem čeká.
let awaited = null;

function linkDialog(name, invite) {
  openDialog(h("div", {}, title(`Invite link for ${name}`),
    h("textarea", { readonly: true, rows: 5, "aria-label": "Invite link", onfocus: (event) => event.target.select() }, invite.link),
    h("ol", { class: "next" },
      h("li", {}, "Copy the link and send it privately. Whoever uses it first gets access."),
      h("li", {}, "On the other computer, open Dropcord, choose ", h("strong", {}, "Use a shared model"), " and paste it."),
      h("li", {}, "This closes by itself when the device connects.")),
    h("p", { class: "muted small" }, `The link works once${invite.expires ? `, until ${time(invite.expires)}` : ""}, and is not shown again. If it expires, create a new one.`),
    h("div", { class: "row end" }, button("Close", closeDialog), button("Copy link", () => copy(invite.link), "main"))));
  awaited = name;
}

function noticePaired() {
  if (awaited && state.host?.devices.some((device) => device.name === awaited)) {
    toast(`${awaited} is connected`);
    closeDialog();
  }
}

// Používání cizího modelu

const joinDialog = (link = "") => openDialog(onSubmit(h("form", {},
  title("Use a shared model", "link"),
  field("Invite link", h("textarea", { name: "link", required: true, rows: 5, autofocus: true, spellcheck: "false", placeholder: "dropcord://pair#…" }, link),
    "You get it from the person who shares the model. Next you will see whose it is, before anything connects."),
  h("div", { class: "row end" }, button("Cancel", closeDialog), submitButton("Continue"))),
async (form) => {
  const pasted = form.elements.link.value;
  const preview = await call("read_link", { link: pasted });
  if (preview) connectDialog(pasted, preview);
}));

const connectDialog = (link, preview) => openDialog(h("div", {},
  title(`Connect to ${preview.name}?`, "trust"),
  h("p", {}, "Whoever runs the model can read everything you send to it, and a coding agent acts on what it answers. Connect only if you trust them."),
  h("p", { class: "muted small" }, `The connection goes through ${preview.relay}. The relay cannot read it.`),
  h("div", { class: "row end" }, button("Back", () => joinDialog(link)), button("Connect", async () => {
    const name = await call("connect", { link });
    if (name === undefined) return;
    await refresh();
    appDialog(name);
  }, "main"))));

function clientStatus(client) {
  if (client.error) return ["bad", sentence(client.error)];
  if (client.relay_state.state === "denied") return ["bad", "The relay rejected this link. Ask for a new one"];
  if (client.relay_state.state === "outdated") return ["bad", "This Dropcord is too old for the relay server. Update it in Settings, the link stays valid"];
  switch (client.link) {
    case "denied": return ["bad", "They removed your access. Ask for a new invite link"];
    case "unreachable": return ["wait", "Their computer is off or not reachable. It connects by itself when it is back"];
    case "connecting": return ["wait", "Connecting"];
  }
  switch (client.offer) {
    case "nothing": return ["wait", "They have no model loaded right now. It works again when they load one"];
    case "refused": return ["wait", sentence(client.refused)];
    case "model": return ["good", null];
    default: return ["wait", "Checking the model"];
  }
}

const usedBy = (client) => new Intl.ListFormat("en-GB").format(state.agents.filter(({ id }) => client.agents.some((used) => used.id === id)).map(({ name }) => name));

/// Limity, které poskytovatel nastavil tomuto počítači. Bez limitu nic.
function ownLimits(allowance) {
  const { tokens_per_day: day, requests_per_minute: minute, max_output_tokens: answer, today } = allowance ?? {};
  const text = joined(day && `${short.format(today.input_tokens + today.output_tokens)} of ${short.format(day)} tokens today`,
    minute && `at most ${plural(minute, "request")} per minute`, answer && `${short.format(answer)} tokens per answer`,
    allowance?.ends && `access until ${endText(allowance.ends)}`);
  return text && h("p", { class: "muted small" }, `Your limits: ${text}`);
}

function clientRow(client) {
  const [kind, problem] = clientStatus(client);
  const { name, model } = client;
  const text = problem ?? joined(`From ${name}`, `connected ${wayText(client.link)}`, pingText(client.ping), contextText(model.context), client.agents.length > 0 && `used by ${usedBy(client)}`);
  const slow = !problem && client.link === "relay" && !state.slowed.length && brakes(client.relay_id);
  return h("li", {}, dot(kind),
    h("div", { class: "grow" }, h("h3", {}, problem ? name : model.name), h("p", { class: "muted" }, text),
      !problem && ownLimits(client.allowance),
      slow && h("p", { class: "muted small" }, "The relay server is slow right now, answers may take longer.")),
    button("Use in an app", () => appDialog(name)),
    more(name, [["Rename", () => renameDialog(name), "Choose how it is listed here and in your apps"], ["Forget", () => confirmDialog(`Forget ${name}?`,
      `${client.agents.length ? `${usedBy(client)} will stop using it too. ` : ""}To connect again, you need a new invite link.`,
      "Forget", () => call("forget", { name })), "Removes it from this computer", "danger"]]));
}

/// Název si volí uživatel, od poskytovatele přišel jen první návrh.
const renameDialog = (name) => openDialog(onSubmit(h("form", {},
  title(`Rename ${name}`, "rename"),
  field("New name", h("input", { name: "new", value: name, required: true, maxLength: 64, autofocus: true, spellcheck: "false" }),
    "It shows in this window and in your apps, for example in OpenCode in brackets after the model. Only you see it, and you can change it at any time."),
  h("div", { class: "row end" }, button("Cancel", closeDialog), submitButton("Rename"))),
async (form) => {
  if ((await call("rename", { name, new: form.elements.new.value })) === undefined) return;
  await refresh();
  closeDialog();
}));

/// Kdo právě odpovídá na společné adrese a proč to není první v pořadí.
function backupRow(backup) {
  const why = backup.skipped.map(([name, reason]) => `${name}: ${reason}`).join(". ");
  const text = backup.error ? sentence(backup.error)
    : backup.now ? joined(`${backup.now} answers now`, contextText(backup.model?.context), backup.agents.length > 0 && `used by ${usedBy(backup)}`)
      : "Nobody can answer right now";
  return h("li", {}, dot(backup.error ? "bad" : backup.now ? "good" : "wait"),
    h("div", { class: "grow" }, named("h3", "Automatic switching", "backup"), h("p", { class: "muted" }, text),
      why && h("p", { class: "muted small" }, why)),
    button("Use in an app", () => appDialog(null)),
    more("automatic switching", [["Change order", () => backupDialog(), "Choose who can stand in"],
      ["Turn off", () => call("set_backup", { order: [] }), "Each provider keeps its own address"]]));
}

const clientsSection = () => h("section", {},
  h("div", { class: "head" }, named("h2", "Models shared with you", "clients"), button("Add invite link", () => joinDialog())),
  h("ul", { class: "list" }, state.backup && backupRow(state.backup), state.clients.map(clientRow)),
  state.clients.length > 1 && !state.backup && h("div", { class: "name" },
    button("Switch automatically when one is not available", () => backupDialog(), "plain"), help("backup")));

/// Pořadí poskytovatelů, kteří se smí zastoupit. Nikdo není zapnutý předem.
function backupDialog() {
  const allowed = new Set(state.backup?.order);
  const rows = [...allowed, ...state.clients.map(({ name }) => name).filter((name) => !allowed.has(name))]
    .map((name) => state.clients.find((client) => client.name === name)).filter(Boolean);
  const list = h("ul", { class: "list order" });
  const context = h("p", { class: "muted small", "aria-live": "polite" });
  const save = button("Save", async () => {
    if ((await call("set_backup", { order: rows.map(({ name }) => name).filter((name) => allowed.has(name)) })) === undefined) return;
    await refresh();
    closeDialog();
  }, "main");

  const draw = () => {
    list.replaceChildren(...rows.map((client, i) => {
      const { name, model } = client;
      const move = (step, label) => h("button", {
        type: "button", class: "icon", disabled: !rows[i + step], "aria-label": `Move ${name} ${label}`,
        onclick: () => {
          rows.splice(i + step, 0, ...rows.splice(i, 1));
          draw();
          const moved = list.children[i + step].querySelectorAll("button");
          ([...moved].find((other) => other.ariaLabel.endsWith(label) && !other.disabled) ?? [...moved].find((other) => !other.disabled)).focus();
        },
      }, icon(label));
      return h("li", {}, h("label", { class: "grow" },
        h("input", { type: "checkbox", checked: allowed.has(name), onchange: ({ target }) => {
          if (target.checked) allowed.add(name); else allowed.delete(name);
          check();
        } }),
        h("span", {}, h("strong", {}, name), h("span", { class: "muted small" }, model ? joined(model.name, contextText(model.context)) : "Not available now"))),
      move(-1, "up"), move(1, "down"));
    }));
    check();
  };
  const check = () => {
    const chosen = rows.filter(({ name }) => allowed.has(name));
    save.disabled = chosen.length < 2;
    const lengths = chosen.map(({ model }) => model?.context).filter(Boolean);
    const shortest = chosen.find(({ model }) => model?.context === Math.min(...lengths));
    context.textContent = chosen.length < 2 ? "Choose at least two."
      : Math.max(...lengths) > Math.min(...lengths) ? `Your apps will count with ${contextText(shortest.model.context)}, the shortest one here (${shortest.name}).`
        : "";
  };
  draw();
  openDialog(h("div", {}, title("Switch automatically", "backup"),
    h("p", {}, "Apps use one address. The first one in this order that can answer gets the request."), list, context,
    h("p", {}, "Whoever answers can read what your apps send. Choose only those you trust with everything."),
    h("div", { class: "row end" }, button("Cancel", closeDialog), save)));
  check();
}

/// Jediné místo, kde je vše potřebné k napojení aplikace. Bez názvu jde o společnou adresu.
function appDialog(name) {
  const source = name === null ? state.backup : state.clients.find((client) => client.name === name);
  if (!source) return closeDialog();
  const connect = async (agent, on) => {
    if ((await call("connect_agent", { agent, connect: on, name })) === undefined) return;
    await refresh();
    appDialog(name);
  };
  const copied = (label, value, what = label) => h("div", { class: "field" }, label && h("p", {}, label),
    h("div", { class: "copy" }, h("code", { class: "grow" }, value), button("Copy", () => copy(value), "", { "aria-label": `Copy ${what}` })));
  openDialog(h("div", {}, title(name === null ? "Use with automatic switching" : `Use the model from ${name}`),
    h("p", {}, name === null ? `The app gets an answer from ${source.order[0]}, and if that is not possible, from ${new Intl.ListFormat("en-GB", { type: "disjunction" }).format(source.order.slice(1))}.`
      : "Choose the app where you want to use the model."),
    state.agents.map(({ id, name: agent, installed, error }) => {
      const connected = source.agents.find((used) => used.id === id);
      const text = error ? sentence(error)
        : !installed ? "Not found on this computer. If you install it, you can connect it here."
          : !connected ? `Your own ${agent} settings stay unchanged.${id === "claude" ? " Anthropic does not support other models in it, but it works in our tests." : ""}`
            : id === "opencode" ? `Connected. In OpenCode, type /models and choose ${name === null ? "Automatic switching" : `${source.model?.name ?? "the model"} (${name})`}. In OpenChamber, choose it in the list of models.`
              : "Connected. Start it with this command, without it everything works as before.";
      return h("section", {}, h("div", { class: "head" }, named("h3", id === "opencode" ? "OpenCode / OpenChamber" : agent, id),
        installed && !error && (connected ? button("Disconnect", () => connect(id, false), "", { "aria-label": `Disconnect ${agent}` })
          : button("Connect", () => connect(id, true), "main", { "aria-label": `Connect ${agent}` }))),
      h("p", { class: error ? "bad" : "muted" }, text),
      connected && id !== "opencode" && copied(null, connected.command, `command for ${agent}`));
    }),
    h("section", {}, named("h3", "Any other app", "other_app"),
      h("p", { class: "muted" }, "Choose an OpenAI-compatible provider in the app and enter these. If it asks for an API key, type anything."),
      copied("Base URL", source.address), copied("Model", source.model?.id ?? "auto")),
    h("div", { class: "row end" }, button("Done", closeDialog))));
}

// Domovská stránka

/// Nová verze. Obyčejná je nenápadný řádek, oprava bezpečnosti má být vidět.
function updateNotice({ version, safety }) {
  const { can_update, updating } = state;
  const text = updating && {
    downloading: () => `Downloading version ${version}, ${updating.percent} %`,
    finishing: () => "Waiting for answers in progress to finish. New requests are told to try again shortly",
    installing: () => `Installing. ${/Linux/.test(navigator.userAgent) ? "Your system may ask for a password. " : ""}Dropcord closes and opens again by itself`,
    failed: () => `Version ${version} was not installed: ${updating.reason}`,
  }[updating.step]();
  const busy = updating && updating.step !== "failed";
  const buttons = h("div", { class: "row" },
    button("See what is new", () => call("open_notes"), can_update || !safety ? "plain" : "main"),
    can_update && !busy && button(updating ? "Try again" : "Update now", () => call("install_update"), "main"));
  return h("ul", { class: "list" }, h("li", {}, dot(safety || (updating && !busy) ? "bad" : "good"), h("div", { class: "grow" },
    h("h3", { class: safety && "bad" }, safety ? `Version ${version} fixes a security problem` : `Version ${version} is available`),
    h("p", { class: "muted", role: "status" }, text ? sentence(text) : `You have ${state.version}.${safety ? " Install the new one soon." : ""}`)), !busy && buttons));
}

const changes = (releases) => releases.map(({ version, date, changes }) => h("section", { class: "news" },
  h("h3", {}, version, date && h("span", { class: "muted" }, ` ${new Date(`${date}T12:00`).toLocaleDateString("en", { dateStyle: "long" })}`)),
  h("ul", {}, changes.map(({ title, text }) => h("li", {}, title && h("strong", {}, `${title}. `), text)))));

/// Aplikace se od minula změnila. Zmizí, až ji uživatel zavře.
const newsNotice = ({ releases, failed }) => h("ul", { class: "list what-is-new" }, h("li", {}, dot(failed ? "bad" : "good"), h("div", { class: "grow" },
  h("h3", {}, failed ? `Version ${failed} was not installed` : `Dropcord was updated to ${state.version}`),
  failed && h("p", { class: "muted" }, "You still have the previous version and nothing is lost. Try again, or download the new one from our website."),
  releases.length > 0 && h("details", { open: true }, h("summary", {}, "What is new"), changes(releases))),
  button("Got it", () => call("close_news"))));

const newsDialog = async () => {
  const releases = await call("whats_new");
  if (releases) openDialog(h("div", {}, h("h2", {}, "What is new"), changes(releases), h("div", { class: "row end" }, button("Close", closeDialog))));
};

/// Zeptá se jednou, než se poprvé něco nainstaluje samo.
const automaticNotice = () => h("ul", { class: "list" }, h("li", {}, dot("good"), h("div", { class: "grow notice" },
  named("h3", "Should Dropcord update itself?", "automatic"),
  h("p", { class: "muted" }, "It waits until nobody has used the model for 10 minutes and this window is closed. Nobody has to be invited again. You can change it in Settings."),
  h("div", { class: "row" }, button("Update automatically", () => call("set_automatic", { automatic: true }), "main"),
    button("Ask me every time", () => call("set_automatic", { automatic: false }))))));

/// Relay některou stranu zpomaluje. Říká to jádro, tady je k tomu cesta ven.
const slowedNotice = () => h("ul", { class: "list" }, h("li", {}, dot("wait"), h("div", { class: "grow notice" },
  named("h3", "The relay server is slow", "slowed"),
  state.slowed.map(({ text }) => h("p", {}, text)),
  h("p", {}, `Your own relay server has no such limit, and the guide takes you through it step by step.${state.host ? "" : " Whoever shares the model chooses the relay, so send the guide to them."}`),
  h("div", { class: "row" }, button("Run your own relay", () => call("open_own_relay"), "main"),
    button("Where to rent a server", () => call("open_partner", { id: null }))))));

/// Kdo ještě chodí přes předchozí server.
const movingNotice = (moving) => h("ul", { class: "list" }, h("li", {}, dot("wait"), h("div", { class: "grow notice" },
  named("h3", `Moving to ${moving[0].to}`, "moving"),
  moving.map(({ text }) => h("p", { class: "muted" }, text)),
  h("div", { class: "row" }, button("Stop waiting", () => confirmDialog("Stop using the previous server?",
    "Devices and links that still use it will not find this computer any more. They will need a new invite link.",
    "Stop using it", () => call("forget_old_relay")))))));

const choice = (name, text, needs, action) => h("button", { type: "button", class: "choice", onclick: action },
  h("strong", {}, name), h("span", {}, text), h("span", { class: "muted small" }, needs));
const welcome = () => [
  h("section", {}, h("h2", {}, "Use an AI model from another computer"),
    h("ol", { class: "next" },
      h("li", {}, "The computer that runs the model shares it and creates an invite link."),
      h("li", {}, "The other computer opens the link in Dropcord."),
      h("li", {}, "Apps on that computer can use the model as if it ran there."))),
  h("section", {}, h("h2", {}, "What do you want to do on this computer?"), shareChoice(), joinChoice()),
];
const shareChoice = () => choice("Share a model from this computer", "You run an AI model here and want to use it from other devices or let friends use it.",
  "You need an engine with a loaded model, for example Basalt.", () => show("setup"));
const joinChoice = () => choice("Use a shared model", "Someone shares their model with you, or you share one from your other computer.",
  "You need the invite link they sent you.", () => joinDialog());

function homePage() {
  const { host, host_error, clients, clients_error } = state;
  const errors = [host_error, clients_error].filter(Boolean).map((error) => h("p", { class: "bad" }, sentence(error)));
  const news = (state.news.releases.length > 0 || state.news.failed) && newsNotice(state.news);
  const undecided = state.can_automate && state.check_updates && state.automatic === null;
  return [
    state.update && updateNotice(state.update),
    news,
    undecided && !news && (host || clients.length > 0) && automaticNotice(),
    ...errors,
    state.slowed.length > 0 && slowedNotice(),
    host?.moving.length > 0 && movingNotice(host.moving),
    host && modelSection(host),
    host && devicesSection(host),
    clients.length > 0 && clientsSection(),
    // Druhá role jen jako nenápadná možnost, většina lidí potřebuje jednu.
    !host && !clients.length && !errors.length && welcome(),
    host && !clients.length && h("div", {}, button("Use a shared model", () => joinDialog(), "plain")),
    !host && !host_error && clients.length > 0 && h("div", {}, button("Share a model from this computer", () => show("setup"), "plain")),
    (host || clients.length > 0) && h("p", { class: "muted small" }, `You can close this window. ${host ? "Sharing" : "The connection"} keeps running${autostart ? " and starts again when you sign in" : ""}. To come back, start Dropcord again or use its icon near the clock, if your system shows one.`),
  ].flat();
}

// První nastavení ve třech krocích

/// Výběr relaye: servery z nabídky od nejbližšího a vlastní server. Kdo ještě nesdílí, má vybraný nejbližší.
function relayFields(host) {
  let offered = byDistance(state.offered_relays);
  const closest = () => (offered.find(({ id }) => !brakes(id)) ?? offered[0])?.id ?? "";
  const chosen = host ? offered.find((relay) => relay.id === host.relay_address)?.id ?? "" : closest();
  const address = h("input", { name: "relay", required: !chosen, value: chosen ? "" : host?.relay_address ?? "", placeholder: "https://relay.example.org", spellcheck: "false" });
  const token = h("input", { name: "token", type: "password", autocomplete: "off", placeholder: host?.has_token ? "Saved, fill in only to change it" : "" });
  /// Adresu a token má jen vlastní server.
  const ownFields = h("div", { class: "two", hidden: Boolean(chosen) }, field("Address", address), field("Access token", token, null, "token"));
  if (!offered.length) return [ownFields];

  const partner = h("p", { class: "muted small" });
  const showPartner = (id) => {
    const relay = offered.find((relay) => relay.id === id);
    if (!relay) return partner.replaceChildren("Do you not have one yet? A small server is enough. ",
      button("Where to rent a server", () => call("open_partner", { id: null }), "plain"), " ",
      button("How to set it up", () => call("open_own_relay"), "plain"));
    partner.replaceChildren(...(relay.buy_url ? [button(`Get your own server from ${relay.provider}`, () => call("open_partner", { id }), "plain"), " Partner link, it supports Dropcord. "] : []),
      button("Get your own relay server", () => call("open_partner", { id: null }), "plain"), " ",
      button("Terms of the free servers", () => call("open_terms"), "plain"));
  };
  showPartner(chosen);
  let touched = false;
  const select = (id) => {
    ownFields.hidden = id !== "";
    address.required = id === "";
    showPartner(id);
  };
  const choose = ({ target }) => { touched = true; select(target.value); };
  const row = (id, ...content) => h("li", {}, h("label", {}, h("input", { type: "radio", name: "server", value: id, checked: id === chosen, onchange: choose }), content));
  const about = (name, text) => h("span", { class: "grow" }, h("strong", {}, name), h("span", { class: "muted small" }, text));
  const servers = offered.map((relay) => {
    const load = h("span", { class: "load small" });
    return { id: relay.id, load, row: row(relay.id,
      h("img", { class: "flag", src: `flags/${encodeURIComponent(relay.country)}.svg`, alt: relay.country, title: relay.country }),
      about(relay.name, joined(relay.city, relay.promo_code && `promo code ${relay.promo_code}`)), load) };
  });
  const list = h("ul", { class: "list servers", role: "radiogroup", "aria-label": "Relay server" },
    servers.map(({ row }) => row), row("", h("span", { class: "flag" }), about("My own relay", "You enter its address")));
  /// Seřadí se jednou, hned po prvním měření. Potom by řádky utíkaly pod rukou.
  let sorted = measured(offered);
  const sort = () => {
    sorted = true;
    if (touched || list.contains(document.activeElement)) return;
    offered = byDistance(offered);
    list.prepend(...offered.map(({ id }) => servers.find((server) => server.id === id).row));
    if (host) return;
    list.querySelector(`input[value="${CSS.escape(closest())}"]`).checked = true;
    select(closest());
  };
  const update = () => {
    servers.forEach(({ id, load }) => load.replaceChildren(...loadView(id)));
    if (!sorted && measured(offered)) sort();
  };
  update();
  // Formulář se nepřekresluje, posluchač skončí s ním.
  const refresh = () => ownFields.isConnected ? update() : document.removeEventListener("loads", refresh);
  document.addEventListener("loads", refresh);
  return [
    list, partner, ownFields,
  ];
}
const chosenRelay = ({ elements }) => elements.server?.value || elements.relay.value.trim();

const step = (mark, name, about, ...content) => h("li", {}, mark, h("div", { class: "grow" }, named("h3", name, about), content));

/// Co engine nabízí. `null` u modelu znamená, že engine neříká, co má načtené.
function offerText(models) {
  const loaded = models.filter((model) => model.loaded).map((model) => model.name);
  if (loaded.length) return `${loaded.join(", ")} loaded`;
  const unknown = models.filter((model) => model.loaded === null);
  if (!unknown.length) return "No model loaded";
  return unknown.length === 1 ? unknown[0].name : `${unknown.length} models`;
}

/// Výběr z nalezených enginů, adresu zapíše do pole `address`.
function engineList(engines, address) {
  const rows = engines.map(({ addr, engine, models }) => {
    const radio = h("input", { type: "radio", name: "found_engine", value: addr, onchange: () => {
      address.value = addr;
      address.dispatchEvent(new Event("change"));
    } });
    return { radio, row: h("li", {}, h("label", {}, radio,
      h("span", { class: "grow" }, h("strong", {}, engine ?? "Engine"), h("span", { class: "muted small" }, offerText(models))),
      h("span", { class: "muted small" }, addr))) };
  });
  const mark = () => rows.forEach(({ radio }) => { radio.checked = radio.value === address.value.trim(); });
  address.addEventListener("change", mark);
  mark();
  return h("ul", { class: "list servers", role: "radiogroup", "aria-label": "Engine" }, rows.map(({ row }) => row));
}
/// Výběr modelu, když jich engine nabízí víc. Engine se změní až po uložení, voláním `apply`.
function modelChoice(when) {
  const element = h("div", { hidden: true });
  let models = [], select = null;
  const picked = () => models.find((model) => model.name === select?.value);
  const loaded = () => models.find((model) => model.loaded);
  return {
    element,
    /// `view` je odpověď enginu, `null` výběr schová.
    show(view) {
      models = view?.models.length > 1 ? view.models : [];
      element.hidden = !models.length;
      select = null;
      if (!models.length) return element.replaceChildren();
      const name = view.engine ?? "your engine";
      const silent = models.every((model) => model.loaded === null);
      const hint = h("p", { class: "muted small", "aria-live": "polite" });
      const explain = () => {
        const model = picked();
        hint.textContent = model?.loaded === false ? `${sentence(name)} loads it when you ${when}${loaded() ? `, instead of ${loaded().name}` : ""}. It can take a few minutes.`
          : silent ? `${sentence(name)} does not say which model is loaded, so choose it here.` : model ? "" : "You can load a model in it later, it is then shared automatically.";
        hint.hidden = !hint.textContent;
      };
      select = h("select", { name: "model", required: silent, onchange: explain },
        !loaded() && h("option", { value: "" }, silent ? "Choose a model" : "None for now"),
        models.map((model) => h("option", { value: model.name, selected: model === loaded() }, joined(model.name, contextText(model.context), model.loaded && "loaded"))));
      explain();
      element.replaceChildren(field("Model to share", select), hint);
    },
    async apply() {
      const model = picked();
      if (!model) return;
      if (model.loaded === false) await switchModel(model.name);
      else if (model !== loaded() || models.filter((other) => other.loaded).length > 1) {
        await call("choose_model", { model: model.name });
        await askEngine();
      }
    },
  };
}
const findEngines = () => invoke("find_engines").catch(() => []);

function setupPage({ engines, name }) {
  const mark = h("span", { class: "number" }, "1");
  const found = h("p", { class: "muted", "aria-live": "polite" });
  const address = h("input", { name: "engine", required: true, spellcheck: "false", pattern: "\\S+:\\d+", title: "For example 127.0.0.1:8080", value: engines[0]?.addr ?? "", placeholder: "127.0.0.1:8080" });
  const key = h("input", { name: "engine_key", type: "password", autocomplete: "off", placeholder: "Usually not needed" });
  const choice = h("div");
  const model = modelChoice("start sharing");
  /// S jediným enginem není z čeho vybírat.
  const summary = h("summary");
  const offer = () => {
    choice.replaceChildren(...(engines.length > 1 ? [engineList(engines, address)] : []));
    summary.textContent = ["Enter the address", "Change"][engines.length] ?? "Another address";
  };
  offer();
  const change = h("details", { open: !engines.length }, summary,
    h("div", { class: "two" }, field("Engine address", address), field("API key", key, null, "engine_key")));

  const look = async () => {
    const addr = address.value.trim();
    // Než engine odpoví, nesmí jít vybrat model toho předchozího.
    model.show(null);
    const view = addr ? await invoke("probe_engine", { addr, key: key.value.trim() }).catch(() => null) : null;
    if (addr !== address.value.trim()) return;
    model.show(view);
    mark.className = view ? "number done" : "number";
    mark.replaceChildren(view ? icon("check") : "1");
    if (!addr) found.textContent = "No engine with a model found on this computer. Start the program that runs your model and load a model in it, then look again.";
    else if (!view) found.textContent = `Nothing is responding at ${addr}. Start your engine, then look again.`;
    else {
      const loaded = view.models.filter((model) => model.loaded).map((model) => model.name);
      const several = engines.length > 1 && engines.some((engine) => engine.addr === addr);
      const name = view.engine ?? "an engine";
      found.textContent = several ? "Several engines are running on this computer. Choose the one to share."
        : loaded.length ? `Found ${name} with ${loaded.join(", ")} loaded.` : `Found ${name}.`;
      if (view.models.length < 2 && !loaded.length) found.append(` ${several ? "The chosen one" : "It"} has no model loaded yet. You can continue and load one later.`);
    }
    again.hidden = Boolean(view);
  };
  const again = button("Look again", async () => {
    engines = await findEngines();
    address.value = address.value.trim() || (engines[0]?.addr ?? "");
    offer();
    await look();
  });
  address.addEventListener("change", look);
  key.addEventListener("change", look);
  look();

  return [onSubmit(h("form", {}, h("ol", { class: "steps" },
    step(mark, "Your model", "engine", found, choice, model.element, h("div", {}, again), change),
    step(h("span", { class: "number" }, "2"), "Relay server", "relay",
      h("p", { class: "muted" }, "A small server that helps your devices find each other over the internet. It cannot read what you send. You can keep the one already chosen."),
      relayFields(null)),
    step(h("span", { class: "number" }, "3"), "Name of this computer", "name",
      h("input", { name: "name", required: true, maxlength: 64, value: name, "aria-label": "Name of this computer" }),
      h("p", { class: "muted small" }, "People you invite will see it."))),
  h("div", { class: "row end" }, h("p", { class: "muted small grow" }, "Nobody can use your model yet. Next you choose who to invite."), submitButton("Start sharing"))),
  async (form) => {
    const { elements } = form;
    const saved = await call("save_host", { form: {
      name: elements.name.value.trim(), relay: chosenRelay(form), relay_name: "", token: elements.server?.value ? "" : elements.token.value.trim(),
      relay_only: false, engine: elements.engine.value.trim(), engine_key: elements.engine_key.value.trim(), parallel: 4,
    } });
    if (saved === undefined) return;
    await show("home");
    await model.apply();
  })];
}

// Nastavení

const DAYS = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

/// Rozvrh sdílení. Ukládá se hned, bez tlačítka.
function scheduleFields({ schedule }) {
  const [from, to] = [schedule.from, schedule.to].map((time) => time.slice(0, 5));
  const allDay = from === "00:00" && to === "00:00";
  const active = !allDay || schedule.days.length > 0;
  const clock = (value, name) => h("input", { type: "time", required: true, value, "aria-label": name, onchange: () => later() });
  const start = clock(active ? from : "18:00", "Sharing starts"), end = clock(active ? to : "08:00", "Sharing ends");
  const days = DAYS.map((day) => h("input", { type: "checkbox", value: day, checked: !schedule.days.length || schedule.days.includes(day), onchange: () => save() }));
  const save = async () => {
    const chosen = days.filter((day) => day.checked).map((day) => day.value);
    const limited = !fields.hidden;
    if (limited && !chosen.length) return toast("Choose at least one day", true);
    if (limited && !(start.value && end.value)) return;
    clearError();
    const saved = await call("set_schedule", limited
      ? { hours: `${start.value}-${end.value}`, days: chosen.length < DAYS.length ? chosen.join() : "" } : { hours: "", days: "" });
    if (saved === undefined) return;
    await refresh();
    toast(state.host?.paused?.reason === "schedule" ? `Saved. ${sharing(state.host)[1]}` : "Saved");
  };
  // Čas se píše po číslicích a mezihodnota by sdílení na chvíli vypnula.
  let timer;
  const later = () => { clearTimeout(timer); timer = setTimeout(save, 800); };
  const fields = h("div", { class: "schedule", hidden: !active },
    h("div", { class: "row" }, "From", start, "to", end),
    h("div", { class: "row" }, days.map((day) => h("label", {}, day, day.value))));
  return [check("schedule", "Share only at certain times", active, "Outside them sharing pauses by itself.", ({ target }) => {
    fields.hidden = !target.checked;
    save();
  }), fields];
}

/// Funguje i s vypnutou pravidelnou kontrolou, uživatel se ptá sám.
async function checkNow() {
  const version = await call("check_now");
  if (version === undefined) return;
  if (!version) return toast(`You have the newest version, ${state.version}`);
  await refresh();
  await show("home");
}

/// Engine v nastavení. Když jich tu běží víc, jde vybrat ze seznamu.
function engineFields(host) {
  const address = h("input", { name: "engine", required: true, spellcheck: "false", pattern: "\\S+:\\d+", title: "For example 127.0.0.1:8080", value: host.engine });
  const key = h("input", { name: "engine_key", type: "password", autocomplete: "off" });
  /// Klíč dosavadního enginu jinému neplatí a po uložení se zapomene.
  const hint = () => { key.placeholder = host.has_engine_key && address.value.trim() === host.engine ? "Saved, fill in only to change it" : "Usually not needed"; };
  address.addEventListener("change", hint);
  hint();
  const choice = h("div", { hidden: true });
  /// Model dosavadního enginu se mění na hlavní stránce.
  const model = modelChoice("save");
  const look = async () => {
    const addr = address.value.trim();
    model.show(null);
    const view = addr === host.engine ? null : await invoke("probe_engine", { addr, key: key.value.trim() }).catch(() => null);
    if (addr === address.value.trim()) model.show(view);
  };
  address.addEventListener("change", look);
  key.addEventListener("change", look);
  findEngines().then((engines) => {
    if (!engines.some(({ addr }) => addr !== host.engine)) return;
    choice.hidden = false;
    choice.replaceChildren(h("p", { class: "muted small" }, "Engines running on this computer:"), engineList(engines, address));
  });
  return { fields: [field("Engine address", address, null, "engine"), field("Engine API key", key, null, "engine_key")], choice: [choice, model.element], apply: model.apply };
}

function settingsPage() {
  const { host } = state;
  const engine = host && engineFields(host);
  const automatic = state.can_automate && h("div", {}, check("automatic", "Install new versions automatically", state.automatic === true,
    "When nobody has used the model for 10 minutes and this window is closed. A new version waits two days after its release, a security fix does not.",
    (event) => call("set_automatic", { automatic: event.target.checked })));
  if (automatic) automatic.querySelector("input").disabled = !state.check_updates;
  return [
    h("section", {}, h("h2", {}, "General"),
      check("autostart", "Start when I sign in", autostart, "Runs in the background, without this window.",
        (event) => call("set_autostart", { enabled: event.target.checked }).then(askAutostart)),
      host && check("battery", "Share while on battery", host.share_on_battery, "Otherwise sharing pauses until you plug in.",
        (event) => call("share_on_battery", { allowed: event.target.checked })),
      host && scheduleFields(host),
      host && check("owner_first", "My own use goes first", host.owner_first, reports === false
        ? "Your engine does not report what it is doing, so this has no effect with it."
        : "Requests from others wait while you use the model on this computer.",
        (event) => call("owner_first", { enabled: event.target.checked })),
      check("updates", "Check for new versions", state.check_updates, "Asks our website once a day and when you open this window.",
        (event) => {
          if (automatic) automatic.querySelector("input").disabled = !event.target.checked;
          return call("check_updates", { enabled: event.target.checked });
        }),
      automatic,
      check("notices", "Show notifications", state.notices, "When a device connects or reaches its limit, when sharing pauses on battery, when a relay server is slow and when a new version waits for you.",
        (event) => call("set_notices", { enabled: event.target.checked }))),
    host && onSubmit(h("form", {},
      h("section", {}, h("h2", {}, "This computer"), h("div", { class: "two" },
        field("Name", h("input", { name: "name", required: true, maxlength: 64, value: host.name }), "People you invite see it.", "name"),
        field("Requests at once", h("input", { name: "parallel", type: "number", min: 1, max: 1024, required: true, value: host.parallel }), "Others wait in a queue.", "parallel"),
        engine.fields), engine.choice),
      h("section", {}, named("h2", "Relay server", "relay"), relayFields(host),
        field("Display name", h("input", { name: "relay_name", maxlength: 64, value: host.relay_name ?? "", placeholder: "Optional" }), "For your own relay, for example your company name. People you invite see it.", "relay_name"),
        check("relay_only", "Hide my IP address", host.relay_only, "Sends everything through the relay, which can be slower.")),
      h("div", { class: "row end" }, h("span", { class: "muted small" }, "Saving briefly disconnects devices. They reconnect by themselves."), submitButton("Save"))),
    async (form) => {
      const { elements } = form;
      const relay = chosenRelay(form);
      const saved = await call("save_host", { form: {
        name: elements.name.value.trim(), relay, relay_name: elements.server?.value ? "" : elements.relay_name.value,
        token: elements.server?.value ? "" : elements.token.value.trim(), relay_only: elements.relay_only.checked, engine: elements.engine.value.trim(),
        engine_key: elements.engine_key.value.trim(), parallel: Number(elements.parallel.value),
      } });
      if (saved === undefined) return;
      await show("home");
      toast("Saved");
      await engine.apply();
    }),
    h("div", { class: "row" }, h("p", { class: "muted small grow" }, `Dropcord ${state.version}. Closing this window keeps it running.`, " ", button("Check for updates", checkNow, "plain"), " ", button("What is new", newsDialog, "plain"), " ", button("Report a problem", () => call("open_report"), "plain")), button("Quit and disconnect", () => call("quit"))),
  ];
}

// Spotřeba

const PERIODS = [[1, "Today"], [7, "Last 7 days"], [30, "Last 30 days"], [90, "Last 90 days"]];
let period = 30;

/// Tabulka po modelech, pod každým kdo ho čerpal.
function usageTable(rows, gone) {
  const add = (sum, row) => {
    for (const key of ["requests", "input_tokens", "output_tokens"]) sum[key] = (sum[key] ?? 0) + row[key];
    return sum;
  };
  const models = new Map();
  for (const row of rows) {
    if (!models.has(row.model)) models.set(row.model, { sum: {}, people: new Map() });
    const model = models.get(row.model);
    const who = row.who ?? gone;
    add(model.sum, row);
    model.people.set(who, add(model.people.get(who) ?? {}, row));
  }
  const numbers = (sum) => [sum.requests, sum.input_tokens, sum.output_tokens].map((count) => h("td", { title: number.format(count) }, short.format(count)));
  const size = ({ sum }) => sum.input_tokens + sum.output_tokens;
  return h("div", { class: "table" }, h("table", {},
    h("thead", {}, h("tr", {}, ["Model", "Requests", "Input tokens", "Output tokens"].map((name) => h("th", { scope: "col" }, name)))),
    [...models].sort(([, a], [, b]) => size(b) - size(a)).map(([name, { sum, people }]) => h("tbody", {},
      h("tr", { class: "model" }, h("th", { scope: "rowgroup" }, name), numbers(sum)),
      [...people].map(([who, spent]) => h("tr", {}, h("th", { scope: "row" }, who), numbers(spent)))))));
}

function usageSection(title, about, rows, gone, empty) {
  const total = rows.reduce((sum, row) => sum + row.input_tokens + row.output_tokens, 0);
  return h("section", {}, h("div", { class: "head" }, named("h2", title, about), rows.length > 0 && h("span", { class: "muted" }, `${short.format(total)} tokens`)),
    rows.length ? usageTable(rows, gone) : h("p", { class: "empty" }, empty));
}

function usagePage({ shared, used }) {
  return [
    (state.host || shared.length > 0) && usageSection("Used by your devices", "usage_shared", shared, "Removed device", "No one used your model in this period."),
    (state.clients.length > 0 || used.length > 0) && usageSection("Used from others", "usage_used", used, "Removed connection", "You did not use anyone's model in this period."),
    h("p", { class: "muted small" }, "Only counts are saved, on this computer, for 90 days. Never what anyone wrote."),
  ];
}

async function showUsage() {
  const data = await call("usage", { days: period });
  if (data && view === "usage") fill($("usage"), usagePage(data));
}

/// Výběr období leží mimo překreslovanou část, jinak by se rozbalený zavíral.
const periodChoice = () => h("select", { class: "period", "aria-label": "Period", onchange: (event) => { period = Number(event.target.value); showUsage(); } },
  PERIODS.map(([days, name]) => h("option", { value: days, selected: days === period }, name)));

// Vykreslení

function fill(element, content) {
  // Zachová, kde uživatel stojí s klávesnicí.
  const controls = () => [...element.querySelectorAll("button, select")];
  const index = controls().indexOf(document.activeElement);
  element.replaceChildren(...content.flat().filter(Boolean));
  if (index >= 0) controls()[index]?.focus();
  // Ikonka, nad kterou byla myš, už neexistuje. Připnutá nápověda zůstane, jen když má kam ukazovat.
  if (helpOpen() && bubble.parentElement === document.body && !document.querySelector(shown.pinned ? `[data-help=${shown.key}]` : `[data-help=${shown.key}]:hover`)) hideHelp();
}

function render() {
  if (view !== "home") return;
  fill($("bar"), bar());
  fill($("page"), homePage());
}

async function show(name) {
  clearError();
  hideHelp();
  if (name === "home") {
    view = name;
    await refresh();
    await askEngine();
  } else if (name === "usage") {
    view = name;
    fill($("bar"), bar());
    fill($("page"), [periodChoice(), h("div", { id: "usage" })]);
    await showUsage();
  } else {
    const data = name === "setup" && { engines: await findEngines(), name: await invoke("computer_name") };
    await askAutostart();
    if (name === "settings") reports = state.host ? await invoke("engine_reports_activity").catch(() => null) : null;
    view = name;
    fill($("bar"), bar());
    fill($("page"), name === "setup" ? setupPage(data) : settingsPage());
    askLoads();
  }
  scrollTo(0, 0);
}

async function askAutostart() {
  autostart = await invoke("autostart");
}

async function refresh() {
  [state] = await Promise.all([invoke("snapshot"), askAutostart()]);
  render();
}

async function askEngine() {
  if (!state?.host || view !== "home") return;
  const before = JSON.stringify(engine);
  engine = await invoke("engine_models").then(({ models, engine: name }) => ({ models, name, error: null }),
    (error) => ({ models: null, name: null, error: String(error) }));
  if (JSON.stringify(engine) !== before) render();
}

await listen("state", ({ payload }) => {
  state = payload;
  noticePaired();
  render();
});
await show("home");
setInterval(askEngine, 3000);
askLoads();
setInterval(askLoads, 15000);
setInterval(() => { if (view === "usage") showUsage(); }, 5000);
// Odkazům vyprší platnost a změní se den, i když se nic neděje.
setInterval(() => { if (view === "home" && !document.hidden) refresh(); }, 60000);
