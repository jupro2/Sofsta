<script setup lang="ts">
import { useAppsStore } from "../stores/apps";
const store = useAppsStore();
</script>

<template>
  <div class="panel-actions">
    <button v-if="store.activeMode" type="button"
      @click="store.needsModeSwitch ? store.switchMode(store.activeModeId) : store.launchMode(store.activeModeId)"
      :disabled="store.operationBusy || !store.runtimeStatus || !!store.runtimeError || !store.enabledApps.length"
      class="glass-button glass-button--primary panel-switch"
      :aria-describedby="store.needsModeSwitch && store.enabledApps.length && !store.operationBusy ? 'switch-hint' : undefined"
      :title="store.needsModeSwitch ? '关闭当前模式清单中的软件，再启动所选模式。请先保存内容。' : `启动「${store.activeMode.name}」中已启用的软件`">
      <span v-if="store.loginBusy" class="truncate">正在运行登录模式…</span>
      <span v-else-if="store.operationBusy" class="truncate">正在{{ store.operationKind === 'switch' ? '切换' : '启动' }}「{{ store.operationTargetName }}」…</span>
      <span v-else class="truncate">{{ store.needsModeSwitch ? '切换到' : store.selectedModeIsCurrent ? '补充启动' : '启动' }}「{{ store.activeMode.name }}」</span>
      <svg class="h-3.5 w-3.5 shrink-0" fill="none" stroke="currentColor" viewBox="0 0 16 16" aria-hidden="true"><path stroke-linecap="round" stroke-linejoin="round" stroke-width="1.4" d="M3 8h9m-3.5-3.5L12 8l-3.5 3.5" /></svg>
    </button>
    <p v-if="store.activeMode && !store.enabledApps.length" class="panel-hint">此模式暂无启用的程序。</p>
    <p v-else-if="store.needsModeSwitch && !store.operationBusy" id="switch-hint" class="panel-hint">切换前请保存当前工作内容。</p>
  </div>
</template>
