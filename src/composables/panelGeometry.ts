import type { Monitor } from "@tauri-apps/api/window";

export type PanelView = "badge" | "compact" | "settings";
export type Dock = {
  monitor: { name: string | null; x: number; y: number } | null;
  edge: "left" | "right";
  offset: number;
};

export const defaultDock: Dock = { monitor: null, edge: "right", offset: 1 };

export function monitorKey(monitor: Monitor): NonNullable<Dock["monitor"]> {
  const { name, position: { x, y } } = monitor;
  return { name, x, y };
}

export function findDockMonitor(monitors: Monitor[], key: Dock["monitor"]): Monitor | undefined {
  if (!key) return;
  const exact = monitors.find(({ name, position }) => name === key.name && position.x === key.x && position.y === key.y);
  if (exact || !key.name) return exact;
  const named = monitors.filter(({ name }) => name === key.name);
  if (named.length === 1) return named[0];
}

const sizes = {
  badge: { width: 152, height: 40 },
  compact: { width: 320, height: 162 },
  settings: { width: 660, height: 720 },
};

export function dockBounds(monitor: Monitor, dock: Dock, view: PanelView, modeCount: number, badgeScale = 1) {
  const { position, size } = monitor.workArea;
  const scale = monitor.scaleFactor;
  const marginX = Math.min(Math.round(8 * scale), Math.floor((size.width - 1) / 2));
  const marginY = Math.min(Math.round(8 * scale), Math.floor((size.height - 1) / 2));
  const viewScale = view === "badge" ? badgeScale : 1;
  const width = Math.min(Math.round(sizes[view].width * scale * viewScale), size.width - 2 * marginX);
  const rows = view === "compact" ? Math.max(1, Math.min(4, modeCount)) : 0;
  const height = Math.min(Math.round((sizes[view].height + rows * 36) * scale * viewScale), size.height - 2 * marginY);
  const travelX = size.width - 2 * marginX - width;
  const travelY = size.height - 2 * marginY - height;
  return {
    x: position.x + marginX + (dock.edge === "right" ? travelX : 0),
    y: position.y + marginY + Math.round(travelY * dock.offset),
    width,
    height,
  };
}

export function dockFromDrop(monitor: Monitor, position: { x: number; y: number }, cursorX: number, modeCount: number): Dock {
  const area = monitor.workArea;
  const edge = cursorX < area.position.x + area.size.width / 2 ? "left" : "right";
  const dock: Dock = { monitor: monitorKey(monitor), edge, offset: 0 };
  const top = dockBounds(monitor, dock, "compact", modeCount).y;
  const bottom = dockBounds(monitor, { ...dock, offset: 1 }, "compact", modeCount).y;
  dock.offset = bottom > top ? Math.max(0, Math.min(1, (position.y - top) / (bottom - top))) : 1;
  return dock;
}
