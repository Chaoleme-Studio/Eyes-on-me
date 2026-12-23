<script setup lang="ts">
import { computed } from "vue";
import { formatDurationLong, usageShare } from "../lib/activity";
import type { CategoryUsageBucket } from "../types";

const props = defineProps<{
  items: CategoryUsageBucket[];
  total: number;
}>();

const colors: Record<string, string> = {
  development: "#2563eb",
  browser: "#0ea5e9",
  communication: "#e11d48",
  productivity: "#d97706",
  office: "#d97706",
  creative: "#7c3aed",
  design: "#7c3aed",
  media: "#db2777",
  system: "#64748b",
  other: "#94a3b8"
};
const visibleItems = computed(() => props.items.filter((item) => item.totalTrackedMs > 0));

function categoryColor(item: CategoryUsageBucket): string {
  return item.color || colors[item.key] || colors.other;
}
</script>

<template>
  <div class="category-breakdown">
    <div class="category-breakdown__bar" aria-hidden="true">
      <span
        v-for="item in visibleItems"
        :key="item.key"
        :style="{
          width: `${usageShare(total, item.totalTrackedMs)}%`,
          backgroundColor: categoryColor(item)
        }"
      />
    </div>
    <div class="category-breakdown__list">
      <div v-for="item in visibleItems" :key="item.key" class="category-breakdown__row">
        <span class="category-breakdown__name">
          <i :style="{ backgroundColor: categoryColor(item) }" />
          {{ item.label }}
        </span>
        <span class="tabular-nums">{{ formatDurationLong(item.totalTrackedMs) }}</span>
        <strong class="tabular-nums">{{ usageShare(total, item.totalTrackedMs).toFixed(0) }}%</strong>
      </div>
    </div>
  </div>
</template>
