<script setup lang="ts">
import { onMounted, reactive, ref, watch } from "vue";
import { invoke, isTauri } from "@tauri-apps/api/core";
import { useAppsStore, type ConfigBackup } from "../stores/apps";

const store = useAppsStore();
const draft = reactive({ ...store.desktopPreferences });
const saving = ref(false);
const restoring = ref(false);
const error = ref("");
const notice = ref("");
const backups = ref<ConfigBackup[]>([]);
const backupId = ref("");
const exitDelay = ref(store.exitDelayMinutes);
const dateFormat = new Intl.DateTimeFormat("zh-CN", { dateStyle: "short", timeStyle: "medium" });

watch(() => store.desktopPreferences, (preferences) => Object.assign(draft, preferences));
watch(() => store.exitDelayMinutes, (minutes) => { exitDelay.value = minutes; });

async function loadBackups() {
  if (!isTauri()) return;
  backups.value = await invoke<ConfigBackup[]>("list_config_backups");
  if (!backups.value.some((backup) => backup.id === backupId.value)) {
    backupId.value = backups.value[0]?.id ?? "";
  }
}

async function save(operation: () => Promise<void>, success = "已保存") {
  if (saving.value || restoring.value) return;
  saving.value = true;
  error.value = "";
  notice.value = "";
  try {
    await operation();
    notice.value = success;
    await loadBackups();
  } catch (cause) {
    error.value = String(cause);
  } finally {
    saving.value = false;
  }
}

async function saveToggle(event: Event, operation: (enabled: boolean) => Promise<void>) {
  const input = event.target as HTMLInputElement;
  const next = input.checked;
  input.checked = !next;
  await save(() => operation(next));
}

function saveExitDelay() {
  if (Number.isInteger(exitDelay.value) && exitDelay.value >= 1 && exitDelay.value <= 60) {
    void save(() => store.setExitDelay(exitDelay.value));
  } else {
    error.value = "退出延迟应为 1–60 分钟";
  }
}

async function restore() {
  if (!backupId.value || saving.value || restoring.value || store.operationBusy) return;
  restoring.value = true;
  error.value = "";
  notice.value = "";
  try {
    const backup = backups.value.find(({ id }) => id === backupId.value);
    if (!backup) return;
    const confirmation = await invoke<string>("plugin:dialog|message", {
      message: `恢复 ${dateFormat.format(backup.timestamp_ms)} 的配置？当前有效配置会先保存为备份。`,
      title: "恢复 Sofsta 配置",
      kind: "warning",
      buttons: "YesNo",
    });
    if (confirmation !== "Yes") return;
    if (store.operationBusy) {
      error.value = "请等待当前运行操作完成后再恢复";
      return;
    }
    await store.restoreConfigBackup(backup.id);
    notice.value = "配置已恢复";
    await loadBackups();
  } catch (cause) {
    error.value = String(cause);
  } finally {
    restoring.value = false;
  }
}

onMounted(() => {
  void loadBackups().catch((cause) => { error.value = String(cause); });
});
</script>

<template>
  <section class="glass-panel content-panel" aria-labelledby="settings-title">
    <div class="panel-heading">
      <h2 id="settings-title" class="panel-title">Windows 登录</h2>
    </div>
    <fieldset :disabled="saving || restoring">
      <div class="preference-row">
        <div>
          <p id="resident-label" class="preference-title">登录后常驻 Sofsta</p>
          <p class="preference-description">登录后保留系统托盘和全局快捷键</p>
        </div>
        <label class="glass-switch">
          <input type="checkbox" :checked="store.desktopPreferences.stay_resident"
            @change="saveToggle($event, enabled => store.setDesktopPreferences({ ...store.desktopPreferences, stay_resident: enabled }))"
            aria-labelledby="resident-label" class="switch-input" />
          <span class="switch-track" aria-hidden="true"></span>
        </label>
      </div>
      <div class="preference-row">
        <div>
          <p id="badge-login-label" class="preference-title">登录时显示桌面角标</p>
          <p class="preference-description">Sofsta 随登录启动时显示角标或固定面板</p>
        </div>
        <label class="glass-switch">
          <input type="checkbox" :checked="store.desktopPreferences.show_badge_on_login"
            @change="saveToggle($event, enabled => store.setDesktopPreferences({ ...store.desktopPreferences, show_badge_on_login: enabled }))"
            aria-labelledby="badge-login-label" class="switch-input" />
          <span class="switch-track" aria-hidden="true"></span>
        </label>
      </div>
      <div class="preference-row">
        <div>
          <p id="autostart-label" class="preference-title">自动运行指定模式</p>
          <p class="preference-description">登录后依次运行已勾选的模式</p>
        </div>
        <label class="glass-switch">
          <input type="checkbox" :checked="store.autoStartEnabled" @change="saveToggle($event, store.setAutoStart)"
            aria-labelledby="autostart-label" class="switch-input" />
          <span class="switch-track" aria-hidden="true"></span>
        </label>
      </div>
      <div class="preference-row">
        <div class="min-w-0">
          <p id="mode-autostart-label" class="preference-title">当前模式参与登录自启</p>
          <p class="preference-description">运行「{{ store.activeMode?.name || '-' }}」中的已启用程序</p>
        </div>
        <label class="glass-switch">
          <input type="checkbox" :checked="store.activeMode?.auto_start || false" :disabled="!store.activeMode"
            @change="saveToggle($event, enabled => store.setModeAutoStart(store.activeModeId, enabled))"
            aria-labelledby="mode-autostart-label" class="switch-input" />
          <span class="switch-track" aria-hidden="true"></span>
        </label>
      </div>
      <div class="preference-row pb-0">
        <div>
          <label for="exit-delay" class="preference-title">登录启动后的退出延迟</label>
          <p class="preference-description">关闭常驻时，从启动流程结束开始计时</p>
        </div>
        <label class="flex shrink-0 items-center gap-2 text-xs text-muted">
          <input id="exit-delay" v-model.number="exitDelay" type="number" min="1" max="60" @change="saveExitDelay"
            class="glass-input w-16 px-2 py-1.5 text-center text-sm" />
          分钟
        </label>
      </div>
    </fieldset>
  </section>

  <section class="glass-panel content-panel" aria-labelledby="desktop-settings-title">
    <h2 id="desktop-settings-title" class="panel-title mb-2">桌面角标与快捷键</h2>
    <form @submit.prevent="save(() => store.setDesktopPreferences({ ...draft, shortcut: draft.shortcut.trim() }))">
      <fieldset :disabled="saving || restoring">
        <label class="preference-row">
          <span class="preference-title">角标所在屏幕全屏时隐藏</span>
          <span class="glass-switch">
            <input v-model="draft.hide_badge_in_fullscreen" type="checkbox" class="switch-input" />
            <span class="switch-track" aria-hidden="true"></span>
          </span>
        </label>
        <label class="preference-row">
          <span class="preference-title">角标大小</span>
          <span class="flex items-center gap-2 text-xs text-muted">
            <input v-model.number="draft.badge_size_percent" required type="number" min="75" max="150" class="glass-input w-20 px-2 py-1.5" />
            %
          </span>
        </label>
        <label class="preference-row">
          <span class="preference-title">角标不透明度</span>
          <span class="flex items-center gap-2 text-xs text-muted">
            <input v-model.number="draft.badge_opacity_percent" required type="number" min="30" max="100" class="glass-input w-20 px-2 py-1.5" />
            %
          </span>
        </label>
        <label class="preference-row">
          <span class="preference-title">自动收起延迟</span>
          <span class="flex items-center gap-2 text-xs text-muted">
            <input v-model.number="draft.collapse_delay_ms" required type="number" min="0" max="10000" class="glass-input w-20 px-2 py-1.5" />
            毫秒
          </span>
        </label>
        <label class="preference-row">
          <span>
            <span class="preference-title">打开面板的全局快捷键</span>
            <span class="preference-description block">留空可禁用，主键支持字母、数字和功能键</span>
          </span>
          <input v-model="draft.shortcut" type="text" maxlength="48" placeholder="Ctrl+Alt+S" spellcheck="false"
            class="glass-input w-32 px-2 py-1.5 text-sm" />
        </label>
        <p v-if="store.shortcutError" class="mt-2 text-xs text-danger" role="alert">{{ store.shortcutError }}</p>
        <button type="submit" class="glass-button glass-button--small mt-2">保存桌面偏好</button>
      </fieldset>
    </form>
  </section>

  <section class="glass-panel content-panel" aria-labelledby="backup-settings-title">
    <h2 id="backup-settings-title" class="panel-title mb-2">配置备份</h2>
    <p class="preference-description">每次修改前保存现有配置，保留最近 10 份。</p>
    <div class="mt-2 flex flex-wrap items-center gap-2">
      <select v-model="backupId" aria-label="选择配置备份"
        class="glass-input px-2 py-1.5" :disabled="!backups.length || saving || restoring">
        <option v-if="!backups.length" disabled value="">暂无可恢复的配置</option>
        <option v-for="backup in backups" :key="backup.id" :value="backup.id">{{ dateFormat.format(backup.timestamp_ms) }}</option>
      </select>
      <button type="button" class="glass-button glass-button--small" :disabled="saving || restoring"
        @click="save(loadBackups, '')">刷新</button>
      <button type="button" class="glass-button glass-button--small"
        :disabled="!backupId || saving || restoring || store.operationBusy" @click="restore">恢复所选备份</button>
    </div>
    <p v-if="error" class="mt-2 text-xs text-danger" role="alert">{{ error }}</p>
    <p v-else-if="notice" class="mt-2 text-xs text-muted" role="status">{{ notice }}</p>
  </section>
</template>
