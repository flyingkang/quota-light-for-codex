import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { createI18n, detectLocale } from "./i18n";

type LightLevel = "gray" | "green" | "yellow" | "red";
type ConnectionStatus = "starting" | "connecting" | "online" | "error";

interface QuotaWindow {
  kind: "fiveHour" | "weekly";
  label: string;
  usedPercent: number;
  remainingPercent: number;
  windowDurationMins: number;
  resetsAt: number | null;
  light: LightLevel;
  isUnlimited: boolean;
}

interface DashboardState {
  connection: ConnectionStatus;
  light: LightLevel;
  fiveHour: QuotaWindow | null;
  weekly: QuotaWindow | null;
  updatedAt: number | null;
  error: string | null;
  codexPath: string | null;
}

interface Settings {
  pollIntervalSeconds: number;
  yellowThreshold: number;
  redThreshold: number;
  notificationsEnabled: boolean;
  launchAtLogin: boolean;
  codexPath: string | null;
}

let dashboard: DashboardState | null = null;
let toastTimer: number | undefined;
const i18n = createI18n(detectLocale(navigator.languages));
const dateLocale = i18n.locale === "zh-CN" ? "zh-CN" : "en-US";

const byId = <T extends HTMLElement>(id: string): T => {
  const element = document.getElementById(id);
  if (!element) throw new Error(`Missing element #${id}`);
  return element as T;
};

function connectionLabel(connection: ConnectionStatus): string {
  return {
    starting: i18n.t("connection.starting"),
    connecting: i18n.t("connection.connecting"),
    online: i18n.t("connection.online"),
    error: i18n.t("connection.error"),
  }[connection];
}

function lightCopy(level: LightLevel): { title: string; description: string } {
  switch (level) {
    case "green":
      return { title: i18n.t("light.greenTitle"), description: i18n.t("light.greenDescription") };
    case "yellow":
      return { title: i18n.t("light.yellowTitle"), description: i18n.t("light.yellowDescription") };
    case "red":
      return { title: i18n.t("light.redTitle"), description: i18n.t("light.redDescription") };
    default:
      return { title: i18n.t("light.grayTitle"), description: i18n.t("light.grayDescription") };
  }
}

function renderDashboard(state: DashboardState): void {
  dashboard = state;
  const copy = lightCopy(state.light);
  const trafficLight = byId<HTMLDivElement>("traffic-light");
  trafficLight.dataset.level = state.light;
  byId("signal-title").textContent =
    state.connection === "connecting" ? i18n.t("signal.connectingTitle") : copy.title;
  byId("signal-description").textContent =
    state.connection === "connecting" ? i18n.t("signal.connectingDescription") : copy.description;
  const badge = byId("connection-badge");
  badge.textContent = connectionLabel(state.connection);
  badge.dataset.connection = state.connection;

  const stale = state.connection !== "online";
  renderQuotaCard("five-hour-card", state.fiveHour, stale);
  renderQuotaCard("weekly-card", state.weekly, stale);

  const errorBanner = byId("error-banner");
  if (state.error) {
    errorBanner.textContent = state.error;
    errorBanner.hidden = false;
  } else {
    errorBanner.hidden = true;
    errorBanner.textContent = "";
  }

  byId("updated-at").textContent = state.updatedAt
    ? i18n.t("meta.updatedAt", {
        time: new Date(state.updatedAt * 1000).toLocaleTimeString(dateLocale, {
        hour: "2-digit",
        minute: "2-digit",
        second: "2-digit",
        }),
      })
    : i18n.t("meta.notUpdated");
  const path = byId("codex-path");
  path.textContent = state.codexPath ?? "";
  path.title = state.codexPath ?? "";
}

function renderQuotaCard(cardId: string, quota: QuotaWindow | null, stale = false): void {
  const card = byId<HTMLElement>(cardId);
  const remaining = card.querySelector<HTMLElement>(".remaining")!;
  const unit = card.querySelector<HTMLElement>(".quota-value span")!;
  const fill = card.querySelector<HTMLElement>(".progress-fill")!;
  const reset = card.querySelector<HTMLElement>(".reset-time")!;
  card.dataset.level = stale ? "gray" : (quota?.light ?? "gray");
  card.dataset.unlimited = quota?.isUnlimited ? "true" : "false";
  remaining.textContent = quota?.isUnlimited
    ? i18n.t("quota.unlimitedValue")
    : quota
      ? String(quota.remainingPercent)
      : "—";
  unit.textContent = quota?.isUnlimited ? "" : "%";
  fill.style.width = quota ? `${Math.max(0, Math.min(100, quota.remainingPercent))}%` : "0%";
  reset.textContent = quota?.isUnlimited
    ? i18n.t("quota.unlimitedDetail")
    : quota
    ? `${stale ? i18n.t("reset.stalePrefix") : ""}${formatReset(quota.resetsAt)}`
    : i18n.t("quota.none");
  const progress = card.querySelector<HTMLElement>(".progress-track")!;
  progress.setAttribute("role", "progressbar");
  progress.setAttribute(
    "aria-label",
    i18n.t("quota.aria", {
      label: quota ? quotaLabel(quota.kind) : i18n.t("quota.gridLabel"),
    }),
  );
  progress.setAttribute("aria-valuemin", "0");
  progress.setAttribute("aria-valuemax", "100");
  if (quota) {
    progress.setAttribute("aria-valuenow", String(quota.remainingPercent));
    if (quota.isUnlimited) {
      progress.setAttribute("aria-valuetext", i18n.t("quota.unlimitedAria"));
    } else {
      progress.removeAttribute("aria-valuetext");
    }
  } else {
    progress.removeAttribute("aria-valuenow");
    progress.setAttribute("aria-valuetext", i18n.t("quota.noData"));
  }
}

function formatReset(resetsAt: number | null): string {
  if (!resetsAt) return i18n.t("reset.unknown");
  const seconds = Math.max(0, resetsAt - Math.floor(Date.now() / 1000));
  const days = Math.floor(seconds / 86400);
  const hours = Math.floor((seconds % 86400) / 3600);
  const minutes = Math.floor((seconds % 3600) / 60);
  let countdown: string;
  if (days > 0) countdown = i18n.t("reset.days", { days, hours });
  else if (hours > 0) countdown = i18n.t("reset.hours", { hours, minutes });
  else countdown = i18n.t("reset.minutes", { minutes });
  const time = new Date(resetsAt * 1000).toLocaleString(dateLocale, {
    month: "numeric",
    day: "numeric",
    hour: "2-digit",
    minute: "2-digit",
  });
  return i18n.t("reset.full", { countdown, time });
}

function quotaLabel(kind: QuotaWindow["kind"]): string {
  return kind === "fiveHour" ? i18n.t("quota.fiveHour") : i18n.t("quota.weekly");
}

function populateSettings(settings: Settings): void {
  byId<HTMLInputElement>("yellow-threshold").value = String(settings.yellowThreshold);
  byId<HTMLInputElement>("red-threshold").value = String(settings.redThreshold);
  byId<HTMLSelectElement>("poll-interval").value = String(settings.pollIntervalSeconds);
  byId<HTMLInputElement>("notifications-enabled").checked = settings.notificationsEnabled;
  byId<HTMLInputElement>("launch-at-login").checked = settings.launchAtLogin;
  byId<HTMLInputElement>("codex-path-input").value = settings.codexPath ?? "";
}

function readSettingsForm(): Settings {
  return {
    yellowThreshold: Number(byId<HTMLInputElement>("yellow-threshold").value),
    redThreshold: Number(byId<HTMLInputElement>("red-threshold").value),
    pollIntervalSeconds: Number(byId<HTMLSelectElement>("poll-interval").value),
    notificationsEnabled: byId<HTMLInputElement>("notifications-enabled").checked,
    launchAtLogin: byId<HTMLInputElement>("launch-at-login").checked,
    codexPath: byId<HTMLInputElement>("codex-path-input").value.trim() || null,
  };
}

function showToast(message: string, isError = false): void {
  const toast = byId("toast");
  toast.textContent = message;
  toast.classList.toggle("toast-error", isError);
  toast.hidden = false;
  window.clearTimeout(toastTimer);
  toastTimer = window.setTimeout(() => {
    toast.hidden = true;
  }, 3200);
}

function errorMessage(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

async function updatePermissionStatus(): Promise<void> {
  const status = byId("notification-status");
  try {
    const permission = await invoke<string>("notification_permission");
    status.textContent = {
      granted: i18n.t("permission.granted"),
      denied: i18n.t("permission.denied"),
      prompt: i18n.t("permission.prompt"),
      provisional: i18n.t("permission.provisional"),
      "alerts-disabled": i18n.t("permission.alerts-disabled"),
      "sound-disabled": i18n.t("permission.sound-disabled"),
      limited: i18n.t("permission.limited"),
    }[permission] ?? permission;
  } catch (error) {
    status.textContent = i18n.t("permission.failed", { message: errorMessage(error) });
  }
}

function applyStaticTranslations(): void {
  document.documentElement.lang = i18n.t("app.lang");
  document.querySelectorAll<HTMLElement>("[data-i18n]").forEach((element) => {
    element.textContent = i18n.t(element.dataset.i18n as Parameters<typeof i18n.t>[0]);
  });
  document.querySelectorAll<HTMLElement>("[data-i18n-aria-label]").forEach((element) => {
    element.setAttribute(
      "aria-label",
      i18n.t(element.dataset.i18nAriaLabel as Parameters<typeof i18n.t>[0]),
    );
  });
  document.querySelectorAll<HTMLElement>("[data-i18n-title]").forEach((element) => {
    element.setAttribute("title", i18n.t(element.dataset.i18nTitle as Parameters<typeof i18n.t>[0]));
  });
  document.querySelectorAll<HTMLInputElement>("[data-i18n-placeholder]").forEach((element) => {
    element.setAttribute(
      "placeholder",
      i18n.t(element.dataset.i18nPlaceholder as Parameters<typeof i18n.t>[0]),
    );
  });
}

async function initialize(): Promise<void> {
  applyStaticTranslations();
  await listen<DashboardState>("quota-state", (event) => renderDashboard(event.payload));
  const [initialState, settings] = await Promise.all([
    invoke<DashboardState>("get_dashboard_state"),
    invoke<Settings>("get_settings"),
  ]);
  renderDashboard(initialState);
  populateSettings(settings);
  await updatePermissionStatus();
}

window.addEventListener("DOMContentLoaded", () => {
  initialize().catch((error) =>
    showToast(i18n.t("toast.initializationFailed", { message: errorMessage(error) }), true),
  );

  byId("refresh-button").addEventListener("click", async () => {
    const button = byId<HTMLButtonElement>("refresh-button");
    button.disabled = true;
    button.classList.add("spinning");
    try {
      await invoke("refresh_now");
      showToast(i18n.t("toast.refreshRequested"));
    } catch (error) {
      showToast(errorMessage(error), true);
    } finally {
      window.setTimeout(() => {
        button.disabled = false;
        button.classList.remove("spinning");
      }, 700);
    }
  });

  byId<HTMLFormElement>("settings-form").addEventListener("submit", async (event) => {
    event.preventDefault();
    try {
      const saved = await invoke<Settings>("save_settings_command", {
        settings: readSettingsForm(),
      });
      populateSettings(saved);
      await updatePermissionStatus();
      showToast(i18n.t("toast.settingsSaved"));
    } catch (error) {
      showToast(errorMessage(error), true);
    }
  });

  byId("test-notification").addEventListener("click", async () => {
    try {
      const saved = await invoke<Settings>("test_notification");
      populateSettings(saved);
      await updatePermissionStatus();
      showToast(i18n.t("toast.testNotificationSent"));
    } catch (error) {
      await updatePermissionStatus();
      showToast(errorMessage(error), true);
    }
  });

  window.setInterval(() => {
    if (dashboard) {
      const stale = dashboard.connection !== "online";
      renderQuotaCard("five-hour-card", dashboard.fiveHour, stale);
      renderQuotaCard("weekly-card", dashboard.weekly, stale);
    }
  }, 1000);
});
