import { getCurrentWindow } from "@tauri-apps/api/window";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

const appWindow = getCurrentWindow();
const STORAGE_KEY = "rofarm_state_v1";
const THEME_KEY = "rofarm_theme_v1";
const VAULT_META_KEY = "rofarm_vault_meta_v1";
const LAST_REFRESH_KEY = "rofarm_last_profile_refresh";
const LAUNCHER_PATH_KEY = "rofarm_custom_launcher_path";
const ROBLOX_VERSION_KEY = "rofarm_last_roblox_version";

// Custom title bar controls
document.getElementById("btn-min")?.addEventListener("click", () => appWindow.minimize());
document.getElementById("btn-max")?.addEventListener("click", () => appWindow.toggleMaximize());
document.getElementById("btn-close")?.addEventListener("click", () => appWindow.close());

async function syncMaximizedState() {
  const isMaximized = await appWindow.isMaximized();
  document.body.classList.toggle("maximized", isMaximized);
}
syncMaximizedState();
appWindow.onResized(() => syncMaximizedState());

// Toast helper
function showToast(message: string, type: "info" | "success" | "error" = "info") {
  const container = document.getElementById("toast-container");
  if (!container) return;
  const toast = document.createElement("div");
  toast.className = `toast ${type}`;
  toast.textContent = message;
  container.appendChild(toast);
  setTimeout(() => {
    toast.style.opacity = "0";
    toast.style.transition = "opacity 0.25s ease";
    setTimeout(() => toast.remove(), 250);
  }, 2600);
}

// Vault Lock / First-Time Setup
interface VaultMeta {
  mode: "default" | "password";
  salt: string;
  verifier: string;
  hint: string;
}

async function hashPassword(password: string, salt: string): Promise<string> {
  const enc = new TextEncoder();
  const data = enc.encode(`${salt}:${password}`);
  const buf = await crypto.subtle.digest("SHA-256", data);
  return Array.from(new Uint8Array(buf))
    .map((b) => b.toString(16).padStart(2, "0"))
    .join("");
}

function showLockView(viewId: "lock-setup-view" | "lock-create-view" | "lock-unlock-view") {
  ["lock-setup-view", "lock-create-view", "lock-unlock-view"].forEach((id) => {
    document.getElementById(id)?.classList.toggle("hidden", id !== viewId);
  });
}

function unlockApp() {
  document.getElementById("lock-overlay")?.classList.add("hidden");
  maybeRefreshSessionsInBackground();
}

function initVaultGate() {
  const raw = localStorage.getItem(VAULT_META_KEY);
  if (!raw) {
    showLockView("lock-setup-view");
    return;
  }

  const meta = JSON.parse(raw) as VaultMeta;
  if (meta.mode === "default") {
    unlockApp();
    return;
  }

  showLockView("lock-unlock-view");
  const hintBox = document.getElementById("lock-hint-box")!;
  hintBox.textContent = meta.hint ? `Hint: ${meta.hint}` : "No hint was set for this password.";
}

document.getElementById("btn-choose-default")?.addEventListener("click", () => {
  const meta: VaultMeta = { mode: "default", salt: "", verifier: "", hint: "" };
  localStorage.setItem(VAULT_META_KEY, JSON.stringify(meta));
  unlockApp();
  showToast("Default encryption enabled", "success");
});

document.getElementById("btn-choose-password")?.addEventListener("click", () => {
  showLockView("lock-create-view");
});

document.getElementById("btn-back-setup")?.addEventListener("click", () => {
  showLockView("lock-setup-view");
});

document.getElementById("btn-save-pw")?.addEventListener("click", async () => {
  const pw = (document.getElementById("input-new-pw") as HTMLInputElement).value;
  const confirm = (document.getElementById("input-confirm-pw") as HTMLInputElement).value;
  const hint = (document.getElementById("input-pw-hint") as HTMLInputElement).value.trim();
  const errEl = document.getElementById("error-lock-create")!;

  if (pw.length < 4) {
    errEl.textContent = "Password must be at least 4 characters.";
    return;
  }
  if (pw !== confirm) {
    errEl.textContent = "Passwords do not match.";
    return;
  }

  const salt = crypto.randomUUID();
  const verifier = await hashPassword(pw, salt);
  const meta: VaultMeta = { mode: "password", salt, verifier, hint };
  localStorage.setItem(VAULT_META_KEY, JSON.stringify(meta));

  errEl.textContent = "";
  unlockApp();
  showToast("Master password set", "success");
});

async function tryUnlockVault() {
  const raw = localStorage.getItem(VAULT_META_KEY);
  if (!raw) return;
  const meta = JSON.parse(raw) as VaultMeta;
  const pw = (document.getElementById("input-unlock-pw") as HTMLInputElement).value;
  const errEl = document.getElementById("error-lock-unlock")!;

  const hash = await hashPassword(pw, meta.salt);
  if (hash !== meta.verifier) {
    errEl.textContent = "Incorrect password. Try again.";
    return;
  }

  errEl.textContent = "";
  unlockApp();
}

document.getElementById("btn-unlock-vault")?.addEventListener("click", tryUnlockVault);
document.getElementById("input-unlock-pw")?.addEventListener("keydown", (e) => {
  if (e.key === "Enter") tryUnlockVault();
});
document.getElementById("btn-show-hint")?.addEventListener("click", () => {
  document.getElementById("lock-hint-box")?.classList.remove("hidden");
});

// Types & State
type PresenceStatus = "Offline" | "Joining" | "In-Game";
type GridSize = "2x2" | "3x3" | "4x4";

interface RobloxAccount {
  id: number;
  username: string;
  display_name: string;
  avatar_url: string;
}

interface GameInfo {
  universe_id: number;
  name: string;
  description: string;
  creator: string;
  banner_url: string;
}

interface RobloxVersionInfo {
  version: string;
  client_version_upload: string;
}

interface PublicServer {
  id: string;
  playing: number;
  max_players: number;
  ping: number;
  fps: number;
}

interface OptimizationReport {
  total_found: number;
  throttled: number;
  restored: number;
  trimmed_ram: number;
}

interface LoginCapturedPayload {
  account_key: string;
  username: string | null;
  password: string | null;
  cookie: string;
}

interface AccountState extends RobloxAccount {
  groupIds: string[];
  status: PresenceStatus;
  startedAt: number | null;
  ramMb: number;
}

interface GroupState {
  id: string;
  name: string;
  desc: string;
  placeTarget: string;
  bannerUrl: string;
  gridSize: GridSize;
  maxCapacity: number;
  autoRejoin: boolean;
}

interface ThemeConfig {
  preset: "clean" | "midnight" | "aurora" | "monarch" | "sunset";
  bgImage: string;
  accent: string;
  pattern: "none" | "dots" | "grid" | "glow";
  blur: number;
  dim: number;
  cardOpacity: number;
  lowFx: boolean;
}

const accounts = new Map<number, AccountState>();
let groups: GroupState[] = [
  {
    id: "farming",
    name: "Farming",
    desc: "This is account for farming in the Anime Pixel Legends",
    placeTarget: "PlaceId: 123456789",
    bannerUrl: "",
    gridSize: "3x3",
    maxCapacity: 9,
    autoRejoin: true,
  },
];

const settingsState: Record<string, boolean> = {
  muteAll: false,
  hideAll: false,
  autoGrid: false,
  optimize: false,
  antiAfkClick: false,
  antiAfkSpace: false,
  autoUpdateRoblox: false,
  minimizeToTray: false,
};

const numericSettings: Record<string, number> = {
  afkInterval: 60,
  queueDelay: 3,
  fpsCap: 1,
};

let activeTab = "manager";
let searchQuery = "";
let activeFilter: "all" | "unassigned" | "in-game" | "offline" = "all";
let editingGroupId: string | null = null;
let selectedGrid: GridSize = "2x2";
let selectedMax = 4;
let queueRunning = false;
let selectedAccountId: number | null = null;
let addAccountMode: "login" | "cookies" = "login";
let optimizeInterval: number | null = null;

let pendingMove: {
  acc: AccountState;
  fromGroupId: string;
  toGroup: GroupState;
} | null = null;

// Tabs
const tabButtons = document.querySelectorAll<HTMLButtonElement>(".tab-btn");
const tabPanels = document.querySelectorAll<HTMLElement>(".tab-panel");
tabButtons.forEach((btn) => {
  btn.addEventListener("click", () => {
    const target = btn.dataset.tab;
    if (!target) return;
    activeTab = target;
    tabButtons.forEach((b) => {
      const active = b === btn;
      b.classList.toggle("active", active);
      b.setAttribute("aria-selected", String(active));
    });
    tabPanels.forEach((panel) => {
      panel.classList.toggle("active", panel.id === `tab-${target}`);
    });
    saveState();
  });
});

// Optimization Loop (linked to src-tauri/src/optimizer.rs)
async function runOptimizationPass(enabled: boolean, notify = false) {
  try {
    const report = await invoke<OptimizationReport>("apply_resource_optimization", { enabled });
    if (notify) {
      showToast(
        enabled
          ? `Optimized ${report.throttled}/${report.total_found} unfocused client(s) • Trimmed RAM on ${report.trimmed_ram}`
          : `Restored normal priority on ${report.restored} client(s)`,
        "success"
      );
    }
  } catch (err) {
    if (notify) showToast(`Optimization failed: ${err}`, "error");
  }
}

function syncOptimizationLoop() {
  if (optimizeInterval !== null) {
    clearInterval(optimizeInterval);
    optimizeInterval = null;
  }

  if (settingsState.optimize) {
    optimizeInterval = window.setInterval(() => {
      runOptimizationPass(true, false);
    }, 10_000);
  }
}

// Toggles & Numeric Settings Auto-Save
document.querySelectorAll<HTMLButtonElement>(".switch[data-setting]").forEach((sw) => {
  sw.addEventListener("click", () => {
    const key = sw.dataset.setting!;
    const active = sw.classList.toggle("active");
    sw.setAttribute("aria-pressed", String(active));
    settingsState[key] = active;
    if (key === "optimize") {
      runOptimizationPass(active, true);
      syncOptimizationLoop();
    }
    if (key === "minimizeToTray") {
      invoke("set_minimize_to_tray", { enabled: active }).catch(() => {});
    }
    saveState();
  });
});

document.getElementById("input-afk-interval")?.addEventListener("input", (e) => {
  numericSettings.afkInterval = Number((e.target as HTMLInputElement).value) || 60;
  saveState();
});
document.getElementById("input-queue-delay")?.addEventListener("input", (e) => {
  numericSettings.queueDelay = Number((e.target as HTMLInputElement).value) || 3;
  saveState();
});
document.getElementById("input-fps-cap")?.addEventListener("input", (e) => {
  numericSettings.fpsCap = Number((e.target as HTMLInputElement).value) || 1;
  saveState();
});

// Custom Roblox Launcher & Auto-Updater
const launcherInput = document.getElementById("input-custom-launcher") as HTMLInputElement | null;
if (launcherInput) {
  launcherInput.value = localStorage.getItem(LAUNCHER_PATH_KEY) || "";
  launcherInput.addEventListener("change", () => {
    const val = launcherInput.value.trim();
    localStorage.setItem(LAUNCHER_PATH_KEY, val);
    showToast(val ? "Custom launcher saved" : "Reverted to default Roblox launcher", "success");
  });
}

document.getElementById("btn-clear-launcher")?.addEventListener("click", () => {
  localStorage.removeItem(LAUNCHER_PATH_KEY);
  if (launcherInput) launcherInput.value = "";
  showToast("Using default Roblox launcher", "info");
});

async function checkForRobloxUpdate(autoDownload: boolean) {
  const statusEl = document.getElementById("roblox-version-status");
  if (statusEl) statusEl.textContent = "Checking latest WindowsPlayer version...";

  try {
    const info = await invoke<RobloxVersionInfo>("check_latest_roblox_version");
    const lastSaved = localStorage.getItem(ROBLOX_VERSION_KEY);

    if (lastSaved === info.client_version_upload) {
      if (statusEl) statusEl.textContent = `Up to date (${info.version || info.client_version_upload}).`;
      return;
    }

    if (statusEl) {
      statusEl.textContent = `New version found: ${info.version} (${info.client_version_upload}).`;
    }

    if (autoDownload) {
      showToast(`Downloading latest Roblox (${info.version})...`, "info");
      await invoke("download_and_run_roblox_installer");
      localStorage.setItem(ROBLOX_VERSION_KEY, info.client_version_upload);
      if (statusEl) {
        statusEl.textContent = `Installer launched for ${info.version} (${info.client_version_upload}).`;
      }
      showToast("Roblox installer downloaded & launched", "success");
    }
  } catch (err) {
    if (statusEl) statusEl.textContent = `Update check failed: ${err}`;
    showToast(`Roblox update check failed: ${err}`, "error");
  }
}

document.getElementById("btn-check-roblox-update")?.addEventListener("click", () => {
  checkForRobloxUpdate(true);
});

// Modals
function openModal(id: string) {
  document.getElementById(id)?.classList.add("open");
}
function closeModal(id: string) {
  document.getElementById(id)?.classList.remove("open");
}
document.querySelectorAll<HTMLButtonElement>("[data-close-modal]").forEach((btn) => {
  btn.addEventListener("click", () => {
    if (btn.dataset.closeModal) closeModal(btn.dataset.closeModal);
  });
});
document.addEventListener("keydown", (e) => {
  if (e.key === "Escape") {
    document.querySelectorAll(".modal-backdrop.open").forEach((m) => m.classList.remove("open"));
    hideContextMenu();
    hideGameContextMenu();
  }
});

// Theme Engine
const defaultTheme: ThemeConfig = {
  preset: "clean",
  bgImage: "",
  accent: "#2563eb",
  pattern: "none",
  blur: 0,
  dim: 0,
  cardOpacity: 100,
  lowFx: false,
};

let themeConfig: ThemeConfig = { ...defaultTheme };

function loadTheme() {
  try {
    const raw = localStorage.getItem(THEME_KEY);
    if (raw) themeConfig = { ...defaultTheme, ...JSON.parse(raw) };
  } catch {
    themeConfig = { ...defaultTheme };
  }
}

function saveTheme() {
  try {
    localStorage.setItem(THEME_KEY, JSON.stringify(themeConfig));
  } catch {
    showToast("Image too large to save locally — try a smaller image or URL", "error");
  }
}

function applyCustomTheme() {
  const root = document.documentElement;
  const bgLayer = document.getElementById("bg-layer");
  const bgPattern = document.getElementById("bg-pattern");

  const isDarkPreset = themeConfig.preset !== "clean" || Boolean(themeConfig.bgImage && themeConfig.dim > 35);
  document.body.classList.toggle("dark", isDarkPreset);
  document.body.classList.toggle("low-fx", themeConfig.lowFx);

  root.style.setProperty("--accent", themeConfig.accent);
  root.style.setProperty("--bg-blur", `${themeConfig.blur}px`);
  root.style.setProperty("--bg-dim", String(themeConfig.dim / 100));
  root.style.setProperty("--card-alpha", String(themeConfig.cardOpacity / 100));

  if (bgLayer) {
    bgLayer.className = "bg-layer";
    if (themeConfig.bgImage) {
      bgLayer.style.backgroundImage = `url("${themeConfig.bgImage}")`;
    } else {
      bgLayer.style.backgroundImage = "";
      if (themeConfig.preset !== "clean") bgLayer.classList.add(`preset-${themeConfig.preset}`);
    }
  }

  if (bgPattern) {
    bgPattern.className = "bg-pattern";
    if (themeConfig.pattern !== "none") bgPattern.classList.add(`pattern-${themeConfig.pattern}`);
  }

  document.querySelectorAll<HTMLButtonElement>(".preset-card").forEach((c) => {
    c.classList.toggle("active", c.dataset.preset === themeConfig.preset);
  });
  document.querySelectorAll<HTMLButtonElement>(".accent-dot").forEach((d) => {
    d.classList.toggle("active", d.dataset.color === themeConfig.accent);
  });
  (document.getElementById("select-bg-pattern") as HTMLSelectElement).value = themeConfig.pattern;
  (document.getElementById("range-bg-blur") as HTMLInputElement).value = String(themeConfig.blur);
  (document.getElementById("val-bg-blur") as HTMLElement).textContent = `${themeConfig.blur}px`;
  (document.getElementById("range-bg-dim") as HTMLInputElement).value = String(themeConfig.dim);
  (document.getElementById("val-bg-dim") as HTMLElement).textContent = `${themeConfig.dim}%`;
  (document.getElementById("range-card-opacity") as HTMLInputElement).value = String(themeConfig.cardOpacity);
  (document.getElementById("val-card-opacity") as HTMLElement).textContent = `${themeConfig.cardOpacity}%`;
  const lowFxBtn = document.getElementById("toggle-low-fx");
  lowFxBtn?.classList.toggle("active", themeConfig.lowFx);
  lowFxBtn?.setAttribute("aria-pressed", String(themeConfig.lowFx));
}

document.querySelectorAll<HTMLButtonElement>(".preset-card").forEach((card) => {
  card.addEventListener("click", () => {
    const preset = card.dataset.preset as ThemeConfig["preset"];
    themeConfig.preset = preset;
    themeConfig.bgImage = "";
    if (preset === "clean") {
      themeConfig.cardOpacity = 100;
      themeConfig.dim = 0;
    } else if (preset === "aurora" || preset === "monarch" || preset === "sunset") {
      themeConfig.cardOpacity = 78;
      themeConfig.dim = 15;
    }
    saveTheme();
    applyCustomTheme();
  });
});

document.querySelectorAll<HTMLButtonElement>(".accent-dot").forEach((dot) => {
  dot.addEventListener("click", () => {
    if (!dot.dataset.color) return;
    themeConfig.accent = dot.dataset.color;
    saveTheme();
    applyCustomTheme();
  });
});

document.getElementById("select-bg-pattern")?.addEventListener("change", (e) => {
  themeConfig.pattern = (e.target as HTMLSelectElement).value as ThemeConfig["pattern"];
  saveTheme();
  applyCustomTheme();
});

document.getElementById("range-bg-blur")?.addEventListener("input", (e) => {
  themeConfig.blur = Number((e.target as HTMLInputElement).value);
  saveTheme();
  applyCustomTheme();
});

document.getElementById("range-bg-dim")?.addEventListener("input", (e) => {
  themeConfig.dim = Number((e.target as HTMLInputElement).value);
  saveTheme();
  applyCustomTheme();
});

document.getElementById("range-card-opacity")?.addEventListener("input", (e) => {
  themeConfig.cardOpacity = Number((e.target as HTMLInputElement).value);
  saveTheme();
  applyCustomTheme();
});

document.getElementById("toggle-low-fx")?.addEventListener("click", () => {
  themeConfig.lowFx = !themeConfig.lowFx;
  saveTheme();
  applyCustomTheme();
});

document.getElementById("input-bg-url")?.addEventListener("change", (e) => {
  const url = (e.target as HTMLInputElement).value.trim();
  if (!url) return;
  themeConfig.bgImage = url;
  themeConfig.cardOpacity = 78;
  themeConfig.dim = 25;
  saveTheme();
  applyCustomTheme();
  showToast("Custom background applied", "success");
});

document.getElementById("input-bg-file")?.addEventListener("change", (e) => {
  const file = (e.target as HTMLInputElement).files?.[0];
  if (!file) return;
  const reader = new FileReader();
  reader.onload = () => {
    themeConfig.bgImage = String(reader.result || "");
    themeConfig.cardOpacity = 78;
    themeConfig.dim = 25;
    saveTheme();
    applyCustomTheme();
    showToast("Wallpaper uploaded", "success");
  };
  reader.readAsDataURL(file);
});

document.getElementById("btn-clear-bg")?.addEventListener("click", () => {
  themeConfig.bgImage = "";
  (document.getElementById("input-bg-url") as HTMLInputElement).value = "";
  saveTheme();
  applyCustomTheme();
  showToast("Background cleared", "info");
});

document.getElementById("btn-reset-theme")?.addEventListener("click", () => {
  themeConfig = { ...defaultTheme };
  saveTheme();
  applyCustomTheme();
  showToast("Theme reset to default", "info");
});

// State Persistence
function saveState() {
  try {
    const payload = {
      accounts: Array.from(accounts.values()).map((a) => ({
        ...a,
        status: "Offline",
        startedAt: null,
        ramMb: 0,
      })),
      groups,
      settings: settingsState,
      numericSettings,
      activeTab,
    };
    localStorage.setItem(STORAGE_KEY, JSON.stringify(payload));
  } catch {
    // ignore storage errors
  }
}

function loadState(): boolean {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    if (!raw) return false;
    const data = JSON.parse(raw);

    if (Array.isArray(data.groups)) groups = data.groups;

    if (Array.isArray(data.accounts)) {
      data.accounts.forEach((a: AccountState) => {
        accounts.set(a.id, {
          ...a,
          groupIds: Array.isArray(a.groupIds) ? a.groupIds : [],
          status: "Offline",
          startedAt: null,
          ramMb: 0,
        });
      });
    }

    if (data.settings && typeof data.settings === "object") {
      Object.assign(settingsState, data.settings);
      document.querySelectorAll<HTMLButtonElement>(".switch[data-setting]").forEach((sw) => {
        const key = sw.dataset.setting!;
        const active = Boolean(settingsState[key]);
        sw.classList.toggle("active", active);
        sw.setAttribute("aria-pressed", String(active));
      });
    }

    if (data.numericSettings && typeof data.numericSettings === "object") {
      Object.assign(numericSettings, data.numericSettings);
      const afkEl = document.getElementById("input-afk-interval") as HTMLInputElement | null;
      const delayEl = document.getElementById("input-queue-delay") as HTMLInputElement | null;
      const fpsEl = document.getElementById("input-fps-cap") as HTMLInputElement | null;
      if (afkEl) afkEl.value = String(numericSettings.afkInterval);
      if (delayEl) delayEl.value = String(numericSettings.queueDelay);
      if (fpsEl) fpsEl.value = String(numericSettings.fpsCap);
    }

    if (typeof data.activeTab === "string") {
      activeTab = data.activeTab;
      tabButtons.forEach((b) => {
        const active = b.dataset.tab === activeTab;
        b.classList.toggle("active", active);
        b.setAttribute("aria-selected", String(active));
      });
      tabPanels.forEach((panel) => {
        panel.classList.toggle("active", panel.id === `tab-${activeTab}`);
      });
    }

    return accounts.size > 0;
  } catch {
    return false;
  }
}

// Background Listeners
listen<string>("profile-refreshed", (event) => {
  console.log(`Session refreshed for ${event.payload}`);
});

listen<LoginCapturedPayload>("account-logged-in", async (event) => {
  const { username, password, cookie } = event.payload;
  if (!cookie) return;

  try {
    const item = await invoke<RobloxAccount>("login_with_cookie", { cookie });

    await invoke("save_account_credentials", {
      id: item.id,
      username: item.username,
      password: password || "",
      cookie,
    });

    if (!accounts.has(item.id)) {
      accounts.set(item.id, {
        ...item,
        groupIds: [],
        status: "Offline",
        startedAt: null,
        ramMb: 0,
      });
      saveState();
      renderAllAccounts();
      renderGroups();
      showToast(`Added @${item.username} to Accounts`, "success");
    } else {
      showToast(`Updated session for @${item.username}`, "info");
    }
  } catch (err) {
    showToast(`Captured login for ${username ?? "account"} but failed to verify: ${err}`, "error");
  }
});

function maybeRefreshSessionsInBackground() {
  const last = Number(localStorage.getItem(LAST_REFRESH_KEY) || 0);
  const oneDayMs = 24 * 60 * 60 * 1000;
  if (Date.now() - last < oneDayMs) return;

  const keys = Array.from(accounts.values()).map((a) => `acc_${a.id}`);
  if (keys.length === 0) return;

  localStorage.setItem(LAST_REFRESH_KEY, String(Date.now()));
  setQueueStatus("Refreshing sessions in background...", false);

  invoke("refresh_account_profiles", { accountKeys: keys })
    .then(() => {
      setQueueStatus("Queue: Idle", false);
      showToast("All account sessions refreshed", "success");
    })
    .catch((err) => {
      console.error("Background refresh failed:", err);
      setQueueStatus("Queue: Idle", false);
    });
}

// Helpers
function extractPlaceId(raw: string): number | null {
  const trimmed = raw.trim();
  if (/^\d+$/.test(trimmed)) return Number(trimmed);
  const match = trimmed.match(/roblox\.com\/games\/(\d+)/i);
  return match ? Number(match[1]) : null;
}

function normalizePlaceKey(placeTarget: string): string {
  const trimmed = placeTarget.trim().toLowerCase();
  const match = trimmed.match(/(\d+)/);
  return match ? match[1] : trimmed;
}

function formatPlaceTarget(raw: string): string {
  const trimmed = raw.trim();
  if (!trimmed) return "No PlaceId set";
  if (/^\d+$/.test(trimmed)) return `PlaceId: ${trimmed}`;
  if (trimmed.includes("privateServerLinkCode")) return "Private Server Link";
  const match = trimmed.match(/roblox\.com\/games\/(\d+)/i);
  if (match) return `PlaceId: ${match[1]}`;
  return trimmed;
}

function buildUniqueGroupName(baseName: string, ignoreId: string | null): string {
  const clean = baseName.trim().slice(0, 24) || "New Group";
  let candidate = clean;
  let counter = 2;
  while (
    groups.some((g) => g.name.toLowerCase() === candidate.toLowerCase() && g.id !== ignoreId)
  ) {
    const suffix = ` #${counter}`;
    candidate = clean.slice(0, 24 - suffix.length) + suffix;
    counter++;
  }
  return candidate;
}

function buildGroupDescriptionTemplate(info: GameInfo | null, grid: GridSize): string {
  if (!info) return `${grid} organized group`;
  const rawDesc = info.description.replace(/\s+/g, " ").trim();
  if (rawDesc) {
    return rawDesc.length > 77 ? `${rawDesc.slice(0, 77)}...` : rawDesc;
  }
  return `${grid} group for ${info.name} by ${info.creator}`.slice(0, 80);
}

function formatUptime(startedAt: number | null): string {
  if (!startedAt) return "0m";
  const sec = Math.max(0, Math.floor((Date.now() - startedAt) / 1000));
  const h = Math.floor(sec / 3600);
  const m = Math.floor((sec % 3600) / 60);
  const s = sec % 60;
  if (h > 0) return `${h}h ${m}m`;
  if (m > 0) return `${m}m ${s}s`;
  return `${s}s`;
}

function setQueueStatus(text: string, running: boolean) {
  const el = document.getElementById("queue-status");
  if (!el) return;
  el.textContent = text;
  el.classList.toggle("running", running);
}

const peopleIconSvg = `
  <svg viewBox="0 0 24 24" fill="currentColor" aria-hidden="true">
    <path d="M16 11c1.66 0 2.99-1.34 2.99-3S17.66 5 16 5s-3 1.34-3 3 1.34 3 3 3zm-8 0c1.66 0 2.99-1.34 2.99-3S9.66 5 8 5 5 6.34 5 8s1.34 3 3 3zm0 2c-2.33 0-7 1.17-7 3.5V19h14v-2.5c0-2.33-4.67-3.5-7-3.5zm8 0c-.29 0-.62.02-.97.05 1.16.84 1.97 1.97 1.97 3.45V19h6v-2.5c0-2.33-4.67-3.5-7-3.5z"/>
  </svg>
`;

// Docked Individual Launcher
function selectAccountForLauncher(acc: AccountState) {
  selectedAccountId = acc.id;
  document.querySelectorAll(".account-card").forEach((c) => {
    c.classList.toggle("selected", Number((c as HTMLElement).dataset.id) === acc.id);
  });

  const nameEl = document.getElementById("drawer-acc-name");
  const userEl = document.getElementById("drawer-acc-user");
  if (nameEl) nameEl.textContent = acc.display_name;
  if (userEl) userEl.textContent = `@${acc.username}`;
}

document.getElementById("drawer-server-mode")?.addEventListener("change", (e) => {
  const mode = (e.target as HTMLSelectElement).value;
  document.getElementById("drawer-job-id")?.classList.toggle("hidden", mode !== "job");
});

document.getElementById("btn-drawer-join")?.addEventListener("click", async () => {
  if (!selectedAccountId) return showToast("Select an account first", "error");

  const placeRaw = (document.getElementById("drawer-place-id") as HTMLInputElement).value;
  const placeId = extractPlaceId(placeRaw);
  if (!placeId) return showToast("Enter a valid PlaceId", "error");

  const mode = (document.getElementById("drawer-server-mode") as HTMLSelectElement).value;
  let jobId: string | null = null;

  try {
    if (mode === "lowest") {
      const servers = await invoke<PublicServer[]>("get_public_servers", { placeId, sortOrder: "Asc", limit: 100 });
      const target = servers.find((s) => s.playing < s.max_players);
      jobId = target ? target.id : null;
    } else if (mode === "full") {
      const servers = await invoke<PublicServer[]>("get_public_servers", { placeId, sortOrder: "Desc", limit: 100 });
      const target = servers.find((s) => s.playing < s.max_players);
      jobId = target ? target.id : null;
    } else if (mode === "lowest-ping") {
      const servers = await invoke<PublicServer[]>("get_public_servers", { placeId, sortOrder: "Asc", limit: 100 });
      const target = servers
        .filter((s) => s.playing < s.max_players && s.ping > 0)
        .sort((a, b) => a.ping - b.ping)[0];
      jobId = target ? target.id : null;
    } else if (mode === "highest-fps") {
      const servers = await invoke<PublicServer[]>("get_public_servers", { placeId, sortOrder: "Desc", limit: 100 });
      const target = servers
        .filter((s) => s.playing < s.max_players)
        .sort((a, b) => b.fps - a.fps)[0];
      jobId = target ? target.id : null;
    } else if (mode === "random") {
      const servers = await invoke<PublicServer[]>("get_public_servers", { placeId, sortOrder: "Asc", limit: 100 });
      const open = servers.filter((s) => s.playing < s.max_players);
      jobId = open.length ? open[Math.floor(Math.random() * open.length)].id : null;
    } else if (mode === "job") {
      jobId = (document.getElementById("drawer-job-id") as HTMLInputElement).value.trim() || null;
    }

    const customLauncher = localStorage.getItem(LAUNCHER_PATH_KEY) || null;
    const msg = await invoke<string>("launch_account_to_server", {
      accountId: selectedAccountId,
      placeId,
      jobId,
      customLauncher,
    });
    showToast(msg, "success");
  } catch (err) {
    showToast(`Launch failed: ${err}`, "error");
  }
});

// Duplicate PlaceId confirmation modal
function finalizeAssign(acc: AccountState, targetGroup: GroupState, removeFromGroupId?: string) {
  if (removeFromGroupId) {
    acc.groupIds = acc.groupIds.filter((id) => id !== removeFromGroupId);
  }
  if (!acc.groupIds.includes(targetGroup.id)) {
    acc.groupIds.push(targetGroup.id);
  }
  saveState();
  renderGroups();
  renderAllAccounts();

  const updatedCard = document.querySelector<HTMLElement>(`.group-card[data-group-id="${targetGroup.id}"]`);
  if (updatedCard) {
    updatedCard.classList.remove("drop-success");
    void updatedCard.offsetWidth;
    updatedCard.classList.add("drop-success");

    const pop = document.createElement("span");
    pop.className = "drop-pop-badge";
    pop.textContent = removeFromGroupId ? "Moved" : "+1 Assigned";
    updatedCard.appendChild(pop);
    setTimeout(() => pop.remove(), 750);
  }

  showToast(
    removeFromGroupId
      ? `Moved @${acc.username} to ${targetGroup.name}`
      : `Assigned @${acc.username} to ${targetGroup.name}`,
    "success"
  );
}

document.getElementById("btn-dup-cancel")?.addEventListener("click", () => {
  pendingMove = null;
  closeModal("modal-dup-assign");
});

document.getElementById("btn-dup-move")?.addEventListener("click", () => {
  if (pendingMove) {
    finalizeAssign(pendingMove.acc, pendingMove.toGroup, pendingMove.fromGroupId);
    pendingMove = null;
  }
  closeModal("modal-dup-assign");
});

// Tooltip
const tooltip = document.getElementById("hover-tooltip")!;
function showTooltip(acc: AccountState, x: number, y: number) {
  const groupNames =
    acc.groupIds
      .map((id) => groups.find((g) => g.id === id)?.name)
      .filter(Boolean)
      .join(", ") || "Unassigned";
  const uptime = acc.status === "In-Game" ? formatUptime(acc.startedAt) : "—";
  tooltip.innerHTML = `
    <div class="tooltip-title">${acc.display_name} (@${acc.username})</div>
    <div class="tooltip-row"><span>Status</span><strong>${acc.status}</strong></div>
    <div class="tooltip-row"><span>Uptime</span><strong>${uptime}</strong></div>
    <div class="tooltip-row"><span>Groups</span><strong>${groupNames}</strong></div>
    <div class="tooltip-row"><span>RAM / ID</span><strong>${acc.ramMb} MB • ${acc.id}</strong></div>
    <div class="tooltip-hint">Click to select • Drag onto group • Right-click menu</div>
  `;
  tooltip.style.left = `${x}px`;
  tooltip.style.top = `${y}px`;
  tooltip.classList.add("visible");
}
function hideTooltip() {
  tooltip.classList.remove("visible");
}

// Right-Click Context Menu
const ctxMenu = document.getElementById("account-context-menu")!;
let ctxTargetAcc: AccountState | null = null;
function hideContextMenu() {
  ctxMenu.classList.remove("open");
  ctxTargetAcc = null;
}
window.addEventListener("click", hideContextMenu);

ctxMenu.addEventListener("click", async (e) => {
  const btn = (e.target as HTMLElement).closest<HTMLButtonElement>("button");
  if (!btn || !ctxTargetAcc) return;
  const acc = ctxTargetAcc;
  const action = btn.dataset.action;

  if (action === "select-launch") {
    selectAccountForLauncher(acc);
  } else if (action === "copy-id") {
    navigator.clipboard.writeText(String(acc.id));
    showToast(`Copied UserId ${acc.id}`, "success");
  } else if (action === "copy-user") {
    navigator.clipboard.writeText(`@${acc.username}`);
    showToast(`Copied @${acc.username}`, "success");
  } else if (action === "open-profile") {
    await invoke("open_account_profile_window", {
      accountKey: `acc_${acc.id}`,
      username: null,
      password: null,
    });
    showToast(`Opened profile for @${acc.username}`, "info");
  } else if (action === "unassign") {
    acc.groupIds = [];
    saveState();
    renderGroups();
    renderAllAccounts();
    showToast(`Unassigned @${acc.username} from all groups`, "info");
  } else if (action === "delete") {
    await invoke("delete_account_credentials", { id: acc.id }).catch(() => {});
    accounts.delete(acc.id);
    saveState();
    renderGroups();
    renderAllAccounts();
    showToast(`Removed @${acc.username}`, "info");
  }
  hideContextMenu();
});

// Real-time Pointer Events Drag Controller
function attachRealtimeDrag(card: HTMLElement, acc: AccountState) {
  let ghost: HTMLElement | null = null;
  let offsetX = 0;
  let offsetY = 0;
  let hoveredGroup: HTMLElement | null = null;
  let startRect: DOMRect | null = null;
  let moved = false;

  const onPointerMove = (e: PointerEvent) => {
    if (!ghost) return;
    moved = true;
    ghost.style.left = `${e.clientX - offsetX}px`;
    ghost.style.top = `${e.clientY - offsetY}px`;

    const hits = document.elementsFromPoint(e.clientX, e.clientY);
    const groupEl = hits.find((el) => el.classList.contains("group-card")) as HTMLElement | undefined;

    if (groupEl !== hoveredGroup) {
      hoveredGroup?.classList.remove("drag-over");
      hoveredGroup = groupEl ?? null;
      hoveredGroup?.classList.add("drag-over");
      ghost.classList.toggle("over-group", Boolean(hoveredGroup));
    }
  };

  const onPointerUp = () => {
    if (!ghost) return;
    window.removeEventListener("pointermove", onPointerMove);
    window.removeEventListener("pointerup", onPointerUp);

    const targetGroupCard = hoveredGroup;
    hoveredGroup?.classList.remove("drag-over");
    hoveredGroup = null;
    ghost.classList.add("snapping");

    if (!moved) {
      ghost.remove();
      card.classList.remove("is-drag-source");
      ghost = null;
      selectAccountForLauncher(acc);
      return;
    }

    if (targetGroupCard) {
      const groupId = targetGroupCard.dataset.groupId!;
      const group = groups.find((g) => g.id === groupId);

      if (group) {
        const memberCount = Array.from(accounts.values()).filter((a) => a.groupIds.includes(group.id)).length;

        if (acc.groupIds.includes(group.id)) {
          showToast(`@${acc.username} is already in ${group.name}`, "info");
        } else if (memberCount >= group.maxCapacity) {
          showToast(`${group.name} is full (${group.maxCapacity}/${group.maxCapacity})`, "error");
        } else {
          const targetKey = normalizePlaceKey(group.placeTarget);
          const conflictId = acc.groupIds.find((gid) => {
            const eg = groups.find((item) => item.id === gid);
            return eg && normalizePlaceKey(eg.placeTarget) === targetKey;
          });

          if (conflictId) {
            const conflictGroup = groups.find((item) => item.id === conflictId)!;
            const textEl = document.getElementById("dup-assign-text");
            if (textEl) {
              textEl.textContent = `@${acc.username} is already in "${conflictGroup.name}" (${conflictGroup.placeTarget}). Move it to "${group.name}" instead?`;
            }
            pendingMove = { acc, fromGroupId: conflictId, toGroup: group };
            openModal("modal-dup-assign");
          } else {
            const endRect = targetGroupCard.getBoundingClientRect();
            ghost.style.left = `${endRect.left + endRect.width / 2 - ghost.offsetWidth / 2}px`;
            ghost.style.top = `${endRect.top + endRect.height / 2 - ghost.offsetHeight / 2}px`;
            ghost.style.transform = "scale(0.18)";
            ghost.style.opacity = "0";
            finalizeAssign(acc, group);

            const g = ghost;
            setTimeout(() => {
              g.remove();
              card.classList.remove("is-drag-source");
            }, 280);
            ghost = null;
            return;
          }
        }
      }
    }

    if (startRect) {
      ghost.style.left = `${startRect.left}px`;
      ghost.style.top = `${startRect.top}px`;
      ghost.style.transform = "scale(1) rotate(0deg)";
      ghost.style.opacity = "0.9";
    }
    const g = ghost;
    setTimeout(() => {
      g.remove();
      card.classList.remove("is-drag-source");
    }, 280);
    ghost = null;
  };

  card.addEventListener("pointerdown", (e) => {
    if (e.button !== 0) return;
    hideTooltip();
    hideContextMenu();
    moved = false;

    startRect = card.getBoundingClientRect();
    offsetX = e.clientX - startRect.left;
    offsetY = e.clientY - startRect.top;

    ghost = card.cloneNode(true) as HTMLElement;
    ghost.classList.add("drag-ghost");
    ghost.style.left = `${startRect.left}px`;
    ghost.style.top = `${startRect.top}px`;
    ghost.style.width = `${startRect.width}px`;
    ghost.style.height = `${startRect.height}px`;
    ghost.style.transform = "scale(1.03) rotate(1.5deg)";
    document.body.appendChild(ghost);

    card.classList.add("is-drag-source");

    window.addEventListener("pointermove", onPointerMove);
    window.addEventListener("pointerup", onPointerUp);
  });
}

// Render Accounts
function updateAccountCount() {
  const el = document.getElementById("account-count");
  if (el) el.textContent = String(accounts.size);
}

function updatePresenceBadge(acc: AccountState) {
  const badge = document.querySelector<HTMLElement>(`.account-card[data-id="${acc.id}"] .presence-badge`);
  if (!badge) return;
  badge.className = `presence-badge ${acc.status === "In-Game" ? "in-game" : acc.status === "Joining" ? "joining" : ""}`;
  const label = acc.status === "In-Game" ? formatUptime(acc.startedAt) : acc.status;
  badge.innerHTML = `<span class="presence-dot"></span><span>${label}</span>`;
}

function renderAllAccounts() {
  const row = document.getElementById("accounts-row");
  const addBtn = document.getElementById("btn-add-account");
  if (!row || !addBtn) return;

  row.querySelectorAll(".account-card").forEach((el) => el.remove());
  const q = searchQuery.trim().toLowerCase();

  accounts.forEach((acc) => {
    if (activeFilter === "unassigned" && acc.groupIds.length > 0) return;
    if (activeFilter === "in-game" && acc.status !== "In-Game") return;
    if (activeFilter === "offline" && acc.status !== "Offline") return;
    if (
      q &&
      !acc.username.toLowerCase().includes(q) &&
      !acc.display_name.toLowerCase().includes(q) &&
      !String(acc.id).includes(q)
    ) {
      return;
    }

    const card = document.createElement("div");
    card.className = `account-card ${selectedAccountId === acc.id ? "selected" : ""}`;
    card.draggable = false;
    card.dataset.id = String(acc.id);
    card.innerHTML = `
      <div class="presence-badge">
        <span class="presence-dot"></span>
        <span>${acc.status}</span>
      </div>
      <img class="avatar-img" src="${acc.avatar_url}" alt="${acc.username}" />
      <div class="display-name">${acc.display_name}</div>
      <div class="username">@${acc.username}</div>
      <div class="user-id">${acc.id}</div>
    `;

    attachRealtimeDrag(card, acc);
    card.addEventListener("mousemove", (e) => showTooltip(acc, e.clientX, e.clientY));
    card.addEventListener("mouseleave", hideTooltip);
    card.addEventListener("contextmenu", (e) => {
      e.preventDefault();
      hideTooltip();
      ctxTargetAcc = acc;
      ctxMenu.style.left = `${e.clientX}px`;
      ctxMenu.style.top = `${e.clientY}px`;
      ctxMenu.classList.add("open");
    });

    row.insertBefore(card, addBtn);
    updatePresenceBadge(acc);
  });

  updateAccountCount();
}

document.getElementById("account-search")?.addEventListener("input", (e) => {
  searchQuery = (e.target as HTMLInputElement).value;
  renderAllAccounts();
});

document.querySelectorAll<HTMLButtonElement>(".filter-pill").forEach((pill) => {
  pill.addEventListener("click", () => {
    document.querySelectorAll(".filter-pill").forEach((p) => p.classList.remove("active"));
    pill.classList.add("active");
    activeFilter = (pill.dataset.filter as typeof activeFilter) || "all";
    renderAllAccounts();
  });
});

// Render Groups
function renderGroups() {
  const row = document.getElementById("groups-row");
  const addBtn = document.getElementById("btn-add-group");
  if (!row || !addBtn) return;

  row.querySelectorAll(".group-card").forEach((el) => el.remove());

  groups.forEach((g) => {
    const memberCount = Array.from(accounts.values()).filter((a) => a.groupIds.includes(g.id)).length;
    const thumbContent = g.bannerUrl
      ? `<img src="${g.bannerUrl}" alt="${g.name}" />`
      : `<span class="group-thumb-label">${g.name.toUpperCase()}</span>`;

    const card = document.createElement("div");
    card.className = "group-card";
    card.dataset.groupId = g.id;
    card.innerHTML = `
      <div class="group-thumb">${thumbContent}</div>
      <div class="group-info">
        <div class="group-top">
          <div class="group-title">${g.name}</div>
          <div class="group-top-right">
            <span class="group-capacity">${memberCount}/${g.maxCapacity} ${peopleIconSvg}</span>
            <button class="group-edit-btn" type="button" title="Edit group">⋯</button>
          </div>
        </div>
        <p class="group-desc">${g.desc}</p>
        <div class="group-actions">
          <button class="start-btn" type="button" ${queueRunning ? "disabled" : ""}>
            <span class="play-icon">▶</span>
            <span>Start</span>
          </button>
          <button class="rejoin-pill ${g.autoRejoin ? "active" : ""}" type="button" aria-pressed="${g.autoRejoin}">
            <span>↻ Auto Rejoin</span>
            <span class="toggle-dot"></span>
          </button>
        </div>
      </div>
    `;

    card.querySelector(".group-edit-btn")?.addEventListener("click", () => openEditGroupModal(g));

    card.querySelector(".rejoin-pill")?.addEventListener("click", () => {
      g.autoRejoin = !g.autoRejoin;
      saveState();
      renderGroups();
    });

    card.querySelector(".start-btn")?.addEventListener("click", async () => {
      if (queueRunning) return;
      const members = Array.from(accounts.values()).filter((a) => a.groupIds.includes(g.id));
      if (members.length === 0) {
        showToast(`Assign at least 1 account to "${g.name}" first`, "error");
        return;
      }
      await runLaunchQueue(g, members);
      setQueueStatus(`Aligned "${g.name}" into ${g.gridSize} grid`, false);
      showToast(`"${g.name}" launched & aligned (${g.gridSize})`, "success");
    });

    row.insertBefore(card, addBtn);
  });
}

async function runLaunchQueue(group: GroupState, members: AccountState[]) {
  queueRunning = true;
  renderGroups();
  const delaySec = numericSettings.queueDelay || 3;
  const placeId = extractPlaceId(group.placeTarget);
  const customLauncher = localStorage.getItem(LAUNCHER_PATH_KEY) || null;

  for (let i = 0; i < members.length; i++) {
    const acc = members[i];
    acc.status = "Joining";
    setQueueStatus(`Launching ${i + 1}/${members.length}: @${acc.username}`, true);
    updatePresenceBadge(acc);

    if (placeId) {
      await invoke("launch_account_to_server", {
        accountId: acc.id,
        placeId,
        jobId: null,
        customLauncher,
      }).catch((err) => showToast(`Failed to launch @${acc.username}: ${err}`, "error"));
    }

    await new Promise((r) => setTimeout(r, delaySec * 1000));
    acc.status = "In-Game";
    acc.startedAt = Date.now();
    acc.ramMb = 120 + Math.floor(Math.random() * 65);
    updatePresenceBadge(acc);
  }

  queueRunning = false;
  renderGroups();
}

// Add Account Modal (Bulk Login / Bulk Cookies)
document.querySelectorAll<HTMLButtonElement>("#add-account-tabs .mode-tab").forEach((tab) => {
  tab.addEventListener("click", () => {
    addAccountMode = (tab.dataset.mode as "login" | "cookies") || "login";

    document.querySelectorAll("#add-account-tabs .mode-tab").forEach((t) => {
      t.classList.toggle("active", t === tab);
    });

    document.getElementById("pane-add-login")?.classList.toggle("hidden", addAccountMode !== "login");
    document.getElementById("pane-add-cookies")?.classList.toggle("hidden", addAccountMode !== "cookies");

    const submitBtn = document.getElementById("btn-submit-account");
    if (submitBtn) {
      submitBtn.textContent = addAccountMode === "login" ? "Queue Login" : "Import Cookies";
    }
    (document.getElementById("error-account") as HTMLElement).textContent = "";
  });
});

document.getElementById("btn-add-account")?.addEventListener("click", () => {
  (document.getElementById("error-account") as HTMLElement).textContent = "";
  openModal("modal-account");
});

document.getElementById("btn-open-profile-login")?.addEventListener("click", async () => {
  const accountKey = `profile_${Date.now()}`;
  try {
    await invoke("open_account_profile_window", {
      accountKey,
      username: null,
      password: null,
    });
    showToast("Opened isolated Roblox login profile", "success");
    closeModal("modal-account");
  } catch (err) {
    showToast(`Failed to open profile: ${err}`, "error");
  }
});

document.getElementById("btn-submit-account")?.addEventListener("click", async () => {
  const errEl = document.getElementById("error-account") as HTMLElement;
  errEl.textContent = "";

  if (addAccountMode === "login") {
    const raw = (document.getElementById("input-bulk-login") as HTMLTextAreaElement).value;
    const lines = raw
      .split(/\r?\n/)
      .map((l) => l.trim())
      .filter(Boolean);

    if (lines.length === 0) {
      errEl.textContent = "Enter at least one username:password line.";
      return;
    }

    const pairs: { username: string; password: string }[] = [];
    for (let i = 0; i < lines.length; i++) {
      const idx = lines[i].indexOf(":");
      if (idx <= 0 || idx === lines[i].length - 1) {
        errEl.textContent = `Line ${i + 1} is invalid. Use format: username:password`;
        return;
      }
      pairs.push({
        username: lines[i].slice(0, idx).trim(),
        password: lines[i].slice(idx + 1).trim(),
      });
    }

    closeModal("modal-account");
    (document.getElementById("input-bulk-login") as HTMLTextAreaElement).value = "";

    for (let i = 0; i < pairs.length; i++) {
      const { username, password } = pairs[i];
      const tempId = Date.now() + i;
      const accountKey = `login_${username.replace(/[^a-zA-Z0-9_-]/g, "_")}`;

      setQueueStatus(`Login queue ${i + 1}/${pairs.length}: @${username}`, true);

      try {
        await invoke("save_account_credentials", {
          id: tempId,
          username,
          password,
          cookie: "",
        });

        await invoke("open_account_profile_window", {
          accountKey,
          username,
          password,
        });
        showToast(`Opened profile for ${username} (${i + 1}/${pairs.length})`, "info");
      } catch (err) {
        showToast(`Failed to queue ${username}: ${err}`, "error");
      }

      if (i < pairs.length - 1) {
        await new Promise((r) => setTimeout(r, 1500));
      }
    }

    setQueueStatus("Queue: Idle", false);
    return;
  }

  const raw = (document.getElementById("input-bulk-cookies") as HTMLTextAreaElement).value;
  const cookies = raw
    .split(/\r?\n/)
    .map((c) => c.trim())
    .filter(Boolean);

  if (cookies.length === 0) {
    errEl.textContent = "Paste at least one .ROBLOSECURITY cookie (one per line).";
    return;
  }

  let added = 0;
  let duplicates = 0;
  let failed = 0;

  for (let i = 0; i < cookies.length; i++) {
    const cookie = cookies[i];
    setQueueStatus(`Verifying cookie ${i + 1}/${cookies.length}...`, true);

    try {
      const item = await invoke<RobloxAccount>("login_with_cookie", { cookie });

      if (accounts.has(item.id)) {
        duplicates++;
        continue;
      }

      await invoke("save_account_credentials", {
        id: item.id,
        username: item.username,
        password: "",
        cookie,
      });

      accounts.set(item.id, {
        ...item,
        groupIds: [],
        status: "Offline",
        startedAt: null,
        ramMb: 0,
      });
      added++;
    } catch {
      failed++;
    }
  }

  saveState();
  renderAllAccounts();
  renderGroups();
  setQueueStatus("Queue: Idle", false);

  (document.getElementById("input-bulk-cookies") as HTMLTextAreaElement).value = "";
  closeModal("modal-account");
  showToast(
    `Imported ${added} account(s) • ${duplicates} duplicate • ${failed} failed`,
    added > 0 ? "success" : "error"
  );
});

// Create / Edit Group Modal
function syncGridPickerUI(grid: GridSize) {
  document.querySelectorAll<HTMLButtonElement>(".grid-option").forEach((b) => {
    const active = b.dataset.grid === grid;
    b.classList.toggle("active", active);
    if (active) {
      selectedGrid = grid;
      selectedMax = Number(b.dataset.max) || 4;
    }
  });
}

document.querySelectorAll<HTMLButtonElement>(".grid-option").forEach((btn) => {
  btn.addEventListener("click", () => {
    syncGridPickerUI((btn.dataset.grid as GridSize) || "2x2");
  });
});

document.getElementById("btn-add-group")?.addEventListener("click", () => {
  editingGroupId = null;
  (document.getElementById("modal-group-title") as HTMLElement).textContent = "Create New Group";
  (document.getElementById("btn-submit-group") as HTMLElement).textContent = "Create Group";
  document.getElementById("btn-delete-group")?.classList.add("hidden");
  (document.getElementById("input-group-name") as HTMLInputElement).value = "";
  (document.getElementById("input-group-target") as HTMLInputElement).value = "";
  (document.getElementById("input-group-desc") as HTMLInputElement).value = "";
  (document.getElementById("error-group") as HTMLElement).textContent = "";
  syncGridPickerUI("2x2");
  openModal("modal-group");
});

function openEditGroupModal(g: GroupState) {
  editingGroupId = g.id;
  (document.getElementById("modal-group-title") as HTMLElement).textContent = "Edit Group";
  (document.getElementById("btn-submit-group") as HTMLElement).textContent = "Save Changes";
  document.getElementById("btn-delete-group")?.classList.remove("hidden");
  (document.getElementById("input-group-name") as HTMLInputElement).value = g.name;
  (document.getElementById("input-group-target") as HTMLInputElement).value = g.placeTarget;
  (document.getElementById("input-group-desc") as HTMLInputElement).value = g.desc;
  (document.getElementById("error-group") as HTMLElement).textContent = "";
  syncGridPickerUI(g.gridSize);
  openModal("modal-group");
}

document.getElementById("btn-delete-group")?.addEventListener("click", () => {
  if (!editingGroupId) return;
  const targetId = editingGroupId;
  groups = groups.filter((g) => g.id !== targetId);
  accounts.forEach((a) => {
    a.groupIds = a.groupIds.filter((id) => id !== targetId);
  });
  saveState();
  renderGroups();
  renderAllAccounts();
  closeModal("modal-group");
  showToast("Group deleted (accounts kept unassigned)", "info");
});

document.getElementById("btn-submit-group")?.addEventListener("click", async () => {
  const nameInput = document.getElementById("input-group-name") as HTMLInputElement;
  const targetInput = document.getElementById("input-group-target") as HTMLInputElement;
  const descInput = document.getElementById("input-group-desc") as HTMLInputElement;
  const errEl = document.getElementById("error-group") as HTMLElement;

  let name = nameInput.value.trim();
  const rawTarget = targetInput.value.trim();
  const placeId = extractPlaceId(rawTarget);

  if (rawTarget && !placeId && !rawTarget.includes("privateServerLinkCode")) {
    errEl.textContent = "Enter a valid PlaceId, game URL, or private server link.";
    return;
  }

  let fetchedInfo: GameInfo | null = null;
  if (placeId) {
    setQueueStatus(`Fetching game info for PlaceId ${placeId}...`, true);
    try {
      fetchedInfo = await invoke<GameInfo>("get_game_thumbnail", { placeId });
    } catch {
      // fallback if API fails
    }
  }

  if (!name) {
    if (fetchedInfo?.name) {
      name = buildUniqueGroupName(fetchedInfo.name, editingGroupId);
    } else if (placeId) {
      name = buildUniqueGroupName(`Game ${placeId}`, editingGroupId);
    } else {
      errEl.textContent = "Enter a Group name or a valid PlaceId to auto-fill.";
      setQueueStatus("Queue: Idle", false);
      return;
    }
  }

  const dup = groups.find(
    (g) => g.name.toLowerCase() === name.toLowerCase() && g.id !== editingGroupId
  );
  if (dup) {
    errEl.textContent = `A group named "${dup.name}" already exists.`;
    setQueueStatus("Queue: Idle", false);
    return;
  }

  if (editingGroupId) {
    const memberCount = Array.from(accounts.values()).filter((a) =>
      a.groupIds.includes(editingGroupId!)
    ).length;
    if (memberCount > selectedMax) {
      errEl.textContent = `Cannot shrink to ${selectedGrid}: group already has ${memberCount} accounts.`;
      setQueueStatus("Queue: Idle", false);
      return;
    }
  }

  const desc = descInput.value.trim() || buildGroupDescriptionTemplate(fetchedInfo, selectedGrid);
  const bannerUrl = fetchedInfo?.banner_url || "";

  if (editingGroupId) {
    const existing = groups.find((g) => g.id === editingGroupId);
    if (existing) {
      existing.name = name;
      existing.placeTarget = formatPlaceTarget(rawTarget);
      existing.desc = desc;
      existing.gridSize = selectedGrid;
      existing.maxCapacity = selectedMax;
      if (bannerUrl) existing.bannerUrl = bannerUrl;
    }
    showToast(`Updated "${name}"`, "success");
  } else {
    groups.push({
      id: `group-${Date.now()}`,
      name,
      placeTarget: formatPlaceTarget(rawTarget),
      bannerUrl,
      desc,
      gridSize: selectedGrid,
      maxCapacity: selectedMax,
      autoRejoin: false,
    });
    showToast(`Created group "${name}"`, "success");
  }

  saveState();
  renderGroups();
  setQueueStatus("Queue: Idle", false);
  closeModal("modal-group");
});

// Live uptime ticker
setInterval(() => {
  accounts.forEach((acc) => {
    if (acc.status === "In-Game") updatePresenceBadge(acc);
  });
}, 1000);

async function fetchAndRender(ids: number[]) {
  try {
    const fetched = await invoke<RobloxAccount[]>("get_roblox_accounts", { userIds: ids });
    fetched.forEach((item) => {
      if (accounts.has(item.id)) return;
      accounts.set(item.id, {
        ...item,
        groupIds: accounts.size === 0 ? ["farming"] : [],
        status: "Offline",
        startedAt: null,
        ramMb: 0,
      });
    });
    saveState();
    renderAllAccounts();
    renderGroups();
  } catch (err) {
    console.error("Failed to fetch Roblox accounts:", err);
  }
}

interface CatalogGame {
  universe_id: number;
  place_id: number;
  name: string;
  creator: string;
  playing: number;
  thumbnail_url: string;
}

let selectedGame: CatalogGame | null = null;
let ctxTargetGame: CatalogGame | null = null;
const gameCtxMenu = document.getElementById("game-context-menu")!;
const gamesRow = document.getElementById("games-row");

gamesRow?.addEventListener(
  "wheel",
  (e: WheelEvent) => {
    // Only intercept when there is actually horizontal overflow to scroll
    if (gamesRow.scrollWidth <= gamesRow.clientWidth) return;

    // Redirect vertical wheel delta to horizontal scroll
    const delta = Math.abs(e.deltaY) > Math.abs(e.deltaX) ? e.deltaY : e.deltaX;
    if (delta !== 0) {
      e.preventDefault();
      e.stopPropagation();
      gamesRow.scrollLeft += delta;
    }
  },
  { passive: false }
);

function hideGameContextMenu() {
  gameCtxMenu.classList.remove("open");
  ctxTargetGame = null;
}
window.addEventListener("click", hideGameContextMenu);

gameCtxMenu.addEventListener("click", (e) => {
  const btn = (e.target as HTMLElement).closest<HTMLButtonElement>("button");
  if (!btn || !ctxTargetGame) return;
  if (btn.dataset.action === "copy-game-id") {
    navigator.clipboard.writeText(String(ctxTargetGame.place_id));
    showToast(`Copied PlaceId ${ctxTargetGame.place_id}`, "success");
  }
  hideGameContextMenu();
});

function selectCatalogGame(game: CatalogGame) {
  selectedGame = game;
  document.querySelectorAll(".game-card").forEach((c) => {
    c.classList.toggle("selected", Number((c as HTMLElement).dataset.placeId) === game.place_id);
  });

  const placeInput = document.getElementById("drawer-place-id") as HTMLInputElement | null;
  if (placeInput) placeInput.value = String(game.place_id);

  const preview = document.getElementById("selected-game-preview");
  const thumb = document.getElementById("selected-game-thumb") as HTMLImageElement | null;
  const name = document.getElementById("selected-game-name");
  const idEl = document.getElementById("selected-game-id");

  if (preview) preview.classList.remove("hidden");
  if (thumb) thumb.src = game.thumbnail_url;
  if (name) name.textContent = game.name;
  if (idEl) idEl.textContent = `PlaceId: ${game.place_id}`;
}

async function loadCatalogGames(query: string) {
  const row = document.getElementById("games-row");
  if (!row) return;
  row.innerHTML = `<span class="setting-desc">Loading catalog...</span>`;

  try {
    const games = await invoke<CatalogGame[]>("search_roblox_games", { query, limit: 20 });
    row.innerHTML = "";
    games.forEach((g) => {
      const card = document.createElement("div");
      card.className = `game-card ${selectedGame?.place_id === g.place_id ? "selected" : ""}`;
      card.dataset.placeId = String(g.place_id);
      card.innerHTML = `
        <img src="${g.thumbnail_url}" alt="${g.name}" loading="lazy" />
        <div class="game-card-body">
          <div class="marquee-viewport">
            <div class="marquee-track">
              <span class="game-card-title">${g.name}</span>
            </div>
          </div>
          <div class="game-card-meta">${g.playing.toLocaleString()} playing</div>
        </div>
      `;

      card.addEventListener("click", () => selectCatalogGame(g));
      card.addEventListener("contextmenu", (e) => {
        e.preventDefault();
        hideContextMenu();
        ctxTargetGame = g;
        gameCtxMenu.style.left = `${e.clientX}px`;
        gameCtxMenu.style.top = `${e.clientY}px`;
        gameCtxMenu.classList.add("open");
      });

      row.appendChild(card);

      const viewport = card.querySelector<HTMLElement>(".marquee-viewport");
      const track = card.querySelector<HTMLElement>(".marquee-track");
      if (viewport && track && track.scrollWidth > viewport.clientWidth) {
        track.innerHTML += `<span class="game-card-title" aria-hidden="true">${g.name}</span>`;
        viewport.classList.add("is-overflowing");
      }
    });
  } catch (err) {
    row.innerHTML = `<span class="inline-error">Failed to load games: ${err}</span>`;
  }
}

document.getElementById("btn-search-catalog")?.addEventListener("click", () => {
  const q = (document.getElementById("input-catalog-search") as HTMLInputElement).value;
  loadCatalogGames(q);
});
document.getElementById("input-catalog-search")?.addEventListener("keydown", (e) => {
  if (e.key === "Enter") {
    loadCatalogGames((e.target as HTMLInputElement).value);
  }
});

// Refresh live servers right inside the 30% launcher panel
document.getElementById("btn-drawer-load-servers")?.addEventListener("click", async () => {
  const list = document.getElementById("launcher-server-list");
  if (!list) return;
  const raw = (document.getElementById("drawer-place-id") as HTMLInputElement).value;
  const placeId = extractPlaceId(raw);
  if (!placeId) return showToast("Select a game or enter a PlaceId", "error");

  list.innerHTML = `<span class="setting-desc">Loading servers...</span>`;
  try {
    const servers = await invoke<PublicServer[]>("get_public_servers", {
      placeId,
      sortOrder: "Asc",
      limit: 15,
    });
    list.innerHTML = "";
    servers.forEach((s) => {
      const item = document.createElement("div");
      item.className = "launcher-server-item";
      item.innerHTML = `
        <span><strong>${s.playing}/${s.max_players}</strong> • ${s.ping}ms</span>
        <button class="btn-primary" type="button">Join</button>
      `;
      item.querySelector("button")?.addEventListener("click", async () => {
        if (!selectedAccountId) return showToast("Select an account first", "error");
        const customLauncher = localStorage.getItem(LAUNCHER_PATH_KEY) || null;
        try {
          const msg = await invoke<string>("launch_account_to_server", {
            accountId: selectedAccountId,
            placeId,
            jobId: s.id,
            customLauncher,
          });
          showToast(msg, "success");
        } catch (err) {
          showToast(`Join failed: ${err}`, "error");
        }
      });
      list.appendChild(item);
    });
  } catch (err) {
    list.innerHTML = `<span class="inline-error">Error: ${err}</span>`;
  }
});

// Boot
loadTheme();
applyCustomTheme();
const hadSaved = loadState();
invoke("set_minimize_to_tray", { enabled: settingsState.minimizeToTray }).catch(() => {});
renderGroups();
renderAllAccounts();
initVaultGate();
loadCatalogGames("simulator");
syncOptimizationLoop();
if (settingsState.autoUpdateRoblox) {
  checkForRobloxUpdate(true);
}
if (!hadSaved) {
  fetchAndRender([1, 156, 261, 119729064]);
}
// === Self-Contained Live Games Catalog Search ===
(() => {
  const getInvoke = () =>
    (window as any).__TAURI__?.core?.invoke as
      | (<T>(cmd: string, args?: Record<string, unknown>) => Promise<T>)
      | undefined;

  type CatalogGameItem = {
    universe_id: number;
    place_id: number;
    name: string;
    creator: string;
    playing: number;
    thumbnail_url: string;
  };

  const gamesRow = document.getElementById("games-row");
  const catalogInput = document.getElementById("input-catalog-search") as HTMLInputElement | null;
  const catalogBtn = document.getElementById("btn-search-catalog");

  if (!gamesRow || !catalogInput) return;

  let searchTimer: number | undefined;
  let requestSeq = 0;

  // Redirect vertical mouse wheel to horizontal scroll inside #games-row
  gamesRow.addEventListener(
    "wheel",
    (e: WheelEvent) => {
      if (gamesRow.scrollWidth <= gamesRow.clientWidth) return;
      const delta = Math.abs(e.deltaY) > Math.abs(e.deltaX) ? e.deltaY : e.deltaX;
      if (delta !== 0) {
        e.preventDefault();
        e.stopPropagation();
        gamesRow.scrollLeft += delta;
      }
    },
    { passive: false }
  );

  function renderSkeletons(count = 6) {
    gamesRow!.innerHTML = Array.from({ length: count })
      .map(
        () => `
        <div class="game-card skeleton" aria-hidden="true">
          <div class="skeleton-box skeleton-thumb"></div>
          <div class="game-card-body">
            <div class="skeleton-box skeleton-line"></div>
            <div class="skeleton-box skeleton-line short"></div>
          </div>
        </div>`
      )
      .join("");
  }

  function escapeHtml(text: string): string {
    const div = document.createElement("div");
    div.textContent = text;
    return div.innerHTML;
  }

  function renderGameCards(games: CatalogGameItem[]) {
    if (!games.length) {
      gamesRow!.innerHTML = `<div class="setting-desc" style="padding: 12px;">No games found.</div>`;
      return;
    }

    gamesRow!.innerHTML = games
      .map((g) => {
        const safeName = escapeHtml(g.name);
        const safeCreator = escapeHtml(g.creator || "Roblox");
        const safeThumb = escapeHtml(g.thumbnail_url || "");
        const players = Number(g.playing || 0).toLocaleString();
        return `
          <div class="game-card" data-place-id="${g.place_id}" data-game-name="${safeName}" data-game-thumb="${safeThumb}">
            <img src="${safeThumb}" alt="${safeName}" loading="lazy" />
            <div class="game-card-body">
              <div class="marquee-viewport">
                <div class="marquee-track">
                  <span class="game-card-title">${safeName}</span>
                  <span class="game-card-title" aria-hidden="true">${safeName}</span>
                </div>
              </div>
              <div class="game-card-meta">${players} playing • ${safeCreator}</div>
            </div>
          </div>`;
      })
      .join("");

    // Mark titles that actually overflow so only long names scroll
    gamesRow!.querySelectorAll<HTMLElement>(".marquee-viewport").forEach((vp) => {
      const first = vp.querySelector<HTMLElement>(".game-card-title");
      if (first && first.scrollWidth > vp.clientWidth) {
        vp.classList.add("is-overflowing");
      }
    });

    // Clicking a game card updates the right-side Individual Launcher
    gamesRow!.querySelectorAll<HTMLElement>(".game-card").forEach((card) => {
      card.addEventListener("click", () => {
        gamesRow!.querySelectorAll(".game-card.selected").forEach((el) => el.classList.remove("selected"));
        card.classList.add("selected");

        const placeId = card.dataset.placeId || "";
        const name = card.dataset.gameName || "Game";
        const thumb = card.dataset.gameThumb || "";

        const placeInput = document.getElementById("drawer-place-id") as HTMLInputElement | null;
        const preview = document.getElementById("selected-game-preview");
        const previewImg = document.getElementById("selected-game-thumb") as HTMLImageElement | null;
        const previewName = document.getElementById("selected-game-name");
        const previewId = document.getElementById("selected-game-id");

        if (placeInput) placeInput.value = placeId;
        if (preview) preview.classList.remove("hidden");
        if (previewImg && thumb) previewImg.src = thumb;
        if (previewName) previewName.textContent = name;
        if (previewId) previewId.textContent = `PlaceId: ${placeId}`;
      });
    });
  }

  async function runCatalogSearch(rawQuery: string) {
    const invoke = getInvoke();
    if (!invoke) return;

    const reqId = ++requestSeq;
    renderSkeletons(6);

    try {
      const games = await invoke<CatalogGameItem[]>("search_roblox_games", {
        query: rawQuery.trim(),
        limit: 20,
      });
      if (reqId !== requestSeq) return;
      renderGameCards(games);
    } catch {
      if (reqId !== requestSeq) return;
      gamesRow!.innerHTML = `<div class="setting-desc" style="padding: 12px;">Failed to load games.</div>`;
    }
  }

  catalogInput.addEventListener("input", () => {
    window.clearTimeout(searchTimer);
    renderSkeletons(6);
    searchTimer = window.setTimeout(() => {
      void runCatalogSearch(catalogInput.value);
    }, 300);
  });

  catalogInput.addEventListener("keydown", (e) => {
    if (e.key === "Enter") {
      window.clearTimeout(searchTimer);
      void runCatalogSearch(catalogInput.value);
    }
  });

  catalogBtn?.addEventListener("click", () => {
    window.clearTimeout(searchTimer);
    void runCatalogSearch(catalogInput.value);
  });

  // Load initial games on startup
  void runCatalogSearch("");
})();
