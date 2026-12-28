const invoke = window.__TAURI__?.core?.invoke;

const $ = (id) => document.getElementById(id);

let currentStatus = null;
let selectedMode = "TRANSPARENT_TUN";
let configHasSecret = false;
let toastTimer = null;
let pollTimer = null;
let logsTimer = null;

function showToast(msg) {
  const el = $("toast");
  el.textContent = msg;
  el.classList.remove("hidden");
  if (toastTimer) clearTimeout(toastTimer);
  toastTimer = setTimeout(() => el.classList.add("hidden"), 2400);
}

function showError(msg) {
  if (!msg) {
    $("errorBanner").classList.add("hidden");
    return;
  }
  $("errorText").textContent = msg;
  $("errorBanner").classList.remove("hidden");
}

function parseSlash24Prefix(raw) {
  if (!raw) return null;
  const host = String(raw).trim().split("/")[0].trim();
  const parts = host.split(".");
  if (parts.length !== 4) return null;
  const nums = parts.map((p) => {
    if (!/^\d{1,3}$/.test(p)) return NaN;
    const n = Number(p);
    return n >= 0 && n <= 255 ? n : NaN;
  });
  if (nums.some((n) => Number.isNaN(n))) return null;
  return `${nums[0]}.${nums[1]}.${nums[2]}`;
}

function updateSubnetWarning() {
  const a = parseSlash24Prefix($("cfgVirtualIp").value);
  const b = parseSlash24Prefix($("cfgGatewayEtIp").value);
  const mismatch = a && b && a !== b;
  $("subnetWarning").classList.toggle("hidden", !mismatch);
}

function updateModeSelection(mode) {
  selectedMode = mode || "TRANSPARENT_TUN";
  document.querySelectorAll(".mode-card").forEach((card) => {
    card.classList.toggle("selected", card.dataset.mode === selectedMode);
  });
}

function renderStatus(st) {
  currentStatus = st;

  const env = $("envBadge");
  env.textContent = st.homeLan ? "在家局域网" : "在外模式";
  env.classList.toggle("home", !!st.homeLan);
  env.classList.toggle("away", !st.homeLan);

  $("staleDnsBanner").classList.toggle("hidden", !st.staleDnsDetected);
  showError(st.lastError);

  $("gwMeta").textContent = `${st.gatewayLanIp} / ${st.gatewayEtIp}`;

  const pill = $("statusPill");
  pill.className = `status-pill ${st.phase}`;
  if (st.phase === "running") pill.textContent = "运行中";
  else if (st.phase === "starting") pill.textContent = "启动中";
  else if (st.phase === "stopping") pill.textContent = "停止中";
  else pill.textContent = "已停止";

  $("metricMode").textContent = st.modeLabel;
  if (st.mode === "TRANSPARENT_TUN") {
    $("metricModeSub").textContent = "原生网卡 + Mint :53";
  } else if (st.mode === "SYSTEM_PROXY") {
    $("metricModeSub").textContent = "免 TUN 系统代理";
  } else {
    $("metricModeSub").textContent = "零权限本地端口";
  }

  $("metricTraffic").textContent = `↑ ${st.txTotal} / ↓ ${st.rxTotal}`;
  if (st.mode === "TRANSPARENT_TUN") {
    $("metricDnsSub").textContent = st.dnsActive
      ? "DNS 已切至 Mint :53"
      : st.running
        ? "等待节点就绪后切换 DNS"
        : "启动后自动接管 DNS";
  } else if (st.mode === "SYSTEM_PROXY") {
    $("metricDnsSub").textContent = st.sysproxyActive ? "系统代理已接管" : "免 DNS 改动";
  } else {
    $("metricDnsSub").textContent = "不修改系统网络";
  }

  $("metricSecret").textContent = `${st.secretStoreLabel} · ${st.hasSecret ? "就绪" : "未填密钥"}`;
  $("metricSecret").classList.toggle("green", !!st.hasSecret);
  $("metricVersion").textContent = `EasyTier ${st.easytierVersion}`;

  $("metricHttp").textContent = `HTTP :${st.mihomoPort}`;
  $("metricPorts").textContent = `SOCKS :${st.localSocksPort} · PAC :${st.pacPort}`;

  const btn = $("btnToggle");
  if (st.phase === "running" || st.phase === "starting") {
    btn.textContent = st.phase === "starting" ? "停止启动" : "停止回家网关";
    btn.className = "primary-cta stop";
    btn.disabled = false;
  } else if (st.phase === "stopping") {
    btn.textContent = "正在停止并恢复 DNS…";
    btn.className = "primary-cta stop";
    btn.disabled = true;
  } else {
    btn.textContent = "一键启动回家网关";
    btn.className = "primary-cta start";
    btn.disabled = false;
  }

  renderPeers(st.peers || []);
}

function renderPeers(peers) {
  $("peersTitle").textContent = `实时组网节点 (${peers.length})`;
  const list = $("peersList");
  if (!peers.length) {
    list.innerHTML = `<div class="empty-state">${
      currentStatus?.running
        ? "正在连接中转并发现节点…"
        : "启动回家网关后显示实时组网节点与 P2P/中转延迟"
    }</div>`;
    return;
  }

  list.innerHTML = "";
  for (const p of peers) {
    const kind = p.isLocal ? "local" : p.isP2p ? "p2p" : "relay";
    const row = document.createElement("div");
    row.className = "peer-row";

    const left = document.createElement("div");
    left.className = "peer-left";
    const dot = document.createElement("span");
    dot.className = `dot ${kind}`;
    const info = document.createElement("div");
    const name = document.createElement("div");
    name.className = "peer-name";
    name.textContent = p.hostname || "unnamed";
    const ip = document.createElement("div");
    ip.className = "peer-ip";
    ip.textContent = p.ipv4;
    info.append(name, ip);
    left.append(dot, info);

    const badge = document.createElement("span");
    badge.className = `peer-badge ${kind}`;
    if (p.isLocal) {
      badge.textContent = "本机";
    } else if (p.isP2p) {
      const lossPart = p.loss && p.loss !== "-" ? ` · ${p.loss}` : "";
      badge.textContent = `P2P ${p.latencyMs}ms${lossPart}`;
    } else {
      badge.textContent = `中转 ${p.latencyMs}ms`;
    }

    row.append(left, badge);
    list.appendChild(row);
  }
}

async function refreshStatus() {
  if (!invoke) return;
  try {
    const st = await invoke("get_status");
    renderStatus(st);
  } catch (err) {
    console.error(err);
  }
}

async function toggleGateway() {
  if (!invoke || !currentStatus) return;
  const btn = $("btnToggle");
  btn.disabled = true;
  try {
    if (currentStatus.running) {
      await invoke("stop_gateway");
      showToast("已停止回家网关");
    } else {
      await invoke("start_gateway");
      showToast("正在启动回家网关…");
    }
  } catch (err) {
    showError(String(err));
  } finally {
    await refreshStatus();
  }
}

async function openConfig() {
  if (!invoke) return;
  const view = await invoke("get_config");
  const c = view.config;
  configHasSecret = !!view.hasSecret;
  updateModeSelection(c.mode);
  $("cfgNetworkName").value = c.networkName || "";
  $("cfgSecret").value = "";
  $("cfgSecret").placeholder = configHasSecret
    ? `已存入${view.secretStoreLabel}（留空保持不变）`
    : "首次启动必填";
  $("cfgPeers").value = c.peers || "";
  $("cfgVirtualIp").value = c.localVirtualIp || "";
  $("cfgHostname").value = c.hostname || "";
  $("cfgGatewayLanIp").value = c.gatewayLanIp || "";
  $("cfgGatewayEtIp").value = c.gatewayEtIp || "";
  $("cfgMihomoPort").value = c.mihomoPort;
  $("cfgPacPort").value = c.pacPort;
  $("cfgSocksPort").value = c.localSocksPort;
  updateSubnetWarning();
  $("configModal").classList.remove("hidden");
}

async function saveConfig() {
  if (!invoke) return;
  const view = await invoke("get_config");
  const cfg = {
    ...view.config,
    mode: selectedMode,
    networkName: $("cfgNetworkName").value.trim(),
    peers: $("cfgPeers").value.trim(),
    localVirtualIp: $("cfgVirtualIp").value.trim(),
    hostname: $("cfgHostname").value.trim(),
    gatewayLanIp: $("cfgGatewayLanIp").value.trim(),
    gatewayEtIp: $("cfgGatewayEtIp").value.trim(),
    mihomoPort: Number($("cfgMihomoPort").value) || 7897,
    pacPort: Number($("cfgPacPort").value) || 8080,
    localSocksPort: Number($("cfgSocksPort").value) || 10808,
  };
  const newSecret = $("cfgSecret").value.trim();
  try {
    const restarted = await invoke("save_config", {
      config: cfg,
      newSecret: newSecret || null,
    });
    $("configModal").classList.add("hidden");
    showToast(restarted ? "配置已保存，正在重启网关" : "配置已保存");
    await refreshStatus();
  } catch (err) {
    showError(String(err));
  }
}

async function copyText(text, label) {
  try {
    await navigator.clipboard.writeText(text);
    showToast(`已复制 ${label}`);
  } catch {
    showToast(text);
  }
}

async function refreshLogs() {
  if (!invoke) return;
  const lines = await invoke("get_logs");
  const view = $("logsView");
  view.textContent = lines.join("\n") || "暂无日志";
  view.scrollTop = view.scrollHeight;
}

function openLogs() {
  $("logsModal").classList.remove("hidden");
  refreshLogs();
  logsTimer = setInterval(refreshLogs, 2000);
}

function closeLogs() {
  $("logsModal").classList.add("hidden");
  if (logsTimer) {
    clearInterval(logsTimer);
    logsTimer = null;
  }
}

async function recoverDns() {
  if (!invoke) return;
  try {
    const msg = await invoke("recover_dns");
    showToast(msg || "已恢复系统 DNS");
    await refreshStatus();
  } catch (err) {
    showError(String(err));
  }
}

function bindEvents() {
  $("btnToggle").addEventListener("click", toggleGateway);
  $("btnOpenConfig").addEventListener("click", openConfig);
  $("btnCloseConfig").addEventListener("click", () => $("configModal").classList.add("hidden"));
  $("btnCancelConfig").addEventListener("click", () => $("configModal").classList.add("hidden"));
  $("btnSaveConfig").addEventListener("click", saveConfig);
  $("btnOpenLogs").addEventListener("click", openLogs);
  $("btnCloseLogs").addEventListener("click", closeLogs);
  $("btnClearLogs").addEventListener("click", async () => {
    await invoke("clear_logs");
    refreshLogs();
  });
  $("btnCopyLogs").addEventListener("click", () => copyText($("logsView").textContent, "运行日志"));
  $("btnCopyProxy").addEventListener("click", () => {
    const port = currentStatus?.mihomoPort || 7897;
    copyText(`http://127.0.0.1:${port}`, "本地代理地址");
  });
  $("btnCopyPac").addEventListener("click", () => {
    const port = currentStatus?.pacPort || 8080;
    copyText(`http://127.0.0.1:${port}/proxy.pac`, "PAC 地址");
  });
  $("btnRecoverDns").addEventListener("click", recoverDns);
  $("btnManualRecoverDns").addEventListener("click", recoverDns);
  $("btnDismissError").addEventListener("click", () => showError(null));
  $("btnToggleAdvanced").addEventListener("click", () => {
    const panel = $("advancedPanel");
    const hidden = panel.classList.toggle("hidden");
    $("btnToggleAdvanced").textContent = hidden ? "高级网络参数 ▸" : "高级网络参数 ▾";
  });
  $("cfgVirtualIp").addEventListener("input", updateSubnetWarning);
  $("cfgGatewayEtIp").addEventListener("input", updateSubnetWarning);
  document.querySelectorAll(".mode-card").forEach((card) => {
    card.addEventListener("click", () => updateModeSelection(card.dataset.mode));
  });
}

window.addEventListener("DOMContentLoaded", () => {
  bindEvents();
  refreshStatus();
  pollTimer = setInterval(refreshStatus, 2500);
});
