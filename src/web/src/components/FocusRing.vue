<script setup lang="ts">
import { computed } from "vue";
import { formatDurationLong } from "../lib/activity";
import type { FocusMetrics } from "../types";

const props = defineProps<{
  metrics: FocusMetrics;
}>();

const radius = 38;
const circumference = 2 * Math.PI * radius;
const dashOffset = computed(() => {
  const clamped = Math.max(0, Math.min(100, props.metrics.focusScore));
  return circumference * (1 - clamped / 100);
});
const scoreTone = computed(() => {
  if (props.metrics.focusScore >= 75) return "var(--accent)";
  if (props.metrics.focusScore >= 45) return "var(--amber)";
  return "var(--danger)";
});
</script>

<template>
  <div class="focus-panel">
    <div class="focus-ring">
      <svg viewBox="0 0 96 96" aria-hidden="true">
        <circle class="focus-ring__track" cx="48" cy="48" :r="radius" />
        <circle
          class="focus-ring__value"
          cx="48"
          cy="48"
          :r="radius"
          :stroke="scoreTone"
          :stroke-dasharray="circumference"
          :stroke-dashoffset="dashOffset"
        />
      </svg>
      <div class="focus-ring__label">
        <strong>{{ metrics.focusScore }}</strong>
        <span>专注分</span>
      </div>
    </div>

    <div class="focus-stats">
      <div>
        <small>最长专注</small>
        <strong>{{ formatDurationLong(metrics.longestFocusMs) }}</strong>
      </div>
      <div>
        <small>深度专注段</small>
        <strong>{{ metrics.deepFocusSessions }} 次</strong>
      </div>
      <div>
        <small>平均专注</small>
        <strong>{{ formatDurationLong(metrics.averageFocusMs) }}</strong>
      </div>
      <div>
        <small>每小时切换</small>
        <strong>{{ metrics.switchesPerHour }} 次</strong>
      </div>
    </div>

    <div v-if="metrics.topInterrupters.length" class="focus-interrupters">
      <small>主要短时打断源</small>
      <div class="interrupter-pills">
        <span v-for="item in metrics.topInterrupters" :key="item.appName">
          {{ item.appName }} · {{ item.count }} 次
        </span>
      </div>
    </div>
  </div>
</template>
