export interface ActivityApp {
  id: string;
  name: string;
  title?: string | null;
  pid?: number | null;
}

export interface BrowserContext {
  family: string;
  name: string;
  pageTitle?: string | null;
  url?: string | null;
  domain?: string | null;
  source: string;
  confidence: number;
}

export type PresenceState = "active" | "idle" | "locked";

export interface ActivityEvent {
  eventId: string;
  ts: string;
  deviceId: string;
  agentName: string;
  platform: string;
  kind: string;
  app: ActivityApp;
  windowTitle?: string | null;
  browser?: BrowserContext | null;
  presence: PresenceState;
  source: string;
}

export interface DeviceStatus {
  ts: string;
  deviceId: string;
  agentName: string;
  platform: string;
  statusText: string;
  source: string;
}

export interface DashboardSnapshot {
  devices: ActivityEvent[];
  latestStatus: DeviceStatus | null;
  recentActivities: ActivityEvent[];
}

export interface DeviceOverview {
  device: ActivityEvent;
  latestStatus: DeviceStatus | null;
  recording: DeviceRecordingState;
}

export interface FleetLiveSummary {
  totalDevices: number;
  onlineCount: number;
  idleCount: number;
  lockedCount: number;
  pausedCount: number;
  offlineCount: number;
  anomalyCount: number;
  totalTrackedMs: number;
}

export interface FleetAppSlice {
  name: string;
  totalTrackedMs: number;
  share: number;
}

export interface FleetTagSlice {
  kind: "project" | "category" | "domain" | string;
  label: string;
  color: string;
  totalTrackedMs: number;
}

export interface FleetRecentActivity {
  eventId: string;
  ts: string;
  kind: string;
  appName: string;
  title: string;
  domain?: string | null;
  url?: string | null;
  presence: PresenceState;
  durationMs: number;
}

export interface FleetDeviceLive {
  deviceId: string;
  agentName: string;
  platform: string;
  lastSeen: string;
  onlineState: "online" | "idle" | "locked" | "offline" | string;
  totalTrackedMs: number;
  idleTrackedMs: number;
  lockedTrackedMs: number;
  focusScore: number;
  switchesPerHour: number;
  currentDurationMs: number;
  currentActivity?: ActivityEvent | null;
  liveSummary: string;
  topApps: FleetAppSlice[];
  topTags: FleetTagSlice[];
  recentActivities: FleetRecentActivity[];
  latestScreenshot?: ScreenshotRecord | null;
  recording: DeviceRecordingState;
  latestStatus?: DeviceStatus | null;
  diagnostics?: AgentDiagnostics | null;
  healthAlerts: string[];
}

export interface FleetLiveResponse {
  generatedAt: string;
  range: string;
  summary: FleetLiveSummary;
  devices: FleetDeviceLive[];
}

export interface FleetExecutiveSummary {
  totalDevices: number;
  activeDeviceCount: number;
  onlineCount: number;
  idleCount: number;
  lockedCount: number;
  pausedCount: number;
  offlineCount: number;
  totalFleetMs: number;
  totalIdleMs: number;
  totalLockedMs: number;
  weightedFocusScore: number;
  avgSwitchesPerHour: number;
}

export interface FleetDeviceSummaryRow {
  deviceId: string;
  agentName: string;
  platform: string;
  onlineState: string;
  recordingEnabled: boolean;
  totalTrackedMs: number;
  idleTrackedMs: number;
  lockedTrackedMs: number;
  focusScore: number;
  switchesPerHour: number;
  topApp?: string | null;
  topDomain?: string | null;
  lastSeen: string;
}

export interface FleetSharedBucket {
  label: string;
  deviceCount: number;
  totalTrackedMs: number;
  share: number;
}

export interface FleetAnomaly {
  severity: "critical" | "warning" | "info" | string;
  kind: string;
  deviceId: string;
  message: string;
}

export interface FleetReportResponse {
  label: string;
  windowStart: string;
  windowEnd: string;
  generatedAt: string;
  executiveSummary: FleetExecutiveSummary;
  deviceLeaderboard: FleetDeviceSummaryRow[];
  sharedTopApps: FleetSharedBucket[];
  sharedTopDomains: FleetSharedBucket[];
  sharedCategories: FleetSharedBucket[];
  anomalies: FleetAnomaly[];
  markdown: string;
}

export interface DevicesResponse {
  devices: DeviceOverview[];
}

export interface DeviceDetailResponse {
  device: ActivityEvent;
  latestStatus: DeviceStatus | null;
  recentActivities: ActivityEvent[];
  recording: DeviceRecordingState;
}

export interface DeviceRecordingState {
  deviceId: string;
  desiredEnabled: boolean;
  appliedEnabled?: boolean | null;
  revision: number;
  updatedAt: string;
  acknowledgedAt?: string | null;
}

export interface UsageBucket {
  key: string;
  label: string;
  sublabel?: string | null;
  totalTrackedMs: number;
  sessions: number;
  lastSeen: string;
}

export interface AppUsageBucket extends UsageBucket {
  windows: UsageBucket[];
}

export interface CategoryUsageBucket {
  key: string;
  label: string;
  totalTrackedMs: number;
  color?: string | null;
}

export interface HourlyUsageBucket {
  hour: number;
  totalTrackedMs: number;
  apps: UsageBucket[];
}

export interface DailyUsageBucket {
  date: string;
  totalTrackedMs: number;
  workTrackedMs: number;
  browserTrackedMs: number;
}

export interface PageUsageBucket {
  key: string;
  label: string;
  url?: string | null;
  totalTrackedMs: number;
  sessions: number;
  lastSeen: string;
}

export interface DomainUsageBucket {
  key: string;
  label: string;
  totalTrackedMs: number;
  sessions: number;
  lastSeen: string;
  pages: PageUsageBucket[];
}

export interface BrowserUsageBucket {
  key: string;
  label: string;
  family: string;
  totalTrackedMs: number;
  sessions: number;
  lastSeen: string;
  domains: DomainUsageBucket[];
}

export type AnalysisRange = "3h" | "6h" | "today" | "1d" | "1w" | "1m" | "all";

export interface DeviceAnalysisSummary {
  deviceId: string;
  platform: string;
  currentLabel: string;
  latestStatusText?: string | null;
  totalTrackedMs: number;
  eventCount: number;
  lastSeen: string;
}

export type ProjectRuleField = "app" | "title" | "domain" | "url_path" | "executable_path";
export type ProjectRuleOp = "equals" | "contains" | "regex";

export interface ProjectRule {
  field: ProjectRuleField;
  op: ProjectRuleOp;
  value: string;
}

export interface ProjectDefinition {
  key: string;
  name: string;
  color: string;
  archived: boolean;
  rules: ProjectRule[];
}

export interface ProjectUsageBucket {
  key: string;
  name: string;
  color: string;
  totalTrackedMs: number;
  activityCount: number;
}

export interface InterrupterStat {
  appName: string;
  count: number;
  totalTrackedMs: number;
}

export interface FocusMetrics {
  totalTrackedMs: number;
  longestFocusMs: number;
  averageFocusMs: number;
  deepFocusSessions: number;
  contextSwitches: number;
  switchesPerHour: number;
  focusScore: number;
  topInterrupters: InterrupterStat[];
}

export interface SemanticUsageBucket {
  key: string;
  label: string;
  totalTrackedMs: number;
  eventCount: number;
}

export interface AppTransitionStat {
  fromApp: string;
  toApp: string;
  count: number;
}

export interface RhythmSummary {
  peakHour?: number | null;
  peakHourMs: number;
  weekdayMs: number;
  weekendMs: number;
  activeDays: number;
  avgDailyMs: number;
  firstActiveLocal?: string | null;
  lastActiveLocal?: string | null;
}

export type ReviewGranularity = "week" | "month";

export interface WeeklyEffortBucket {
  weekKey: string;
  dateFrom: string;
  dateTo: string;
  totalTrackedMs: number;
  activeDays: number;
}

export interface PeriodComparisonDelta {
  prevTotalTrackedMs: number;
  durationDeltaMs: number;
  durationDeltaPct?: number | null;
  prevActiveDays: number;
}

export interface PeriodReview {
  granularity: ReviewGranularity;
  periodKey: string;
  dateFrom: string;
  dateTo: string;
  title: string;
  markdown: string;
  totalTrackedMs: number;
  activeDays: number;
  focusMetrics: FocusMetrics;
  projectUsage: ProjectUsageBucket[];
  weeklyBuckets: WeeklyEffortBucket[];
  comparison?: PeriodComparisonDelta | null;
  updatedAt: string;
}

export interface GitCommitEntry {
  hash: string;
  timestamp: number;
  timeLabel: string;
  subject: string;
}

export interface GitRepoSummary {
  repoName: string;
  repoPath: string;
  branch?: string | null;
  commits: GitCommitEntry[];
}

export interface BackupResult {
  path: string;
  sha256: string;
  byteSize: number;
  createdAt: string;
}

export interface AnalysisOverviewResponse {
  generatedAt: string;
  deviceCount: number;
  totalTrackedMs: number;
  workTrackedMs: number;
  afterHoursTrackedMs: number;
  browserTrackedMs: number;
  idleTrackedMs: number;
  lockedTrackedMs: number;
  appCount: number;
  devices: DeviceAnalysisSummary[];
  topAppUsage: AppUsageBucket[];
  topDomainUsage: UsageBucket[];
  topBrowserUsage: BrowserUsageBucket[];
  categoryUsage: CategoryUsageBucket[];
  projectUsage?: ProjectUsageBucket[];
  semanticUsage?: SemanticUsageBucket[];
  topTransitions?: AppTransitionStat[];
  rhythmSummary?: RhythmSummary;
  focusMetrics?: FocusMetrics;
  hourlyUsage: HourlyUsageBucket[];
  dailyUsage: DailyUsageBucket[];
}

export interface DeviceAnalysisResponse {
  deviceId: string;
  generatedAt: string;
  totalTrackedMs: number;
  workTrackedMs: number;
  afterHoursTrackedMs: number;
  browserTrackedMs: number;
  idleTrackedMs: number;
  lockedTrackedMs: number;
  appCount: number;
  eventCount: number;
  currentLabel?: string | null;
  latestStatus: DeviceStatus | null;
  appUsage: AppUsageBucket[];
  domainUsage: UsageBucket[];
  browserUsage: BrowserUsageBucket[];
  categoryUsage: CategoryUsageBucket[];
  projectUsage?: ProjectUsageBucket[];
  semanticUsage?: SemanticUsageBucket[];
  topTransitions?: AppTransitionStat[];
  rhythmSummary?: RhythmSummary;
  focusMetrics?: FocusMetrics;
  hourlyUsage: HourlyUsageBucket[];
  dailyUsage: DailyUsageBucket[];
}

export interface ActivitySearchHit {
  activity: ActivityEvent;
  snippet?: string | null;
  score: number;
}

export interface ActivitySearchResponse {
  query: string;
  deviceId?: string | null;
  total: number;
  results: ActivitySearchHit[];
}

export interface AuthSession {
  authenticated: boolean;
  authRequired: boolean;
}

export interface ScreenshotRecord {
  id: string;
  eventId: string;
  deviceId: string;
  capturedAt: string;
  mimeType: string;
  byteSize: number;
  width?: number | null;
  height?: number | null;
  sha256: string;
  ocrStatus: "pending" | "complete" | "failed" | "unavailable" | string;
  ocrText?: string | null;
  ocrError?: string | null;
  ocrAttempts: number;
  duplicateOf?: string | null;
  contentUrl: string;
  thumbnailUrl: string;
  createdAt: string;
}

export interface MediaStatus {
  screenshotCount: number;
  totalBytes: number;
  thumbnailBytes: number;
  totalLimitBytes: number;
  retentionDays: number;
  pendingOcr: number;
  failedOcr: number;
  oldestCapture?: string | null;
  newestCapture?: string | null;
}

export interface MediaCleanupResponse {
  deletedScreenshots: number;
  freedBytes: number;
  status: MediaStatus;
}

export interface RemoteMirrorStatus {
  configured: boolean;
  provider?: string | null;
  pending: number;
  complete: number;
  failed: number;
  lastError?: string | null;
}

export interface AgentDiagnostics {
  deviceId: string;
  agentName: string;
  platform: string;
  updatedAt: string;
  accessibilityPermission: string;
  screenCapturePermission: string;
  screenshotEnabled: boolean;
  screenshotFormat: string;
  screenshotDisplay: string;
  privacyRuleCount: number;
  spoolPending: number;
  recordingEnabled: boolean;
  controlRevision: number;
}

export interface AgentDiagnosticsResponse { agents: AgentDiagnostics[]; }

export interface ScreenshotListResponse {
  screenshots: ScreenshotRecord[];
}

export interface DailyReport {
  date: string;
  content: string;
  generationMode: string;
  modelName?: string | null;
  fallbackReason?: string | null;
  createdAt: string;
  updatedAt: string;
}

export interface MemoryEntry {
  id: string;
  date: string;
  sourceType: string;
  title: string;
  content: string;
  tags: string[];
  score?: number | null;
  createdAt: string;
  updatedAt: string;
}

export interface MemorySearchResponse {
  query: string;
  mode: "semantic" | "full_text" | "recent" | string;
  entries: MemoryEntry[];
}

export interface MemoryReindexResponse {
  indexedEntries: number;
  embeddedEntries: number;
  embeddingFailures: number;
  dirtyDates?: number;
  mode?: string;
}

export type CategoryTarget = "app" | "domain";

export interface CategoryRule {
  id: string;
  name: string;
  color: string;
  target: CategoryTarget;
  pattern: string;
  priority: number;
}

export interface WorkScheduleSegment {
  id: string;
  weekday: number;
  startMinute: number;
  endMinute: number;
}

export interface ReportPreferences {
  pinnedBlocks: string[];
  hiddenBlocks: string[];
  blockOrder: string[];
  autoExportEnabled: boolean;
  autoExportDirectory?: string | null;
  frontmatterEnabled?: boolean;
  targetSection?: string | null;
}

export interface CapturePolicy {
  heartbeatSecs: number;
  idleTimeoutSecs: number;
  tabFallbackSecs: number;
  screenshotsEnabled: boolean;
  screenshotCooldownSecs: number;
  coalesceHeartbeats: boolean;
  coalesceWindowSecs: number;
}

export interface ReviewSettings {
  categoryRules: CategoryRule[];
  workSchedule: WorkScheduleSegment[];
  reportPreferences: ReportPreferences;
  projectRules?: ProjectDefinition[];
  gitRepos?: string[];
  gitAuthor?: string | null;
  capturePolicy?: CapturePolicy;
}

export interface TimelineItem {
  activity: ActivityEvent;
  screenshot?: ScreenshotRecord | null;
  durationMs: number;
  categoryKey: string;
  categoryLabel: string;
  projectKey?: string | null;
  projectName?: string | null;
}

export interface TimelineResponse {
  items: TimelineItem[];
  total: number;
  limit: number;
  offset: number;
  start: string;
  end: string;
}

export interface TimelineFilters {
  date?: string;
  start?: string;
  end?: string;
  deviceId?: string;
  app?: string;
  domain?: string;
  category?: string;
  q?: string;
  limit?: number;
  offset?: number;
}

export interface DeletionSummary {
  deletedActivities: number;
  deletedScreenshots: number;
  affectedDates: string[];
}

export interface PotentialTodo {
  text: string;
  sourceEventId: string;
  observedAt: string;
}

export interface WorkSession {
  id: string;
  deviceId: string;
  startedAt: string;
  endedAt: string;
  totalTrackedMs: number;
  appNames: string[];
  summary: string;
  potentialTodos: PotentialTodo[];
}

export interface WorkSessionResponse { sessions: WorkSession[]; }

export interface AssistantConversation {
  id: string;
  title: string;
  createdAt: string;
  updatedAt: string;
}

export interface AssistantMessage {
  id: string;
  conversationId: string;
  role: "user" | "assistant" | string;
  content: string;
  mode: string;
  createdAt: string;
}

export interface AssistantConversationDetail {
  conversation: AssistantConversation;
  messages: AssistantMessage[];
}

export interface AssistantReply {
  conversation: AssistantConversation;
  message: AssistantMessage;
  starterPrompts: string[];
}

export interface StreamMessage<T = unknown> {
  type: "snapshot" | "ping";
  payload: T;
}
