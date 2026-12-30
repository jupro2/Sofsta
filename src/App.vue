<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useAppsStore } from "./stores/apps";
import { usePanelWindow } from "./composables/usePanelWindow";
import type { PanelView } from "./composables/panelGeometry";
import ModeTabs from "./components/ModeTabs.vue";
import ModeActions from "./components/ModeActions.vue";
import AddApp from "./components/AddApp.vue";
import AppList from "./components/AppList.vue";
import Settings from "./components/Settings.vue";
import OperationFeedback from "./components/OperationFeedback.vue";

const store = useAppsStore();
const badgeScale = computed(() => store.desktopPreferences.badge_size_percent / 100);
const panel = usePanelWindow(() => store.modes.length, () => badgeScale.value,
  () => store.desktopPreferences.hide_badge_in_fullscreen);
const { desktop, view, pinned, busy, dragging, badgeEnabled } = panel;
const windowError = ref("");
const detailsOpen = ref(false);
const menuOpen = ref(false);
const menuRoot = ref<HTMLElement | null>(null);
const menuButton = ref<HTMLButtonElement | null>(null);
const settingsButton = ref<HTMLButtonElement | null>(null);
const pointerInside = ref(false);
const keyboardActive = ref(false);
let runtimeTimer: ReturnType<typeof setInterval> | undefined;
let revealTimer: ReturnType<typeof setTimeout> | undefined;
let collapseTimer: ReturnType<typeof setTimeout> | undefined;
let ignoreHoverUntil = 0;
let ready = false;
let draining = false;
const unlisten: (() => void)[] = [];

type DesktopAction = { kind: "show_panel" | "toggle_badge" | "supplement" } |
  { kind: "mode"; mode_id: string };

const modeStatus = computed(() => {
  const entries = store.runtimeStatus?.modes.map((entry) => {
    const mode = store.modes.find(({ id }) => id === entry.id);
    return {
      name: mode?.name ?? entry.name,
      color: mode?.color,
      running: entry.process_count > 0,
    };
  }) ?? [];
  const running = entries.filter((entry) => entry.running);
  const current = running.length === 1 ? running[0] : entries.length === 1 ? entries[0] : undefined;
  let label = "尚未启动";
  if (store.loginBusy) label = "正在运行登录模式";
  else if (store.operationBusy) label = store.operationKind === "switch" ? "正在切换" : "正在启动";
  else if (store.runtimeError) label = "状态读取失败";
  else if (!store.runtimeStatus) label = "正在读取";
  else if (running.length > 1) label = `${running.length} 个模式运行中`;
  else if (running.length === 1) label = running[0].name;
  else if (entries.length === 1) label = `${entries[0].name} · 已停止`;
  else if (entries.length) label = "模式均已停止";
  let detail = "";
  if (!store.operationBusy && !store.runtimeError) {
    if (running.length === 1) detail = "运行中";
    else if (running.length > 1) detail = running.map(({ name }) => name).join("、");
  }
  return {
    label,
    detail,
    current: store.runtimeError ? undefined : current,
    running: !store.runtimeError && running.length > 0,
  };
});

const operationNeedsAttention = computed(() =>
  !!store.operationError || !!store.operationReport?.unclosed.length || !!store.operationReport?.failures.length);
const canAutoCollapse = computed(() => desktop && view.value === "compact" && !pinned.value &&
  !dragging.value && !pointerInside.value && !keyboardActive.value &&
  !detailsOpen.value && !menuOpen.value && !store.operationBusy && !operationNeedsAttention.value && !windowError.value);

async function changeView(target: PanelView, focus = false) {
  if (busy.value || dragging.value || target === view.value) return;
  clearTimeout(revealTimer);
  if (target === "badge") ignoreHoverUntil = Date.now() + 500;
  windowError.value = "";
  try {
    await panel.changeView(target);
    menuOpen.value = false;
    if (focus) {
      await nextTick();
      const focusId = target === "settings" ? "back-to-panel" : target === "badge" ? "mode-badge" : "panel-menu-toggle";
      document.getElementById(focusId)?.focus();
    }
    if (target === "compact") void store.loadRuntimeStatus();
  } catch (error) {
    windowError.value = `调整窗口失败：${String(error)}`;
  }
}

function pointerEnter(event: PointerEvent) {
  pointerInside.value = true;
  if (desktop && event.pointerType === "mouse" && view.value === "badge" && Date.now() >= ignoreHoverUntil) {
    revealTimer = setTimeout(() => { void changeView("compact"); }, 280);
  }
}

function pointerLeave() {
  pointerInside.value = false;
  clearTimeout(revealTimer);
}

function onWindowBlur() {
  keyboardActive.value = false;
  menuOpen.value = false;
}

async function toggleMenu() {
  menuOpen.value = !menuOpen.value;
  if (menuOpen.value) {
    await nextTick();
    settingsButton.value?.focus();
  }
}

function dismissMenu(focus = false) {
  menuOpen.value = false;
  if (focus) menuButton.value?.focus();
}

function onPanelPointerDown(event: PointerEvent) {
  if (desktop) void invoke("keep_desktop_open").catch(() => {});
  keyboardActive.value = false;
  if (event.target instanceof Node && !menuRoot.value?.contains(event.target)) dismissMenu();
}

function onMenuFocusOut(event: FocusEvent) {
  if (event.relatedTarget instanceof Node && !menuRoot.value?.contains(event.relatedTarget)) dismissMenu();
}

function togglePin() {
  try { panel.togglePin(); }
  catch (error) { windowError.value = `保存固定偏好失败：${String(error)}`; }
  dismissMenu(true);
}

watch([canAutoCollapse, () => store.desktopPreferences.collapse_delay_ms], ([shouldCollapse, delay]) => {
  clearTimeout(collapseTimer);
  if (!shouldCollapse) return;
  function collapseWhenReady() {
    if (!canAutoCollapse.value) return;
    if (busy.value) collapseTimer = setTimeout(collapseWhenReady, 75);
    else void changeView("badge");
  }
  collapseTimer = setTimeout(collapseWhenReady, delay);
});

function handleKey(event: KeyboardEvent) {
  if (event.key === "Tab") keyboardActive.value = true;
  if (event.key !== "Escape" || event.defaultPrevented || document.querySelector('[role="dialog"]')) return;
  if (menuOpen.value) {
    event.preventDefault();
    dismissMenu(true);
    return;
  }
  if (view.value === "settings") {
    event.preventDefault();
    void changeView("compact", true);
  } else if (desktop && view.value === "compact" && !store.operationBusy) {
    event.preventDefault();
    void changeView("badge", true);
  }
}

async function finishDrag(event: PointerEvent, cancelled = false) {
  try {
    await panel.finishDrag(event, cancelled);
  } catch (error) {
    windowError.value = `停靠窗口失败：${String(error)}`;
  }
}

async function closeWindow() {
  try {
    await invoke("exit_desktop");
  } catch (error) {
    windowError.value = `关闭窗口失败：${String(error)}`;
  }
}

function refreshWindowGeometry() {
  void panel.refreshGeometry().catch((error) => { windowError.value = `恢复窗口位置失败：${String(error)}`; });
}

function refreshBadgeVisibility() {
  void panel.refreshBadgeVisibility().catch((error) => {
    windowError.value = `更新角标失败：${String(error)}`;
  });
}

const supplementMode = computed(() => {
  const modeIds = store.runtimeStatus?.modes.map((mode) => mode.id) ?? [];
  const current = modeIds.includes(store.activeModeId) ? store.activeModeId :
    modeIds.length === 1 ? modeIds[0] : undefined;
  return store.modes.find((mode) => mode.id === current && mode.apps.some((app) => app.enabled));
});

const trayState = computed(() => ({
  badge: badgeEnabled.value,
  busy: store.operationBusy,
  canSupplement: !!supplementMode.value && !store.runtimeError,
}));

function refreshTray() {
  if (!desktop || !ready) return;
  void invoke("refresh_tray", trayState.value).catch((error) => {
    windowError.value = `更新托盘菜单失败：${String(error)}`;
  });
}

async function showPanel() {
  if (view.value === "badge") await changeView("compact", true);
  await panel.focus();
}

async function toggleBadge() {
  badgeEnabled.value = !badgeEnabled.value;
  if (view.value === "compact" && !store.operationBusy && !operationNeedsAttention.value) {
    await changeView("badge");
  }
  await panel.refreshBadgeVisibility();
}

async function handleDesktopAction(action: DesktopAction) {
  if (action.kind === "toggle_badge") {
    await toggleBadge();
    return;
  }
  await showPanel();
  if (action.kind === "show_panel" || store.operationBusy) return;
  await store.loadRuntimeStatus();
  if (!store.runtimeStatus || store.runtimeError) return;
  const mode = action.kind === "mode" ? store.modes.find((mode) => mode.id === action.mode_id) : supplementMode.value;
  if (!mode) return;
  store.setActiveMode(mode.id);
  if (!mode.apps.some((app) => app.enabled)) return;
  if (action.kind === "mode" && store.needsModeSwitch) {
    void store.switchMode(mode.id);
  } else {
    void store.launchMode(mode.id);
  }
}

async function drainDesktopActions() {
  if (!desktop || !ready || draining || busy.value || dragging.value) return;
  draining = true;
  try {
    for (;;) {
      const actions = await invoke<DesktopAction[]>("desktop_actions");
      if (!actions.length) break;
      for (const action of actions) await handleDesktopAction(action);
    }
  } catch (error) {
    windowError.value = `执行桌面操作失败：${String(error)}`;
  } finally {
    draining = false;
  }
}

watch(() => store.modes.length, () => {
  if (view.value === "compact") refreshWindowGeometry();
});
watch([trayState, () => store.modes.map(({ id, name }) => [id, name])], refreshTray);
watch([busy, dragging], () => { void drainDesktopActions(); });
watch(() => store.desktopPreferences.hide_badge_in_fullscreen, refreshBadgeVisibility);
watch([view, badgeEnabled, () => store.desktopPreferences.hide_badge_in_fullscreen], syncFullscreenWatch);
watch(badgeScale, refreshWindowGeometry);
watch(() => store.loginBusy, (busy) => { if (!busy) void store.loadRuntimeStatus(); });

function syncFullscreenWatch() {
  if (!ready || !desktop) return;
  const enabled = view.value === "badge" && badgeEnabled.value && store.desktopPreferences.hide_badge_in_fullscreen;
  void invoke("watch_desktop_fullscreen", { enabled }).catch((error) => {
    windowError.value = `监听全屏状态失败：${String(error)}`;
  });
}

onMounted(async () => {
  document.addEventListener("keydown", handleKey);
  window.addEventListener("blur", onWindowBlur);
  let showBadge = true;
  try {
    if (desktop) {
      unlisten.push(await listen("desktop-actions-available", () => { void drainDesktopActions(); }));
      unlisten.push(await listen<boolean>("desktop-login-busy", ({ payload }) => { store.loginBusy = payload; }));
      unlisten.push(await listen("desktop-fullscreen-changed", refreshBadgeVisibility));
      const session = await invoke<{ show_badge: boolean; shortcut_error: string | null; login_busy: boolean }>("desktop_session");
      showBadge = session.show_badge;
      store.shortcutError = session.shortcut_error ?? "";
      store.loginBusy = session.login_busy;
    }
    await store.loadConfig();
    await panel.initialize(showBadge);
  } catch (error) {
    windowError.value = `初始化窗口失败：${String(error)}`;
  }
  ready = true;
  syncFullscreenWatch();
  refreshTray();
  void drainDesktopActions();
  void store.loadRuntimeStatus().then(() => {
    const current = store.runtimeStatus?.modes.find((mode) => mode.process_count > 0) ?? store.runtimeStatus?.modes[0];
    if (current && store.modes.some((mode) => mode.id === current.id) && view.value !== "settings") store.setActiveMode(current.id);
  });
  runtimeTimer = setInterval(() => {
    void store.loadRuntimeStatus();
    refreshWindowGeometry();
  }, 3000);
});

onBeforeUnmount(() => {
  clearInterval(runtimeTimer);
  for (const stop of unlisten) stop();
  clearTimeout(revealTimer);
  clearTimeout(collapseTimer);
  window.removeEventListener("blur", onWindowBlur);
  document.removeEventListener("keydown", handleKey);
});
</script>

<template>
  <div class="app-shell" :class="`view-${view}`"
    @pointerenter="pointerEnter" @pointerleave="pointerLeave" @pointerdown="onPanelPointerDown">
    <button v-if="view === 'badge'" id="mode-badge" type="button" class="mode-badge"
      :style="{ '--mode-accent': modeStatus.current?.color, opacity: store.desktopPreferences.badge_opacity_percent / 100, fontSize: `${12 * badgeScale}px` }"
      :title="windowError || (operationNeedsAttention ? '打开面板查看操作结果' : modeStatus.label)"
      :aria-label="`展开 Sofsta，${windowError ? '窗口调整失败' : modeStatus.label}`" :aria-expanded="false"
      @click="changeView('compact', true)">
      <span class="status-dot" :class="{ 'mode-running': modeStatus.running, 'mode-attention': operationNeedsAttention || windowError }" aria-hidden="true"></span>
      <span class="mode-badge-label">{{ windowError ? '窗口调整失败' : modeStatus.label }}</span>
      <svg class="badge-chevron" viewBox="0 0 16 16" fill="none" aria-hidden="true"><path d="m6 4 4 4-4 4" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" /></svg>
    </button>
    <div v-else class="desktop-surface" :class="view === 'compact' ? 'widget-content' : 'app-content settings-content'">
      <template v-if="view === 'compact'">
        <header class="widget-header">
          <div class="current-mode-line" :class="{ 'drag-handle': desktop, 'is-dragging': dragging }"
            :style="{ '--mode-accent': modeStatus.current?.color }"
            :title="desktop ? '拖动到屏幕左右边缘' : undefined"
            @pointerdown="panel.startDrag" @pointermove="panel.moveDrag"
            @pointerup="finishDrag($event)" @pointercancel="finishDrag($event, true)" @lostpointercapture="finishDrag($event, true)">
            <span class="status-dot" :class="{ 'mode-running': modeStatus.running, 'mode-attention': operationNeedsAttention || store.runtimeError }" aria-hidden="true"></span>
            <div class="mode-status-copy" role="status">
              <h1 class="truncate" :title="modeStatus.label">{{ modeStatus.label }}</h1>
              <p v-if="modeStatus.detail" class="mode-status-detail truncate" :title="modeStatus.detail">{{ modeStatus.detail }}</p>
            </div>
          </div>
          <div ref="menuRoot" class="widget-tools" @focusout="onMenuFocusOut">
            <button id="panel-menu-toggle" ref="menuButton" type="button" class="icon-button widget-tool"
              :aria-expanded="menuOpen" aria-controls="panel-menu" aria-label="面板选项" title="面板选项"
              @click="toggleMenu">
              <svg class="h-4 w-4" viewBox="0 0 16 16" fill="currentColor" aria-hidden="true"><circle cx="3" cy="8" r="1.2" /><circle cx="8" cy="8" r="1.2" /><circle cx="13" cy="8" r="1.2" /></svg>
            </button>
            <div v-show="menuOpen" id="panel-menu" class="panel-menu" role="group" aria-label="面板选项">
              <button ref="settingsButton" type="button" :disabled="busy || dragging" @click="changeView('settings', true)">设置</button>
              <template v-if="desktop">
                <button type="button" :disabled="busy" @click="togglePin">{{ pinned ? '恢复自动收起' : '固定展开' }}</button>
                <button type="button" :disabled="busy || store.operationBusy" @click="changeView('badge', true)">收起面板</button>
                <button type="button" class="panel-menu-exit" :disabled="busy || store.operationBusy" @click="closeWindow">退出 Sofsta</button>
              </template>
            </div>
          </div>
        </header>
        <main class="widget-main" aria-label="Sofsta 模式切换面板">
          <ModeTabs :editable="false" />
          <ModeActions />
        </main>
      </template>
      <template v-else>
        <header class="settings-header">
          <div>
            <h1 class="dialog-title">Sofsta 设置</h1>
          </div>
          <button id="back-to-panel" type="button" class="glass-button glass-button--small" :disabled="busy" @click="changeView('compact', true)">
            <svg class="h-3.5 w-3.5" fill="none" stroke="currentColor" viewBox="0 0 24 24" aria-hidden="true"><path stroke-linecap="round" stroke-linejoin="round" stroke-width="1.8" d="m14 6-6 6 6 6" /></svg>
            返回小面板
          </button>
        </header>
        <main class="settings-main" aria-label="Sofsta 模式和应用配置">
          <ModeTabs />
          <div class="configuration-actions">
            <p class="min-w-0 truncate text-xs text-muted" :title="store.activeMode?.name">配置「{{ store.activeMode?.name || '所选模式' }}」</p>
            <AddApp />
          </div>
          <AppList />
          <Settings />
        </main>
      </template>
      <OperationFeedback v-model:details-open="detailsOpen" />
      <p v-if="windowError" role="alert" class="mt-3 break-words text-xs text-danger">{{ windowError }}</p>
    </div>
  </div>
</template>
