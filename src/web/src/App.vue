<script setup lang="ts">
import {
  Activity,
  Bot,
  Brain,
  FileImage,
  FileText,
  LogOut,
  MonitorDot,
  Moon,
  Radio,
  Settings,
  Sun,
  Wifi,
  WifiOff
} from "@lucide/vue";
import { onBeforeUnmount, onMounted, ref } from "vue";
import { RouterLink, RouterView } from "vue-router";
import { connectStream, fetchAuthSession, fetchDevices, loginDashboard, logoutDashboard } from "./api";
import type { AuthSession, DashboardSnapshot, StreamMessage } from "./types";
import LoginView from "./views/LoginView.vue";

const connection = ref<"connecting" | "live" | "closed">("connecting");
const deviceCount = ref(0);
const refreshToken = ref(0);
const nowMs = ref(Date.now());
const session = ref<AuthSession | null>(null);
const authBusy = ref(false);
const authError = ref<string | null>(null);
const theme = ref<"light" | "dark">(
  document.documentElement.dataset.theme === "dark" ? "dark" : "light"
);

let stream: EventSource | null = null;
let tickTimer: number | null = null;

function toggleTheme() {
  const next = theme.value === "dark" ? "light" : "dark";
  theme.value = next;
  document.documentElement.dataset.theme = next;
  try {
    localStorage.setItem("eom-theme", next);
  } catch {
    // ignore storage errors
  }
}

async function loadDeviceCount() {
  try {
    const response = await fetchDevices();
    deviceCount.value = response.devices.length;
  } catch {
    deviceCount.value = 0;
  }
}

async function startDashboard() {
  await loadDeviceCount();
  stream?.close();
  stream = connectStream(handleMessage);
  stream.onopen = () => {
    connection.value = "live";
  };
  stream.onerror = () => {
    connection.value = "closed";
  };
}

async function login(token: string) {
  authBusy.value = true;
  try {
    session.value = await loginDashboard(token);
    authError.value = null;
    await startDashboard();
  } catch {
    authError.value = "访问令牌不正确";
  } finally {
    authBusy.value = false;
  }
}

async function logout() {
  await logoutDashboard();
  stream?.close();
  stream = null;
  connection.value = "closed";
  deviceCount.value = 0;
  session.value = await fetchAuthSession();
}

function handleMessage(message: StreamMessage<DashboardSnapshot>) {
  if (message.type === "snapshot") {
    deviceCount.value = message.payload.devices.length;
    refreshToken.value += 1;
    connection.value = "live";
    return;
  }
  refreshToken.value += 1;
  connection.value = "live";
}

onMounted(async () => {
  try {
    session.value = await fetchAuthSession();
    if (session.value.authenticated) await startDashboard();
  } catch (err) {
    authError.value = err instanceof Error ? err.message : String(err);
    session.value = { authenticated: false, authRequired: true };
  }

  tickTimer = window.setInterval(() => {
    nowMs.value = Date.now();
  }, 1000);
});

onBeforeUnmount(() => {
  stream?.close();
  if (tickTimer !== null) {
    window.clearInterval(tickTimer);
  }
});
</script>

<template>
  <div v-if="session === null" class="auth-loading"><span class="spinner" /></div>
  <LoginView v-else-if="!session.authenticated" :busy="authBusy" :error="authError" @submit="login" />

  <div v-else class="app-shell">
    <aside class="app-sidebar">
      <div class="sidebar-top">
        <RouterLink class="brand" to="/" aria-label="Eyes on Me 活动概览">
          <span class="brand__mark"><Activity :size="17" :stroke-width="2.4" /></span>
          <span class="brand__text">
            <strong>Eyes on Me</strong>
            <small>Telemetry Console</small>
          </span>
        </RouterLink>

        <button
          class="theme-toggle mobile-only"
          type="button"
          :aria-label="theme === 'dark' ? '切换亮色主题' : '切换暗色主题'"
          @click="toggleTheme"
        >
          <Sun v-if="theme === 'dark'" :size="15" />
          <Moon v-else :size="15" />
        </button>
      </div>

      <nav class="app-nav" aria-label="主导航">
        <span class="nav-group-label">监控中心</span>
        <RouterLink to="/live"><Radio :size="16" /><span>实时监控墙</span></RouterLink>
        <RouterLink to="/"><MonitorDot :size="16" /><span>集群概览</span></RouterLink>
        <RouterLink to="/media"><FileImage :size="16" /><span>异常与诊断</span></RouterLink>

        <span class="nav-group-label">报告与策略</span>
        <RouterLink to="/reports"><FileText :size="16" /><span>集群与日报</span></RouterLink>
        <RouterLink to="/settings"><Settings :size="16" /><span>规则与备份</span></RouterLink>

        <span class="nav-group-label">个人工具</span>
        <RouterLink to="/memory"><Brain :size="16" /><span>语义记忆</span></RouterLink>
        <RouterLink to="/assistant"><Bot :size="16" /><span>回顾助手</span></RouterLink>
      </nav>

      <div class="sidebar-footer">
        <div class="app-status" :class="`is-${connection}`">
          <span class="status-dot" />
          <component :is="connection === 'live' ? Wifi : WifiOff" :size="13" />
          <span>{{ connection === "live" ? "实时同步" : connection === "connecting" ? "连接中" : "已断开" }}</span>
          <strong>{{ deviceCount }}</strong>
        </div>

        <div class="sidebar-actions">
          <button
            class="sidebar-action-btn"
            type="button"
            :title="theme === 'dark' ? '切换亮色主题' : '切换暗色主题'"
            :aria-label="theme === 'dark' ? '切换亮色主题' : '切换暗色主题'"
            @click="toggleTheme"
          >
            <Sun v-if="theme === 'dark'" :size="15" />
            <Moon v-else :size="15" />
            <span>{{ theme === "dark" ? "亮色" : "暗色" }}</span>
          </button>

          <button
            v-if="session.authRequired"
            class="sidebar-action-btn is-icon"
            type="button"
            aria-label="退出登录"
            title="退出登录"
            @click="logout"
          >
            <LogOut :size="15" />
          </button>
        </div>
      </div>
    </aside>

    <main class="workspace">
      <RouterView v-slot="{ Component }">
        <KeepAlive>
          <component
            :is="Component"
            :connection="connection"
            :now-ms="nowMs"
            :refresh-token="refreshToken"
          />
        </KeepAlive>
      </RouterView>
    </main>
  </div>
</template>
