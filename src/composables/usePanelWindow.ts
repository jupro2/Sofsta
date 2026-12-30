import { ref } from "vue";
import { invoke, isTauri } from "@tauri-apps/api/core";
import { PhysicalPosition, PhysicalSize } from "@tauri-apps/api/dpi";
import { availableMonitors, cursorPosition, getCurrentWindow, monitorFromPoint, primaryMonitor } from "@tauri-apps/api/window";
import { defaultDock, dockBounds, dockFromDrop, findDockMonitor, type Dock, type PanelView } from "./panelGeometry";

const dockPreference = "sofsta-panel-dock";
const pinPreference = "sofsta-panel-pinned";

function loadDock(): Dock {
  try {
    const saved: Dock = JSON.parse(localStorage.getItem(dockPreference) ?? "null");
    if (!saved || !["left", "right"].includes(saved.edge) || !Number.isFinite(saved.offset)) return defaultDock;
    const monitor = saved.monitor;
    if (monitor !== null && (!monitor || !(typeof monitor.name === "string" || monitor.name === null) ||
      !Number.isFinite(monitor.x) || !Number.isFinite(monitor.y))) return defaultDock;
    return { ...saved, offset: Math.max(0, Math.min(1, saved.offset)) };
  } catch {
    return defaultDock;
  }
}

export function usePanelWindow(modeCount: () => number, badgeScale: () => number, hideInFullscreen: () => boolean) {
  const nativeWindow = isTauri() ? getCurrentWindow() : null;
  const view = ref<PanelView>("compact");
  const pinned = ref(false);
  const busy = ref(false);
  const dragging = ref(false);
  const badgeEnabled = ref(true);
  let shown = false;
  let visibilityWork = Promise.resolve();
  let dock = defaultDock;
  let lastBounds: ReturnType<typeof dockBounds> | undefined;
  let drag: {
    pointerId: number;
    offset: Promise<PhysicalPosition | null>;
    move: Promise<void> | null;
  } | null = null;

  async function place(target: PanelView, force = false) {
    if (!nativeWindow) return;
    const monitors = await availableMonitors();
    const monitor = findDockMonitor(monitors, dock.monitor) ?? await primaryMonitor() ?? monitors[0];
    if (!monitor) throw new Error("找不到可用的显示器");
    const bounds = dockBounds(monitor, dock, target, modeCount(), badgeScale());
    if (!force && lastBounds && bounds.x === lastBounds.x && bounds.y === lastBounds.y &&
      bounds.width === lastBounds.width && bounds.height === lastBounds.height) return;
    const position = new PhysicalPosition(bounds.x, bounds.y);
    const size = new PhysicalSize(bounds.width, bounds.height);
    try {
      await nativeWindow.setPosition(position);
      await nativeWindow.setSize(size);
      await nativeWindow.setPosition(position);
      lastBounds = bounds;
    } catch (error) {
      lastBounds = undefined;
      throw error;
    }
  }

  function updateVisibility() {
    if (!nativeWindow) return Promise.resolve();
    const window = nativeWindow;
    const work = visibilityWork.then(async () => {
      const visible = view.value !== "badge" || (badgeEnabled.value &&
        (!hideInFullscreen() || !await invoke<boolean>("fullscreen_on_panel_monitor")));
      if (visible === shown) return;
      if (visible) await window.show();
      else await window.hide();
      shown = visible;
    });
    visibilityWork = work.catch(() => {});
    return work;
  }

  async function initialize(showBadge: boolean) {
    if (!nativeWindow) return;
    busy.value = true;
    try {
      dock = loadDock();
      const saved = localStorage.getItem(pinPreference) ?? localStorage.getItem("autostart-panel-pinned");
      pinned.value = saved === "true";
      badgeEnabled.value = showBadge;
      const target = showBadge && pinned.value ? "compact" : "badge";
      await place(target);
      await nativeWindow.setAlwaysOnTop(true);
      view.value = target;
      await updateVisibility();
    } catch (error) {
      if (showBadge) {
        await place("compact", true).catch(() => {});
        view.value = "compact";
        await updateVisibility().catch(() => {});
      }
      throw error;
    } finally {
      busy.value = false;
    }
  }

  async function changeView(target: PanelView) {
    if (busy.value || dragging.value || view.value === target) return;
    busy.value = true;
    const previous = view.value;
    try {
      await place(target);
      if (nativeWindow && (target === "settings" || previous === "settings")) {
        await nativeWindow.setAlwaysOnTop(target !== "settings" || pinned.value);
      }
      view.value = target;
      await updateVisibility();
    } catch (error) {
      view.value = previous;
      await place(previous, true).catch(() => {});
      throw error;
    } finally {
      busy.value = false;
    }
  }

  function togglePin() {
    if (!nativeWindow || busy.value) return;
    const next = !pinned.value;
    localStorage.setItem(pinPreference, String(next));
    pinned.value = next;
  }

  async function refreshGeometry() {
    if (!nativeWindow || busy.value || dragging.value) return;
    busy.value = true;
    try {
      await place(view.value);
      await updateVisibility();
    } finally {
      busy.value = false;
    }
  }

  async function refreshBadgeVisibility() {
    if (!nativeWindow || busy.value || dragging.value || view.value !== "badge") return;
    await updateVisibility();
  }

  function startDrag(event: PointerEvent) {
    if (!nativeWindow || busy.value || drag || view.value !== "compact" || event.button !== 0 || !event.isPrimary) return;
    const handle = event.currentTarget as HTMLElement;
    handle.setPointerCapture(event.pointerId);
    drag = {
      pointerId: event.pointerId,
      offset: Promise.all([cursorPosition(), nativeWindow.outerPosition()]).then(([cursor, origin]) =>
        new PhysicalPosition(cursor.x - origin.x, cursor.y - origin.y)).catch(() => null),
      move: null,
    };
    dragging.value = true;
    event.preventDefault();
  }

  function moveDrag(event: PointerEvent) {
    if (!nativeWindow || !drag || event.pointerId !== drag.pointerId || drag.move) return;
    const current = drag;
    const window = nativeWindow;
    current.move = (async () => {
      const [cursor, offset] = await Promise.all([cursorPosition(), current.offset]);
      if (offset && drag === current) {
        await window.setPosition(new PhysicalPosition(cursor.x - offset.x, cursor.y - offset.y));
      }
    })().catch(() => {}).finally(() => { current.move = null; });
  }

  async function finishDrag(event: PointerEvent, cancelled = false) {
    if (!drag || drag.pointerId !== event.pointerId) return;
    const current = drag;
    drag = null;
    const previousDock = dock;
    try {
      await current.move;
      if (!cancelled) {
        const [cursor, offset] = await Promise.all([cursorPosition(), current.offset]);
        if (!offset) throw new Error("无法读取拖动起点");
        const monitor = await monitorFromPoint(cursor.x, cursor.y);
        if (monitor) dock = dockFromDrop(monitor, { x: cursor.x - offset.x, y: cursor.y - offset.y }, cursor.x, modeCount());
      }
      await place(view.value, true);
      if (dock !== previousDock) localStorage.setItem(dockPreference, JSON.stringify(dock));
    } catch (error) {
      dock = previousDock;
      await place(view.value, true).catch(() => {});
      throw error;
    } finally {
      dragging.value = false;
    }
  }

  return {
    desktop: nativeWindow !== null, view, pinned, busy, dragging, badgeEnabled, initialize, changeView,
    togglePin, refreshGeometry, refreshBadgeVisibility, startDrag, moveDrag, finishDrag,
    focus: () => shown ? nativeWindow?.setFocus() : undefined,
  };
}
