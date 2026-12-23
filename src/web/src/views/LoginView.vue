<script setup lang="ts">
import { Activity, KeyRound, LogIn } from "@lucide/vue";
import { nextTick, onMounted, ref } from "vue";

defineProps<{ busy: boolean; error: string | null }>();
const emit = defineEmits<{ submit: [token: string] }>();
const token = ref("");
const input = ref<HTMLInputElement | null>(null);

function submit() {
  const value = token.value.trim();
  if (value) emit("submit", value);
}

onMounted(() => void nextTick(() => input.value?.focus()));
</script>

<template>
  <main class="login-view">
    <section class="login-panel">
      <div class="login-panel__header">
        <span class="login-panel__mark"><Activity :size="21" :stroke-width="2.4" /></span>
        <div>
          <span class="section-kicker">Eyes on Me</span>
          <h1>Telemetry Console</h1>
          <p>输入服务端 Dashboard 访问令牌以继续。</p>
        </div>
      </div>

      <form @submit.prevent="submit">
        <label for="dashboard-token">访问令牌</label>
        <div class="login-input">
          <KeyRound :size="16" />
          <input
            id="dashboard-token"
            ref="input"
            v-model="token"
            type="password"
            placeholder="Bearer token"
            autocomplete="current-password"
          />
        </div>
        <p v-if="error" class="inline-error">{{ error }}</p>
        <button class="primary-button login-submit" type="submit" :disabled="busy || !token.trim()">
          <LogIn :size="15" />
          <span>{{ busy ? "验证中..." : "进入控制台" }}</span>
        </button>
      </form>
    </section>
  </main>
</template>
