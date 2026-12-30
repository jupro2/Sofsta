import { defineStore } from "pinia";
import { ref, computed } from "vue";
import { invoke } from "@tauri-apps/api/core";

export interface AppEntry {
  id: string;
  name: string;
  path: string;
  args: string;
  working_dir?: string | null;
  enabled: boolean;
  delay_seconds: number;
}

export interface Mode {
  id: string;
  name: string;
  icon_emoji: string;
  color: string;
  auto_start: boolean;
  apps: AppEntry[];
}

export interface InstalledApp {
  name: string;
  path: string;
  args: string;
  working_dir: string | null;
}

export interface DiscoveryResult {
  apps: InstalledApp[];
  warnings: string[];
}

export interface AppConfig {
  modes: Mode[];
  exit_delay_minutes: number;
  auto_start_enabled: boolean;
  desktop: DesktopPreferences;
}

export interface DesktopPreferences {
  stay_resident: boolean;
  show_badge_on_login: boolean;
  hide_badge_in_fullscreen: boolean;
  badge_size_percent: number;
  badge_opacity_percent: number;
  collapse_delay_ms: number;
  shortcut: string;
}

export interface ConfigBackup {
  id: string;
  timestamp_ms: number;
}

export interface RuntimeStatus {
  modes: { id: string; name: string; process_count: number }[];
  managed_app_count: number;
  process_count: number;
}

export interface OperationReport {
  status: RuntimeStatus;
  started: number;
  closed: number;
  already_running: string[];
  failures: { name: string; message: string }[];
  unclosed: string[];
  warnings: string[];
}

export const useAppsStore = defineStore("apps", () => {
  const modes = ref<Mode[]>([]);
  const activeModeId = ref<string>("");
  const exitDelayMinutes = ref(5);
  const autoStartEnabled = ref(false);
  const desktopPreferences = ref<DesktopPreferences>({
    stay_resident: false, show_badge_on_login: false, hide_badge_in_fullscreen: true,
    badge_size_percent: 100, badge_opacity_percent: 100, collapse_delay_ms: 900, shortcut: "",
  });
  const shortcutError = ref("");
  const runtimeStatus = ref<RuntimeStatus | null>(null);
  const runtimeError = ref("");
  const manualOperationBusy = ref(false);
  const loginBusy = ref(false);
  const operationBusy = computed(() => manualOperationBusy.value || loginBusy.value);
  const operationKind = ref<"launch" | "switch" | "test">("launch");
  const operationTargetName = ref("");
  const operationReport = ref<OperationReport | null>(null);
  const operationError = ref("");
  const blockedSwitchModeId = ref("");
  let runtimeLoading: Promise<void> | null = null;
  let runtimeRevision = 0;

  const needsModeSwitch = computed(() => !!activeModeId.value &&
    !!runtimeStatus.value?.modes.some((mode) => mode.id !== activeModeId.value));

  const selectedModeIsCurrent = computed(() => runtimeStatus.value?.modes.length === 1 &&
    runtimeStatus.value.modes[0]?.id === activeModeId.value);

  function errorMessage(error: unknown) {
    return error instanceof Error ? error.message : String(error);
  }

  function loadRuntimeStatus(): Promise<void> {
    if (operationBusy.value) return Promise.resolve();
    if (runtimeLoading) return runtimeLoading;
    const revision = runtimeRevision;
    runtimeLoading = invoke<RuntimeStatus>("get_runtime_status").then((status) => {
      if (!status || !Array.isArray(status.modes)) throw new Error("无法读取模式运行状态");
      if (revision === runtimeRevision && !operationBusy.value) {
        runtimeStatus.value = status;
        runtimeError.value = "";
      }
    }).catch((error) => {
      if (revision === runtimeRevision && !operationBusy.value) runtimeError.value = errorMessage(error);
    }).finally(() => {
      runtimeLoading = null;
    });
    return runtimeLoading;
  }

  // 当前选中的模式
  const activeMode = computed(() =>
    modes.value.find((m) => m.id === activeModeId.value) || null
  );

  // 当前模式的程序列表
  const currentApps = computed(() => activeMode.value?.apps ?? []);

  // 当前模式已启用的程序
  const enabledApps = computed(() =>
    currentApps.value.filter((a) => a.enabled)
  );

  // ─────────────────── 加载配置 ───────────────────

  function applyConfig(config: AppConfig) {
    modes.value = config.modes;
    exitDelayMinutes.value = config.exit_delay_minutes;
    autoStartEnabled.value = config.auto_start_enabled;
    desktopPreferences.value = config.desktop;

    if (!modes.value.some((mode) => mode.id === activeModeId.value)) {
      activeModeId.value = modes.value[0]?.id || "";
    }
  }

  async function loadConfig() {
    try {
      applyConfig(await invoke<AppConfig>("get_config"));
    } catch (e) {
      console.error("Failed to load config:", e);
    }
  }

  // ─────────────────── 模式管理 ───────────────────

  function setActiveMode(id: string) {
    activeModeId.value = id;
  }

  async function addMode(name: string, emoji: string, color: string) {
    try {
      const mode = (await invoke("add_mode", {
        name,
        iconEmoji: emoji,
        color,
      })) as Mode;
      modes.value.push(mode);
      activeModeId.value = mode.id;
    } catch (e) {
      console.error("Failed to add mode:", e);
      throw e;
    }
  }

  async function updateMode(
    id: string,
    name: string,
    emoji: string,
    color: string
  ) {
    try {
      await invoke("update_mode", { id, name, iconEmoji: emoji, color });
      const mode = modes.value.find((m) => m.id === id);
      if (mode) {
        mode.name = name;
        mode.icon_emoji = emoji;
        mode.color = color;
      }
    } catch (e) {
      console.error("Failed to update mode:", e);
      throw e;
    }
  }

  async function removeMode(id: string) {
    try {
      await invoke("remove_mode", { id });
      modes.value = modes.value.filter((m) => m.id !== id);
      if (activeModeId.value === id) {
        activeModeId.value = modes.value[0]?.id || "";
      }
    } catch (e) {
      console.error("Failed to remove mode:", e);
      throw e;
    }
  }

  async function setModeAutoStart(modeId: string, enabled: boolean) {
    try {
      await invoke("set_mode_auto_start", { modeId, enabled });
      const mode = modes.value.find((m) => m.id === modeId);
      if (mode) mode.auto_start = enabled;
    } catch (e) {
      console.error("Failed to set mode auto start:", e);
      throw e;
    }
  }

  // ─────────────────── 程序管理 ───────────────────

  async function addApp(
    appPath: string,
    details?: InstalledApp,
    modeId = activeModeId.value
  ) {
    if (!modeId) throw new Error("请先选择一个模式");
    try {
      const app = (await invoke("add_app_to_mode", {
        modeId,
        path: appPath,
        name: details?.name ?? null,
        args: details?.args ?? null,
        workingDir: details?.working_dir ?? null,
      })) as AppEntry;
      const mode = modes.value.find((m) => m.id === modeId);
      if (mode) mode.apps.push(app);
    } catch (e) {
      console.error("Failed to add app:", e);
      throw e;
    }
  }

  async function removeApp(appId: string) {
    if (!activeModeId.value) return;
    try {
      await invoke("remove_app", { modeId: activeModeId.value, appId });
      const mode = modes.value.find((m) => m.id === activeModeId.value);
      if (mode) mode.apps = mode.apps.filter((a) => a.id !== appId);
    } catch (e) {
      console.error("Failed to remove app:", e);
    }
  }

  async function toggleApp(appId: string, enabled: boolean) {
    if (!activeModeId.value) return;
    try {
      await invoke("toggle_app", {
        modeId: activeModeId.value,
        appId,
        enabled,
      });
      const mode = modes.value.find((m) => m.id === activeModeId.value);
      const app = mode?.apps.find((a) => a.id === appId);
      if (app) app.enabled = enabled;
    } catch (e) {
      console.error("Failed to toggle app:", e);
    }
  }

  async function updateDelay(appId: string, seconds: number) {
    if (!activeModeId.value) return;
    try {
      await invoke("update_delay", {
        modeId: activeModeId.value,
        appId,
        seconds,
      });
      const mode = modes.value.find((m) => m.id === activeModeId.value);
      const app = mode?.apps.find((a) => a.id === appId);
      if (app) app.delay_seconds = seconds;
    } catch (e) {
      console.error("Failed to update delay:", e);
    }
  }

  // ─────────────────── 启动 ───────────────────

  async function runOperation(modeId: string, kind: "launch" | "switch" | "test", force = false, appId?: string) {
    if (operationBusy.value) return;
    manualOperationBusy.value = true;
    runtimeRevision += 1;
    operationKind.value = kind;
    operationTargetName.value = modes.value.find((mode) => mode.id === modeId)?.name ?? "所选模式";
    operationError.value = "";
    operationReport.value = null;
    blockedSwitchModeId.value = "";
    try {
      const command = kind === "switch" ? "switch_mode" : kind === "test" ? "launch_app_now" : "launch_mode";
      const args = kind === "switch" ? { modeId, force } : kind === "test" ? { modeId, appId } : { modeId };
      const report = await invoke<OperationReport>(command, args);
      operationReport.value = report;
      runtimeStatus.value = report.status;
      runtimeError.value = "";
      if (kind === "switch" && report.unclosed.length) blockedSwitchModeId.value = modeId;
    } catch (error) {
      operationError.value = errorMessage(error);
    } finally {
      manualOperationBusy.value = false;
      runtimeRevision += 1;
      // Refresh after failures too: some old apps may already have exited before an error.
      void loadRuntimeStatus();
    }
  }

  async function launchMode(modeId: string) {
    await runOperation(modeId, "launch");
  }

  async function switchMode(modeId: string, force = false) {
    await runOperation(modeId, "switch", force);
  }

  async function launchAppNow(app: AppEntry) {
    await runOperation(activeModeId.value, "test", false, app.id);
  }

  async function pickExecutable(): Promise<string | null> {
    try {
      return (await invoke("pick_executable")) as string | null;
    } catch (e) {
      console.error("Failed to pick executable:", e);
      throw e;
    }
  }

  // ─────────────────── 设置 ───────────────────

  async function setExitDelay(minutes: number) {
    await invoke("set_exit_delay", { minutes });
    exitDelayMinutes.value = minutes;
  }

  async function setAutoStart(enabled: boolean) {
    await invoke("set_auto_start", { enabled });
    autoStartEnabled.value = enabled;
  }

  async function setDesktopPreferences(preferences: DesktopPreferences) {
    await invoke("set_desktop_preferences", { preferences });
    desktopPreferences.value = preferences;
    shortcutError.value = "";
  }

  async function restoreConfigBackup(id: string) {
    applyConfig(await invoke<AppConfig>("restore_config_backup", { id }));
    shortcutError.value = "";
    operationReport.value = null;
    operationError.value = "";
    blockedSwitchModeId.value = "";
    void loadRuntimeStatus();
  }

  return {
    // state
    modes,
    activeModeId,
    exitDelayMinutes,
    autoStartEnabled,
    desktopPreferences,
    shortcutError,
    loginBusy,
    runtimeStatus,
    runtimeError,
    operationBusy,
    operationKind,
    operationTargetName,
    operationReport,
    operationError,
    blockedSwitchModeId,
    needsModeSwitch,
    selectedModeIsCurrent,
    // computed
    activeMode,
    currentApps,
    enabledApps,
    // config
    loadConfig,
    setExitDelay,
    setAutoStart,
    setDesktopPreferences,
    restoreConfigBackup,
    // mode
    setActiveMode,
    addMode,
    updateMode,
    removeMode,
    setModeAutoStart,
    // app
    addApp,
    removeApp,
    toggleApp,
    updateDelay,
    // launch
    launchMode,
    switchMode,
    loadRuntimeStatus,
    launchAppNow,
    pickExecutable,
  };
});
