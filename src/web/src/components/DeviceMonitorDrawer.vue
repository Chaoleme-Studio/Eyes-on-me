<script setup lang="ts">
import {
  AlertTriangle,
  BarChart3,
  ChevronLeft,
  ChevronRight,
  CirclePause,
  CirclePlay,
  Download,
  ExternalLink,
  Globe2,
  History,
  Laptop2,
  X
} from "@lucide/vue";
import { computed, onBeforeUnmount, onMounted, watch } from "vue";
import { RouterLink } from "vue-router";
import { activityHeadline, activityUrl, formatDuration, formatDurationLong } from "../lib/activity";
import type { FleetDeviceLive } from "../types";

const props = defineProps<{
  device: FleetDeviceLive | null;
  nowMs: number;
  hasPrev: boolean;
  hasNext: boolean;
  busy: boolean;
}>();

const emit = defineEmits<{
  close: [];
  prev: [];
  next: [];
  toggleRecording: [device: FleetDeviceLive];
}>();

function stateLabel(d: FleetDeviceLive) {
  if (!d.recording.desiredEnabled) return "已暂停";
  switch (d.onlineState) {
    case "online": return "活跃";
    case "idle": return "空闲";
    case "locked": return "锁屏";
    default: return "离线";
  }
}

function stateKey(d: FleetDeviceLive) {
  return !d.recording.desiredEnabled ? "paused" : d.onlineState;
}

function alertLabel(code: string) {
  if (code === "paused") return "采集已暂停";
  if (code === "pause_drift") return "暂停状态等待端侧确认";
  if (code === "missing_accessibility") return "缺少辅助功能权限";
  if (code === "missing_screen_recording") return "缺少屏幕录制权限";
  if (code === "offline") return "超过阈值未上报";
  if (code.startsWith("spool_backlog:")) return `离线队列积压 ${code.split(":")[1]} 条`;
  return code;
}

function relativeAgo(iso: string) {
  const sec = Math.max(0, Math.floor((props.nowMs - new Date(iso).getTime()) / 1000));
  if (sec < 60) return `${sec} 秒前`;
  if (sec < 3600) return `${Math.floor(sec / 60)} 分钟前`;
  if (sec < 86400) return `${Math.floor(sec / 3600)} 小时前`;
  return `${Math.floor(sec / 86400)} 天前`;
}

function fmtTime24(iso: string) {
  return new Date(iso).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", hour12: false });
}

const currentUrl = computed(() =>
  props.device?.currentActivity ? activityUrl(props.device.currentActivity) : null
);
const currentHeadline = computed(() =>
  props.device?.currentActivity ? activityHeadline(props.device.currentActivity) : props.device?.liveSummary ?? "—"
);

function localDate() {
  const now = new Date();
  return new Date(now.getTime() - now.getTimezoneOffset() * 60_000).toISOString().slice(0, 10);
}

function onKeydown(e: KeyboardEvent) {
  if (!props.device) return;
  if (e.key === "Escape") emit("close");
  if ((e.key === "ArrowLeft" || e.key === "k") && props.hasPrev) emit("prev");
  if ((e.key === "ArrowRight" || e.key === "j") && props.hasNext) emit("next");
}

watch(
  () => props.device,
  (val) => {
    document.body.classList.toggle("drawer-open", Boolean(val));
  },
  { immediate: true }
);

onMounted(() => window.addEventListener("keydown", onKeydown));
onBeforeUnmount(() => {
  window.removeEventListener("keydown", onKeydown);
  document.body.classList.remove("drawer-open");
});
</script>

<template>
  <div v-if="device" class="drawer-layer" role="dialog" aria-modal="true" :aria-label="`${device.deviceId} 实时监控详情`" @click.self="emit('close')">
    <aside class="app-drawer inspector-drawer">
      <header class="inspector-header">
        <div class="inspector-identity">
          <span class="device-avatar"><Laptop2 :size="19" /></span>
          <div>
            <div class="inspector-title-row">
              <h2>{{ device.deviceId }}</h2>
              <span class="state-badge" :class="`is-${stateKey(device)}`">{{ stateLabel(device) }}</span>
            </div>
            <small>{{ device.platform }} · {{ device.agentName }} · 最近上报 {{ relativeAgo(device.lastSeen) }}</small>
          </div>
        </div>
        <div class="inspector-nav">
          <button class="icon-button" type="button" :disabled="!hasPrev" title="上一台 (← / K)" aria-label="上一台" @click="emit('prev')">
            <ChevronLeft :size="16" />
          </button>
          <button class="icon-button" type="button" :disabled="!hasNext" title="下一台 (→ / J)" aria-label="下一台" @click="emit('next')">
            <ChevronRight :size="16" />
          </button>
          <button class="icon-button" type="button" title="关闭 (Esc)" aria-label="关闭" @click="emit('close')">
            <X :size="16" />
          </button>
        </div>
      </header>

      <div class="inspector-body">
        <section class="inspector-hero">
          <div class="inspector-hero__head">
            <span class="section-kicker">当前正在访问</span>
            <span v-if="device.onlineState === 'online' && device.recording.desiredEnabled" class="inline-chip tabular-nums">
              已停留 {{ formatDuration(device.currentDurationMs) }}
            </span>
          </div>
          <div class="inspector-hero__main">
            <span class="app-symbol">
              {{ (device.currentActivity?.app.name || device.deviceId).slice(0, 1).toUpperCase() }}
            </span>
            <div class="inspector-hero__text">
              <div class="inspector-hero__app">{{ device.currentActivity?.app.name || "无活跃应用" }}</div>
              <strong>{{ currentHeadline }}</strong>
              <a v-if="currentUrl" class="live-url" :href="currentUrl" target="_blank" rel="noreferrer">
                <Globe2 :size="12" />{{ currentUrl }}<ExternalLink :size="11" />
              </a>
            </div>
          </div>
          <p class="inspector-summary">{{ device.liveSummary }}</p>
        </section>

        <section v-if="device.healthAlerts.length" class="inspector-alerts">
          <div v-for="alert in device.healthAlerts" :key="alert" class="inspector-alert">
            <AlertTriangle :size="14" />
            <span>{{ alertLabel(alert) }}</span>
          </div>
        </section>

        <section class="inspector-kpis">
          <div>
            <small>今日活跃</small>
            <strong class="tabular-nums">{{ formatDurationLong(device.totalTrackedMs) }}</strong>
          </div>
          <div>
            <small>空闲 / 锁屏</small>
            <strong class="tabular-nums">{{ formatDurationLong(device.idleTrackedMs + device.lockedTrackedMs) }}</strong>
          </div>
          <div>
            <small>专注评分</small>
            <strong class="tabular-nums">{{ device.focusScore }} / 100</strong>
          </div>
          <div>
            <small>切换频次</small>
            <strong class="tabular-nums">{{ device.switchesPerHour }} 次/h</strong>
          </div>
        </section>

        <section v-if="device.topApps.length" class="inspector-section">
          <div class="inspector-section__head">
            <h3>今日 Top 应用</h3>
            <span>{{ device.topApps.length }} 项</span>
          </div>
          <div class="wall-app-bars">
            <div v-for="app in device.topApps" :key="app.name" class="wall-app-bar-row">
              <span class="wall-app-name">{{ app.name }}</span>
              <i class="wall-app-track"><span :style="{ width: `${Math.max(4, app.share * 100)}%` }" /></i>
              <strong class="tabular-nums">{{ formatDurationLong(app.totalTrackedMs) }}</strong>
              <small class="tabular-nums">{{ (app.share * 100).toFixed(0) }}%</small>
            </div>
          </div>
        </section>

        <section v-if="device.topTags.length" class="inspector-section">
          <div class="inspector-section__head">
            <h3>主要标签（项目 / 分类 / 域名）</h3>
          </div>
          <div class="wall-tags">
            <span v-for="tag in device.topTags" :key="`${tag.kind}-${tag.label}`" class="wall-tag">
              <i :style="{ backgroundColor: tag.color }" />
              <small>{{ tag.kind === 'project' ? '项目' : tag.kind === 'domain' ? '域名' : '分类' }}</small>
              <strong>{{ tag.label }}</strong>
            </span>
          </div>
        </section>

        <section v-if="device.latestScreenshot" class="inspector-section">
          <div class="inspector-section__head">
            <h3>最新截图预览</h3>
            <span>{{ fmtTime24(device.latestScreenshot.capturedAt) }} · OCR {{ device.latestScreenshot.ocrStatus }}</span>
          </div>
          <a class="inspector-shot" :href="device.latestScreenshot.contentUrl" target="_blank" rel="noreferrer">
            <img :src="device.latestScreenshot.thumbnailUrl" alt="最新截图缩略图" loading="lazy" />
          </a>
        </section>

        <section v-if="device.recentActivities.length" class="inspector-section">
          <div class="inspector-section__head">
            <h3>最近访问记录</h3>
            <span>{{ device.recentActivities.length }} 条</span>
          </div>
          <div class="inspector-history">
            <div v-for="ev in device.recentActivities" :key="ev.eventId" class="inspector-history__row">
              <time class="tabular-nums">{{ fmtTime24(ev.ts) }}</time>
              <span class="mini-dot" :class="`is-${ev.presence}`" />
              <div class="inspector-history__text">
                <strong>{{ ev.appName }} · {{ ev.title }}</strong>
                <small v-if="ev.domain">{{ ev.domain }}</small>
              </div>
              <span class="tabular-nums muted">{{ formatDuration(ev.durationMs) }}</span>
            </div>
          </div>
        </section>
      </div>

      <footer class="inspector-footer">
        <button
          class="text-button"
          :class="{ 'is-danger': device.recording.desiredEnabled }"
          type="button"
          :disabled="busy"
          @click="emit('toggleRecording', device)"
        >
          <component :is="device.recording.desiredEnabled ? CirclePause : CirclePlay" :size="14" />
          {{ device.recording.desiredEnabled ? "暂停采集" : "恢复采集" }}
        </button>
        <RouterLink class="text-button" :to="`/devices/${encodeURIComponent(device.deviceId)}`">
          <History :size="14" />完整时间线
        </RouterLink>
        <RouterLink class="primary-button" :to="`/devices/${encodeURIComponent(device.deviceId)}/analysis`">
          <BarChart3 :size="14" />设备分析
        </RouterLink>
        <a
          class="icon-button"
          :href="`/api/export/activities?format=csv&deviceId=${encodeURIComponent(device.deviceId)}&date=${localDate()}`"
          title="导出今日 CSV"
          aria-label="导出今日 CSV"
          download
        >
          <Download :size="15" />
        </a>
      </footer>
    </aside>
  </div>
</template>
