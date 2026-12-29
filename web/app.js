"use strict";
const $ = id => document.getElementById(id);
const key = location.hash.slice(1);
window.addEventListener("hashchange", () => location.reload());
const headers = {"X-ThinkShare-Key": key};
const destinations = [];
const external = [];
let nearby = [], selected = "";
const sessionKey = "thinkshare-session:" + key;
const transfers = [];
let device, history = [], files = [], lastInbox, active = null;
let historyKey, online = false, refreshing = false;

function size(bytes) {
  let index = 0;
  const units = ["B", "KiB", "MiB", "GiB", "TiB"];
  while (bytes >= 1024 && index < units.length - 1) {
    bytes /= 1024;
    index++;
  }
  return bytes.toFixed(index ? 1 : 0) + " " + units[index];
}

function node(tag, text, className) {
  const el = document.createElement(tag);
  if (text !== undefined) el.textContent = text;
  if (className) el.className = className;
  return el;
}

function button(text, action, className) {
  const el = node("button", text, className);
  el.onclick = action;
  return el;
}

function message(text) {
  $("notice").textContent = text;
  $("notice").hidden = false;
  clearTimeout(message.timer);
  message.timer = setTimeout(() => $("notice").hidden = true, 3500);
}

async function request(url, method = "GET") {
  const response = await fetch(url, {method, headers, cache: "no-store", signal: AbortSignal.timeout(12000)});
  if (!response.ok) throw new Error(await response.text());
  return response;
}

function page(name) {
  for (const id of ["transfer", "inbox", "history"]) $(id).hidden = id !== name;
  $("queue").hidden = name !== "transfer" || !transfers.length;
  for (const control of $("nav").children) {
    if (control.dataset.page === name) control.setAttribute("aria-current", "page");
    else control.removeAttribute("aria-current");
  }
  if (name === "inbox") refresh();
}

function row(name, description) {
  const el = node("div", undefined, "row");
  const details = node("div", undefined, "details");
  details.append(node("strong", name), node("small", description));
  el.append(details);
  return el;
}

function saveHistory() {
  try { localStorage.setItem(historyKey, JSON.stringify(history)); }
  catch { message("History is available for this tab only."); }
  $("events").replaceChildren(...history.map(item =>
    row(item.name, (item.direction === "In" ? "Received" : "Outgoing") + " · " + item.details)
  ));
  if (!history.length) $("events").append(node("p", "No transfers yet.", "empty"));
  $("clearHistory").disabled = !history.length;
}

function record(name, direction, details) {
  history.unshift({name, direction, details: details + " · " + new Date().toLocaleString()});
  history.length = Math.min(history.length, 100);
  saveHistory();
}

function confirmAction(title, details, label, action) {
  const dialog = $("confirmDialog");
  $("confirmTitle").textContent = title;
  $("confirmText").textContent = details;
  $("confirmAction").textContent = label;
  dialog.returnValue = "cancel";
  dialog.onclose = () => { if (dialog.returnValue === "confirm") action(); };
  dialog.showModal();
}

function renderFiles() {
  const query = $("search").value.trim().toLowerCase();
  $("inboxTitle").textContent = "Inbox (" + files.length + ")";
  const entries = files.filter(file => file.name.toLowerCase().includes(query));
  $("files").replaceChildren();
  if (!entries.length) {
    $("files").append(node("p", query ? "No files match this search." : "Your received files will appear here.", "empty"));
  }
  for (const file of entries) {
    const path = encodeURIComponent(file.name);
    const el = row(file.name, size(file.size) + " · " + new Date(file.modified).toLocaleString());
    const actions = node("div", undefined, "actions");
    if (file.delivery) {
      const save = node("a", "Save");
      save.href = "/inbox/" + file.delivery;
      save.download = file.name;
      actions.append(save);
      el.append(actions);
      $("files").append(el);
      continue;
    }
    const save = button("Save", async () => {
      try {
        const response = await fetch("/api/share/" + path, {
          method: "POST", headers: {...headers, "X-ThinkShare-Local": "1"}
        });
        if (!response.ok) throw new Error(await response.text());
        const link = node("a");
        link.href = (await response.json()).url;
        link.download = file.name;
        link.click();
      } catch (error) { message(error.message); }
    });
    actions.append(save, button("Share", async () => {
      try {
        const link = await (await request("/api/share/" + path, "POST")).json();
        showLink("Share " + file.name, "Anyone with this link can download this file for 15 minutes.", link.url);
      } catch (error) { message(error.message); }
    }), button("Delete", () => confirmAction("Delete file?", file.name + " will be removed from the receive folder.", "Delete", async () => {
      try {
        await request("/api/delete/" + path, "DELETE");
        await refresh();
      } catch (error) { message(error.message); }
    }), "danger"));
    el.append(actions);
    $("files").append(el);
  }
}

function renderDevices(data) {
  if (JSON.stringify(nearby) === JSON.stringify(data.devices) && $("nearby").childNodes.length) return;
  const newlyPaired = data.devices.find(peer => peer.paired && peer.online &&
    !nearby.some(old => old.id === peer.id && old.paired));
  nearby = data.devices;
  $("identity").textContent = "This device · " + data.name;
  const list = $("nearby");
  list.replaceChildren();
  if (!nearby.length) list.append(node("p", "Waiting for another device to join.", "empty"));
  for (const peer of nearby) {
    const el = row(peer.name, !peer.online ? "Offline" : peer.paired ? "Paired" : "Available");
    const action = button(peer.paired ? "Send" : "Pair", async () => {
      action.disabled = true;
      try {
        if (!peer.paired) await request("/api/pair/" + peer.id, "POST");
        selected = peer.id;
        await refreshDevices();
        $("browse").focus();
      } catch (error) { message(error.message); }
      finally { action.disabled = !peer.online; }
    });
    action.disabled = !peer.online;
    el.append(action);
    list.append(el);
  }
  if (newlyPaired && (!selected || selected === device.device.id)) selected = newlyPaired.id;
}

async function refreshDevices() {
  const response = await request("/api/nearby");
  renderDevices(await response.json());
  updateDestinations();
}

async function refresh() {
  if (refreshing || !device) return;
  refreshing = true;
  try {
    await refreshDevices();
    const next = await (await request("/api/files")).json();
    const ids = new Set(next.map(file => file.delivery || file.name + ":" + file.modified));
    if (lastInbox) {
      for (const file of next) {
        if (!lastInbox.has(file.delivery || file.name + ":" + file.modified)) {
          record(file.name, "In", size(file.size));
          if (file.delivery) message("Received " + file.name + " · Open Inbox to save");
        }
      }
    }
    lastInbox = ids;
    if (JSON.stringify(files) !== JSON.stringify(next)) {
      files = next;
      renderFiles();
    }
    $("nav").querySelector("[data-page=inbox]").textContent = files.length ? "Inbox (" + files.length + ")" : "Inbox";
    if (device.owner) {
      const peers = await (await request("/api/devices")).json();
      $("linkHelp").dataset.nearby = peers.map(peer => peer.name + " (" + peer.url + ")").join(", ");
    }
    setOnline(true);
  } catch { setOnline(false); }
  finally { refreshing = false; }
}

function setOnline(connected) {
  online = connected;
  $("status").textContent = online ? "Connected" : "Offline";
  $("problem").hidden = online;
  $("problem").textContent = online ? "" : "Connection lost. Check the server and reopen the current pairing link.";
  $("browse").disabled = !online;
}

function showLink(title, help, link) {
  $("linkTitle").textContent = title;
  $("linkHelp").textContent = help;
  $("link").value = link;
  $("link").readOnly = !!link;
  $("applyLink").textContent = link ? "Copy link" : "Add device";
  $("linkDialog").showModal();
  $("link").select();
}

async function copyLink(link) {
  try {
    await navigator.clipboard.writeText(link);
    message("Link copied");
    return true;
  } catch { return false; }
}

function chooseDestination() {
  selected = $("destination").value;
  const target = destinations.find(item => item.id === selected);
  $("drop").hidden = !target;
  $("target").textContent = target ? "Maximum 2 GiB per file" : "Tap Pair next to a device to send files.";
}

function updateDestinations() {
  const options = [];
  if (device.owner) options.push({id: device.device.id, name: "This computer", url: location.origin, key});
  for (const peer of nearby) {
    if (peer.online && peer.paired) options.push({...peer, url: location.origin, key: headers["X-ThinkShare-Key"]});
  }
  options.push(...external);
  const select = $("destination");
  const wanted = options.find(item => item.id === selected);
  const choice = wanted?.id || (options.length === 1 && !selected ? options[0]?.id : "");
  const current = Array.from(select.options).map(option => option.value);
  const next = options.map(item => item.id);
  if (JSON.stringify(current.slice(1)) !== JSON.stringify(next) || !current.length) {
    select.replaceChildren(new Option("Choose a device", ""), ...options.map(item => new Option(item.name, item.id)));
    select.options[0].disabled = true;
  }
  destinations.splice(0, destinations.length, ...options);
  select.value = choice || "";
  $("destinations").hidden = !options.length;
  chooseDestination();
}

function addDestination(target) {
  const index = external.findIndex(item => item.url === target.url);
  external[index < 0 ? external.length : index] = {...target, id: target.url};
  selected = target.url;
  updateDestinations();
}

$("connect").onclick = () => {
  const nearby = $("linkHelp").dataset.nearby;
  showLink("Add a device", "Paste the upload link from the other computer." + (nearby ? " Nearby: " + nearby : ""), "");
};
$("closeLink").onclick = () => $("linkDialog").close();
$("applyLink").onclick = async () => {
  const value = $("link").value.trim();
  if ($("link").readOnly) {
    if (await copyLink(value)) $("linkDialog").close();
    else { $("link").select(); message("Press Ctrl+C to copy the selected link."); }
    return;
  }
  try {
    const url = new URL(value);
    if (url.protocol !== "http:" || url.port !== "8767" || url.username || url.password ||
        url.pathname !== "/" || url.search || !/^#[a-f0-9]{32}$/.test(url.hash)) throw new Error();
    if (url.origin === location.origin || url.origin === device.device.url) {
      $("destination").value = device.device.id;
      chooseDestination();
    } else {
      addDestination({name: url.hostname, url: url.origin, key: url.hash.slice(1)});
    }
    $("linkDialog").close();
  } catch { $("linkHelp").textContent = "Paste a complete ThinkShare upload link, including the part after #."; }
};

function updateTransfer(item) {
  const {file, target, status, done, started} = item;
  const elapsed = Math.max((performance.now() - started) / 1000, .1);
  const percent = file.size ? Math.min(100, Math.floor(done / file.size * 100)) : 0;
  const rate = status === "Sending" ? " · " + percent + "% · " + size(done / elapsed) + "/s" : "";
  item.details.textContent = size(file.size) + " · " + target.name + " · " + status + rate;
  item.bar.value = status === "Completed" ? 100 : percent;
  item.action.hidden = status === "Completed";
  item.action.textContent = ["Failed", "Cancelled"].includes(status) ? "Retry" : "Cancel";
}

function finish(item, status) {
  item.status = status;
  item.xhr = null;
  updateTransfer(item);
  record(item.file.name, "Out", size(item.file.size) + " · " + item.target.name + " · " + status);
  active = null;
  if (status === "Completed" && device.owner && item.target.url === location.origin) refresh();
  sendNext();
}

function sendNext() {
  if (active) return;
  const item = transfers.find(entry => entry.status === "Waiting");
  if (!item) return;
  active = item;
  item.status = "Sending";
  item.started = performance.now();
  const xhr = item.xhr = new XMLHttpRequest();
  const form = new FormData();
  form.append("files", item.file, item.file.name);
  xhr.open("POST", item.target.url + "/api/upload");
  xhr.setRequestHeader("X-ThinkShare-Key", item.target.key);
  if (item.target.url === location.origin) xhr.setRequestHeader("X-ThinkShare-To", item.target.id);
  xhr.upload.onprogress = event => {
    item.done = event.lengthComputable ? event.loaded / event.total * item.file.size : event.loaded;
    updateTransfer(item);
  };
  xhr.onload = () => {
    if (xhr.status >= 200 && xhr.status < 300) {
      let saved;
      try { saved = JSON.parse(xhr.responseText)[0]; }
      catch { finish(item, "Failed"); message("Unexpected server response."); return; }
      if (!saved?.name) { finish(item, "Failed"); return; }
      if (saved.name !== item.file.name) item.title.textContent = saved.name;
      finish(item, "Completed");
    } else {
      finish(item, "Failed");
      message(xhr.responseText || "Upload failed.");
    }
  };
  xhr.onerror = () => { finish(item, "Failed"); message("Could not reach the destination."); };
  xhr.onabort = () => finish(item, "Cancelled");
  updateTransfer(item);
  xhr.send(form);
}

function enqueue(list) {
  const target = destinations.find(item => item.id === selected);
  if (!online || !target) return;
  for (const file of list) {
    if (file.size > device.max_file_size) {
      message(file.name + " exceeds the 2 GiB limit.");
      continue;
    }
    const item = {file, target, status: "Waiting", done: 0};
    const el = item.row = row(file.name, "");
    item.title = el.querySelector("strong");
    item.details = el.querySelector("small");
    item.bar = node("progress");
    item.bar.max = 100;
    item.bar.setAttribute("aria-label", file.name);
    el.querySelector(".details").append(item.bar);
    item.action = button("Cancel", () => {
      if (item.xhr) item.xhr.abort();
      else if (item.status === "Waiting") { item.status = "Cancelled"; updateTransfer(item); }
      else { item.status = "Waiting"; item.done = 0; updateTransfer(item); sendNext(); }
    });
    el.append(item.action);
    transfers.push(item);
    $("transfers").append(el);
    updateTransfer(item);
  }
  $("queue").hidden = !transfers.length;
  sendNext();
}

$("clearQueue").onclick = () => {
  for (let i = transfers.length - 1; i >= 0; i--) {
    if (["Waiting", "Sending"].includes(transfers[i].status)) continue;
    transfers[i].row.remove();
    transfers.splice(i, 1);
  }
  $("queue").hidden = !transfers.length;
};
$("clearHistory").onclick = () => {
  confirmAction("Clear history?", "This removes the transfer list from this browser.", "Clear history", () => { history = []; saveHistory(); });
};
$("search").oninput = renderFiles;
$("destination").onchange = chooseDestination;
$("browse").onclick = () => $("picker").click();
$("picker").onchange = () => { enqueue($("picker").files); $("picker").value = ""; };
for (const type of ["dragover", "drop"]) document.addEventListener(type, event => event.preventDefault());
$("drop").ondragover = () => $("drop").classList.add("over");
$("drop").ondragleave = () => $("drop").classList.remove("over");
$("drop").ondrop = event => { $("drop").classList.remove("over"); enqueue(event.dataTransfer.files); };
window.addEventListener("beforeunload", event => {
  if (active) { event.preventDefault(); event.returnValue = ""; }
});
for (const control of $("nav").children) control.onclick = () => page(control.dataset.page);

async function start() {
  try {
    if (!key) throw new Error("Open the private dashboard link from the terminal or scan an upload QR code.");
    device = await (await request("/api/status")).json();
    historyKey = "thinkshare:" + device.device.id + (device.owner ? ":owner" : ":guest");
    if (!device.owner) {
      let cached;
      try { cached = sessionStorage.getItem(sessionKey); } catch {}
      if (cached) {
        headers["X-ThinkShare-Key"] = cached;
        const check = await fetch("/api/nearby", {headers});
        if (!check.ok) cached = null;
      }
      if (!cached) {
        const name = navigator.userAgent.match(/Android|iPhone|iPad|Windows|Mac|Linux/)?.[0] || "Browser";
        const response = await fetch("/api/join", {
          method: "POST", headers: {"X-ThinkShare-Key": key, "Content-Type": "application/json"},
          body: JSON.stringify({name})
        });
        if (!response.ok) throw new Error(await response.text());
        const session = await response.json();
        headers["X-ThinkShare-Key"] = session.key;
        try { sessionStorage.setItem(sessionKey, session.key); } catch {}
      }
      historyKey = "thinkshare:" + headers["X-ThinkShare-Key"];
    }
    try {
      const saved = JSON.parse(localStorage.getItem(historyKey));
      if (Array.isArray(saved)) history = saved;
    } catch { /* Storage can be disabled in private browsing. */ }
    saveHistory();
    $("nav").hidden = false;
    $("pair").hidden = !device.owner;
    $("connect").hidden = !device.owner;
    document.body.classList.toggle("guest", !device.owner);
    $("folder").textContent = device.owner ? device.receive_dir : "Save files to this device before the session ends.";
    renderFiles();
    page("transfer");
    setOnline(true);
    if (device.owner) {
      $("copy").onclick = async () => {
        if (!await copyLink(device.pairing_url)) showLink("Upload link", "Open this link on a device on the same Wi-Fi.", device.pairing_url);
      };
      try {
        $("qr").src = URL.createObjectURL(await (await request("/api/qr.svg")).blob());
      } catch { $("qr").hidden = true; message("QR unavailable. Copy the upload link instead."); }
    }
    refresh();
    setInterval(refresh, 2000);
  } catch (error) {
    setOnline(false);
    $("problem").textContent = error.message;
  }
}
start();
