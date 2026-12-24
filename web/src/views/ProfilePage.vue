<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import Button from "@/components/ui/UiButton.vue";
import Card from "@/components/ui/UiCard.vue";
import Input from "@/components/ui/UiInput.vue";
import Modal from "@/components/ui/UiModal.vue";
import Toggle from "@/components/ui/UiToggle.vue";
import { APP_CONFIG } from "@/constants/config";
import { useProviders } from "@/constants/providers";
import { useSettingsStore } from "@/stores/settings";
import { useThemeStore } from "@/stores/theme";
import { get, patch, post } from "@/utils/api";
import { cn } from "@/utils/cn";
import { logOut, stopServer } from "@/utils/session";

type Status = { type: string; message: string };

const THEME_OPTIONS: Array<"light" | "dark" | "system"> = ["light", "dark", "system"];

const themeStore = useThemeStore();
const settingsStore = useSettingsStore();
const { AI_PROVIDERS } = useProviders();
const settings = computed<Record<string, any>>(() => settingsStore.settings ?? {});
const loading = ref(true);
const saving = ref(false);
const passwords = ref({ current: "", new: "", confirm: "" });
const passStatus = ref<Status>({ type: "", message: "" });
const passLoading = ref(false);
const dbLoading = ref(false);
const dbStatus = ref<Status>({ type: "", message: "" });
const dbAuth = ref({ open: false, mode: "", password: "" });
// Providers with a stored API key, offered by the scoped backup. OAuth and
// session connections carry no key to export. A custom provider also shows its
// model prefix, because two of them can share a name.
const exportableProviders = ref<Array<{ id: string; name: string; prefix?: string; count: number }>>([]);
const exportSelection = ref<string[]>([]);
const pendingImportRef = ref<File | null>(null);
const importFileRef = ref<HTMLInputElement | null>(null);
const proxyForm = ref({
	outboundProxyUrl: "",
	outboundNoProxy: "",
});
const proxyStatus = ref<Status>({ type: "", message: "" });
const proxyLoading = ref(false);
const busy = computed(() => loading.value || saving.value || !settingsStore.settings);
const proxyTestLoading = ref(false);

const BACKUP_DIALOGS: Record<string, { title: string; hint: string; action: string }> = {
	export: {
		title: "Export a backup",
		hint: "The file contains your settings and credentials. Keep it private.",
		action: "Export",
	},
	"export-scoped": {
		title: "Export provider keys",
		hint: "The file contains the API keys of the providers you select. Keep it private.",
		action: "Export",
	},
	import: {
		title: "Import a backup",
		hint: "The import replaces the settings and connections that the file includes.",
		action: "Import",
	},
};
const backupDialog = computed(() => BACKUP_DIALOGS[dbAuth.value.mode]);
const allProvidersSelected = computed({
	get: () => exportSelection.value.length === exportableProviders.value.length,
	set: (all: boolean) => {
		exportSelection.value = all ? exportableProviders.value.map(({ id }) => id) : [];
	},
});

const canConfirmBackup = computed(() =>
	dbAuth.value.open && !dbLoading.value && !!dbAuth.value.password &&
	(dbAuth.value.mode !== "export-scoped" || exportSelection.value.length > 0),
);
const lifetime = new AbortController();
const { signal } = lifetime;
onBeforeUnmount(() => lifetime.abort());
const settingsError = ref("");
const providersLoading = ref(false);
const providersError = ref("");
const isRemoteHost = ref(false);
const updateStatus = ref<{
	latestVersion?: string | null;
	checkedAt?: string | null;
	releaseUrl?: string | null;
}>({});

onMounted(() => {
	isRemoteHost.value = !["localhost", "127.0.0.1", "[::1]"].includes(window.location.hostname);

	get("/api/version", { signal })
		.then((data) => { updateStatus.value = data as typeof updateStatus.value; })
		.catch(() => {});
	reloadSettings();
});

/** Settings whose errors belong next to their form rather than in a toast. */
async function saveProxy(changes: Record<string, unknown>, done: string): Promise<void> {
	proxyLoading.value = true;
	proxyStatus.value = { type: "", message: "" };
	try {
		const updated = await patch("/api/settings", changes) as Record<string, any>;
		settingsStore.merge(updated);
		proxyStatus.value = { type: "success", message: done };
	} catch (error) {
		proxyStatus.value = { type: "error", message: (error as Error).message };
	} finally {
		proxyLoading.value = false;
	}
}

async function testOutboundProxy(): Promise<void> {
	const proxyUrl = proxyForm.value.outboundProxyUrl.trim();
	if (!proxyUrl) {
		proxyStatus.value = { type: "error", message: "Enter a proxy URL to test." };
		return;
	}

	proxyTestLoading.value = true;
	proxyStatus.value = { type: "", message: "" };
	try {
		const result = await post("/api/settings/proxy-test", { proxyUrl }) as Record<string, any>;
		if (!result.ok) throw new Error(result.error || "The proxy test failed.");
		proxyStatus.value = {
			type: "success",
			message: `The proxy works: status ${result.status} in ${result.elapsedMs} ms.`,
		};
	} catch (error) {
		proxyStatus.value = { type: "error", message: (error as Error).message };
	} finally {
		proxyTestLoading.value = false;
	}
}

async function handlePasswordChange(): Promise<void> {
	if (passwords.value.new !== passwords.value.confirm) {
		passStatus.value = { type: "error", message: "The passwords do not match." };
		return;
	}

	passLoading.value = true;
	passStatus.value = { type: "", message: "" };
	try {
		await patch("/api/settings", {
			currentPassword: passwords.value.current,
			newPassword: passwords.value.new,
		});
		settingsStore.merge({ hasPassword: true });
		passStatus.value = { type: "success", message: "Password updated." };
		passwords.value = { current: "", new: "", confirm: "" };
	} catch (error) {
		passStatus.value = { type: "error", message: (error as Error).message };
	} finally {
		passLoading.value = false;
	}
}

async function save(changes: Record<string, unknown>): Promise<void> {
	saving.value = true;
	await settingsStore.patchSettings(changes);
	saving.value = false;
}

/** Save a whole number of at least 1, or put the stored value back. */
async function saveLimit(field: string, fallback: number, event: Event): Promise<void> {
	const input = event.target as HTMLInputElement;
	const limit = Number(input.value);
	if (Number.isInteger(limit) && limit >= 1) await save({ [field]: limit });
	input.value = String(settings.value[field] || fallback);
}

async function reloadSettings(): Promise<void> {
	loading.value = true;
	settingsError.value = "";
	const data = await settingsStore.fetchSettings({ force: true });
	loading.value = false;
	if (!data) {
		settingsError.value = "Could not load settings.";
		return;
	}
	proxyForm.value = {
		outboundProxyUrl: data.outboundProxyUrl || "",
		outboundNoProxy: data.outboundNoProxy || "",
	};
}

async function loadExportableProviders(): Promise<void> {
	if (providersLoading.value) return;
	providersLoading.value = true;
	providersError.value = "";
	exportableProviders.value = [];
	try {
		const [{ connections }, { nodes }] = await Promise.all([
			get("/api/providers", { signal }) as Promise<{ connections: { authType: string; provider: string }[] }>,
			get("/api/provider-nodes", { signal }) as Promise<{ nodes: { id: string; name?: string; prefix?: string }[] }>,
		]);
		const custom = new Map(nodes.map((node) => [node.id, node]));
		const counts = new Map<string, number>();
		for (const conn of connections) {
			if (conn.authType === "apikey" && conn.provider) {
				counts.set(conn.provider, (counts.get(conn.provider) || 0) + 1);
			}
		}
		exportableProviders.value = Array.from(counts, ([id, count]) => ({
			id,
			name: custom.get(id)?.name || AI_PROVIDERS[id]?.name || id,
			prefix: custom.get(id)?.prefix,
			count,
		})).sort((a, b) => a.name.localeCompare(b.name));
	} catch {
		if (!signal.aborted) providersError.value = "Could not load provider keys.";
	} finally {
		providersLoading.value = false;
	}
}

function openScopedExport(): void {
	loadExportableProviders();
	exportSelection.value = [];
	dbAuth.value = { open: true, mode: "export-scoped", password: "" };
}

function downloadJson(blob: Blob, kind: string): void {
	const url = URL.createObjectURL(blob);
	const anchor = document.createElement("a");
	const stamp = new Date().toISOString().replace(/[.:]/g, "-");
	anchor.href = url;
	anchor.download = `ninerustrouter-${kind}-${stamp}.json`;
	document.body.appendChild(anchor);
	anchor.click();
	document.body.removeChild(anchor);
	URL.revokeObjectURL(url);
}

async function exportBackup(password: string, scoped: boolean): Promise<void> {
	const providers = scoped ? exportSelection.value : [];
	if (scoped && !providers.length) return;
	const query = scoped ? `?${new URLSearchParams({ providers: providers.join(",") })}` : "";
	const res = await fetch(`/api/settings/database${query}`, {
		headers: { "x-9r-password-base64": btoa(String.fromCharCode(...new TextEncoder().encode(password))) },
		signal,
	});
	if (!res.ok || !res.headers.get("content-type")?.includes("application/json")) {
		const data = await res.json().catch(() => ({}));
		throw new Error(data.error || "Could not download the backup.");
	}
	downloadJson(await res.blob(), scoped ? "providers" : "backup");
	dbStatus.value = {
		type: "success",
		message: scoped ? "Provider keys downloaded." : "Configuration backup downloaded.",
	};
}

function handleImportDatabase(event: Event): void {
	const file = (event.target as HTMLInputElement).files?.[0];
	if (importFileRef.value) importFileRef.value.value = "";
	if (!file) return;
	pendingImportRef.value = file;
	dbStatus.value = { type: "", message: "" };
	dbAuth.value = { open: true, mode: "import", password: "" };
}

async function runImportDatabase(password: string): Promise<void> {
	const file = pendingImportRef.value;
	if (!file) return;
	const raw = await file.text();
	const payload = JSON.parse(raw);
	if (!payload || Array.isArray(payload) || typeof payload !== "object") {
		throw new Error("Choose a NineRustRouter JSON backup.");
	}

	const res = await fetch("/api/settings/database", {
		method: "POST",
		headers: { "Content-Type": "application/json" },
		body: JSON.stringify({ ...payload, password }),
	});

	const data = await res.json().catch(() => ({}));
	if (!res.ok) {
		throw new Error(data.error || "Failed to import database");
	}

	await reloadSettings();
	dbStatus.value = { type: "success", message: "Configuration restored." };
}

// Confirm password modal, then run export or import.
async function handleDbAuthConfirm(): Promise<void> {
	if (!canConfirmBackup.value) return;
	const { mode, password } = dbAuth.value;
	dbAuth.value = { open: false, mode: "", password: "" };
	dbLoading.value = true;
	dbStatus.value = { type: "", message: "" };
	try {
		// Backups still require a session on hosts that skip local login.
		const status = await get("/api/auth/status", { signal }) as { authenticated: boolean };
		if (!status.authenticated) await post("/api/auth/login", { password }, { signal });
		if (mode === "export" || mode === "export-scoped") {
			await exportBackup(password, mode === "export-scoped");
		} else if (mode === "import") {
			await runImportDatabase(password);
		}
	} catch (err) {
		if (!signal.aborted) {
			dbStatus.value = { type: "error", message: err instanceof SyntaxError ? "Choose a valid JSON backup." : (err as Error).message || "Backup failed." };
		}
	} finally {
		pendingImportRef.value = null;
		dbLoading.value = false;
	}
}

function cancelBackup() {
	dbAuth.value = { open: false, mode: "", password: "" };
	pendingImportRef.value = null;
}

</script>

<template>
  <div class="max-w-2xl mx-auto px-4 sm:px-0">
    <div class="flex flex-col gap-6">
      <div v-if="settingsError" role="alert">
        {{ settingsError }}
        <Button variant="ghost" @click="reloadSettings">Retry</Button>
      </div>
      <Card>
        <div class="flex flex-col sm:flex-row sm:items-center sm:justify-between gap-4 mb-4">
          <div class="flex items-center gap-3 sm:gap-4">
            <div class="size-10 sm:size-12 rounded-lg bg-green-500/10 text-green-500 flex items-center justify-center shrink-0">
              <AppIcon name="computer" class="text-xl sm:text-2xl" />
            </div>
            <div>
              <h2 class="text-lg sm:text-xl font-semibold">Dashboard</h2>
              <p class="text-sm text-text-muted">{{ isRemoteHost ? "Remote connection" : "Local connection" }}</p>
            </div>
          </div>
          <div class="inline-flex p-1 rounded-lg bg-black/5 dark:bg-white/5 w-full sm:w-auto">
            <button
              v-for="option in THEME_OPTIONS"
              :key="option"
              type="button"
              :class="cn(
                'flex items-center justify-center gap-1 sm:gap-1.5 px-2 sm:px-3 py-1.5 rounded-md font-medium transition-all flex-1 sm:flex-initial',
                themeStore.theme === option
                  ? 'bg-white dark:bg-white/10 text-text-main shadow-sm'
                  : 'text-text-muted hover:text-text-main'
              )"
              :aria-pressed="themeStore.theme === option"
              @click="themeStore.setTheme(option)"
            >
              <AppIcon
                :name="option === 'light' ? 'light_mode' : option === 'dark' ? 'dark_mode' : 'contrast'"
                class="text-[18px]"
              />
              <span class="capitalize text-xs sm:text-sm">{{ option }}</span>
            </button>
          </div>
        </div>
        <div class="flex flex-col gap-3 pt-4 border-t border-border">
          <div class="flex flex-col sm:flex-row sm:items-center sm:justify-between p-3 rounded-lg bg-bg border border-border gap-2">
            <div>
              <p class="font-medium text-sm sm:text-base">Configuration backups</p>
              <p class="text-xs sm:text-sm text-text-muted">Backups contain credentials. Keep them private. Import replaces the included settings and connections. Usage history stays on the server.</p>
            </div>
          </div>
          <div class="flex flex-col sm:flex-row gap-2">
            <Button
              variant="secondary"
              icon="download"
              :loading="dbLoading"
              class-name="w-full sm:w-auto"
              @click="dbAuth = { open: true, mode: 'export', password: '' }"
            >
              Download Backup
            </Button>
            <Button
              variant="outline"
              icon="key"
              :disabled="dbLoading"
              class-name="w-full sm:w-auto"
              @click="openScopedExport"
            >
              Export Provider Keys
            </Button>
            <Button
              variant="outline"
              icon="upload"
              :disabled="dbLoading"
              class-name="w-full sm:w-auto"
              @click="importFileRef?.click()"
            >
              Import Backup
            </Button>
            <input
              ref="importFileRef"
              type="file"
              accept="application/json,.json"
              class="hidden"
              @change="handleImportDatabase"
            />
          </div>
          <p
            v-if="dbStatus.message" role="status"
            :class="['text-sm', dbStatus.type === 'error' ? 'text-red-500' : 'text-green-600 dark:text-green-400']"
          >
            {{ dbStatus.message }}
          </p>
        </div>
      </Card>

      <!-- Security -->
      <Card>
        <div class="flex items-center gap-3 mb-4">
          <div class="p-2 rounded-lg bg-primary/10 text-primary shrink-0">
            <AppIcon name="shield" class="text-[20px]" />
          </div>
          <h3 class="text-base sm:text-lg font-semibold">Security</h3>
        </div>
        <div class="flex flex-col gap-4">
          <div class="flex items-start sm:items-center justify-between gap-4">
            <div class="flex-1 min-w-0">
              <p class="font-medium text-sm sm:text-base">Require local login</p>
              <p class="text-xs sm:text-sm text-text-muted">
                Turn off to skip sign-in on this computer. Remote and proxied connections always require login.
              </p>
            </div>
            <Toggle aria-label="Require local login"
              :model-value="settings.requireLogin !== false"
              :disabled="busy"
              @update:model-value="save({ requireLogin: $event })"
            />
          </div>
          <form
            class="flex flex-col gap-4 pt-4 border-t border-border/50"
            @submit.prevent="handlePasswordChange"
          >
            <div v-if="settings.hasPassword" class="flex flex-col gap-2">
              <Input
                label="Current Password"
                autocomplete="current-password"
                type="password"
                placeholder="Enter current password"
                :model-value="passwords.current"
                required
                @update:model-value="passwords = { ...passwords, current: $event }"
              />
            </div>
            <div class="grid grid-cols-1 sm:grid-cols-2 gap-4">
              <div class="flex flex-col gap-2">
                <Input
                  label="New Password"
                  autocomplete="new-password"
                  type="password"
                  placeholder="Enter new password"
                  :model-value="passwords.new"
                  required
                  @update:model-value="passwords = { ...passwords, new: $event }"
                />
              </div>
              <div class="flex flex-col gap-2">
                <Input
                  label="Confirm New Password"
                  autocomplete="new-password"
                  type="password"
                  placeholder="Confirm new password"
                  :model-value="passwords.confirm"
                  required
                  @update:model-value="passwords = { ...passwords, confirm: $event }"
                />
              </div>
            </div>

            <p
              v-if="passStatus.message" role="status"
              :class="['text-xs sm:text-sm', passStatus.type === 'error' ? 'text-red-500' : 'text-green-500']"
            >
              {{ passStatus.message }}
            </p>

            <div class="pt-2">
              <Button type="submit" variant="primary" :loading="passLoading" class-name="w-full sm:w-auto">
                {{ settings.hasPassword ? "Update Password" : "Set Password" }}
              </Button>
            </div>
          </form>
        </div>
      </Card>

      <!-- Routing Preferences -->
      <Card>
        <div class="flex items-center gap-3 mb-4">
          <div class="p-2 rounded-lg bg-blue-500/10 text-blue-500 shrink-0">
            <AppIcon name="route" class="text-[20px]" />
          </div>
          <h3 class="text-base sm:text-lg font-semibold">Routing Strategy</h3>
        </div>
        <div class="flex flex-col gap-4">
          <div class="flex items-start sm:items-center justify-between gap-4">
            <div class="flex-1 min-w-0">
              <p class="font-medium text-sm sm:text-base">Round Robin</p>
              <p class="text-xs sm:text-sm text-text-muted">
                Rotate between accounts. When off, accounts are used in priority order.
              </p>
            </div>
            <Toggle aria-label="Round-robin account selection"
              :model-value="settings.fallbackStrategy === 'round-robin'"
              :disabled="busy"
              @update:model-value="save({ fallbackStrategy: $event ? 'round-robin' : 'fill-first' })"
            />
          </div>

          <!-- Sticky Round Robin Limit -->
          <div
            v-if="settings.fallbackStrategy === 'round-robin'"
            class="flex items-start sm:items-center justify-between gap-4 pt-2 border-t border-border/50"
          >
            <div class="flex-1 min-w-0">
              <p class="font-medium text-sm sm:text-base">Sticky Limit</p>
              <p class="text-xs sm:text-sm text-text-muted">
                Calls per account before switching
              </p>
            </div>
            <Input
              type="number"
              min="1"
              max="10"
              :model-value="settings.stickyRoundRobinLimit || 3"
              :disabled="busy"
              class-name="w-16 sm:w-20 text-center shrink-0"
              aria-label="Sticky limit"
              @change="saveLimit('stickyRoundRobinLimit', 3, $event)"
            />
          </div>

          <!-- Combo Round Robin -->
          <div class="flex items-start sm:items-center justify-between gap-4 pt-4 border-t border-border/50">
            <div class="flex-1 min-w-0">
              <p class="font-medium text-sm sm:text-base">Combo Round Robin</p>
              <p class="text-xs sm:text-sm text-text-muted">
                Rotate between the models of a combo. When off, a combo starts with its first model.
              </p>
            </div>
            <Toggle aria-label="Round-robin combo selection"
              :model-value="settings.comboStrategy === 'round-robin'"
              :disabled="busy"
              @update:model-value="save({ comboStrategy: $event ? 'round-robin' : 'fallback' })"
            />
          </div>

          <!-- Combo Sticky Round Robin Limit -->
          <div
            v-if="settings.comboStrategy === 'round-robin'"
            class="flex items-center justify-between pt-2 border-t border-border/50"
          >
            <div>
              <p class="font-medium">Combo Sticky Limit</p>
              <p class="text-sm text-text-muted">
                Calls per combo model before switching
              </p>
            </div>
            <Input
              type="number"
              min="1"
              max="100"
              :model-value="settings.comboStickyRoundRobinLimit || 1"
              :disabled="busy"
              class-name="w-20 text-center"
              aria-label="Combo sticky limit"
              @change="saveLimit('comboStickyRoundRobinLimit', 1, $event)"
            />
          </div>
        </div>
      </Card>

      <!-- Network -->
      <Card>
        <div class="flex items-center gap-3 mb-4">
          <div class="p-2 rounded-lg bg-purple-500/10 text-purple-500 shrink-0">
            <AppIcon name="wifi" class="text-[20px]" />
          </div>
          <h3 class="text-base sm:text-lg font-semibold">Network</h3>
        </div>

        <div class="flex flex-col gap-4">
          <div class="flex items-start sm:items-center justify-between gap-4">
            <div class="flex-1 min-w-0">
              <p class="font-medium text-sm sm:text-base">Outbound Proxy</p>
              <p class="text-xs sm:text-sm text-text-muted">Send OAuth and provider requests through a proxy.</p>
            </div>
            <Toggle aria-label="Outbound proxy"
              :model-value="settings.outboundProxyEnabled === true"
              :disabled="busy || proxyLoading"
              @update:model-value="saveProxy({ outboundProxyEnabled: $event }, $event ? 'Proxy enabled.' : 'Proxy disabled.')"
            />
          </div>

          <form
            v-if="settings.outboundProxyEnabled === true"
            class="flex flex-col gap-4 pt-2 border-t border-border/50"
            @submit.prevent="saveProxy(proxyForm, 'Proxy settings saved.')"
          >
            <div class="flex flex-col gap-2">
              <Input
                label="Proxy URL"
                placeholder="http://127.0.0.1:7897"
                :model-value="proxyForm.outboundProxyUrl"
                :disabled="busy || proxyLoading"
                @update:model-value="proxyForm = { ...proxyForm, outboundProxyUrl: $event }"
              />
              <p class="text-xs sm:text-sm text-text-muted">Leave empty to use the proxy from the environment, if one is set.</p>
            </div>

            <div class="flex flex-col gap-2 pt-2 border-t border-border/50">
              <Input
                label="No Proxy"
                placeholder="localhost,127.0.0.1"
                :model-value="proxyForm.outboundNoProxy"
                :disabled="busy || proxyLoading"
                @update:model-value="proxyForm = { ...proxyForm, outboundNoProxy: $event }"
              />
              <p class="text-xs sm:text-sm text-text-muted">Comma-separated hosts that skip the proxy.</p>
            </div>

            <div class="pt-2 border-t border-border/50 flex flex-col sm:flex-row items-stretch sm:items-center gap-2">
              <Button
                type="button"
                variant="secondary"
                :loading="proxyTestLoading"
                :disabled="busy || proxyLoading"
                class-name="w-full sm:w-auto"
                @click="testOutboundProxy"
              >
                Test proxy URL
              </Button>
              <Button type="submit" variant="primary" :loading="proxyLoading" class-name="w-full sm:w-auto">
                Apply
              </Button>
            </div>
          </form>

          <p
            v-if="proxyStatus.message" role="status"
            :class="['text-xs sm:text-sm pt-2 border-t border-border/50', proxyStatus.type === 'error' ? 'text-red-500' : 'text-green-500']"
          >
            {{ proxyStatus.message }}
          </p>
        </div>
      </Card>

      <!-- Updates -->
      <Card>
        <div class="flex items-center gap-3 mb-4">
          <div class="p-2 rounded-lg bg-primary/10 text-primary shrink-0">
            <AppIcon name="system_update" class="text-[20px]" />
          </div>
          <h3 class="text-base sm:text-lg font-semibold">Updates</h3>
        </div>
        <div class="flex flex-col gap-4">
          <div class="flex items-start sm:items-center justify-between gap-4">
            <div class="flex-1 min-w-0">
              <p class="font-medium text-sm sm:text-base">Automatically check for updates</p>
              <p class="text-xs sm:text-sm text-text-muted">
                Checks the GitHub release once a day and at startup. When off, no check runs.
              </p>
            </div>
            <Toggle aria-label="Check for updates automatically"
              :model-value="settings.autoUpdateCheck === true"
              :disabled="busy"
              @update:model-value="save({ autoUpdateCheck: $event })"
            />
          </div>
          <div class="text-xs sm:text-sm text-text-muted pt-4 border-t border-border/50 flex flex-col gap-1">
            <p>Current: v{{ APP_CONFIG.version }}</p>
            <p>
              Latest:
              <a
                v-if="updateStatus.releaseUrl"
                :href="updateStatus.releaseUrl"
                target="_blank"
                rel="noreferrer"
                class="underline hover:text-text-main"
              >{{ updateStatus.latestVersion ? `v${updateStatus.latestVersion}` : "release page" }}</a>
              <template v-else>{{ updateStatus.latestVersion ? `v${updateStatus.latestVersion}` : "unknown" }}</template>
            </p>
            <p v-if="updateStatus.checkedAt">Last checked: {{ new Date(updateStatus.checkedAt).toLocaleString() }}</p>
          </div>
        </div>
      </Card>

      <!-- Account actions -->
      <div class="flex flex-col sm:flex-row gap-2">
        <Button
          variant="outline"
          full-width
          icon="power_settings_new"
          class-name="text-red-500 border-red-200 hover:bg-red-50 hover:border-red-300"
          @click="stopServer"
        >
          Stop the server
        </Button>
        <Button
          variant="outline"
          full-width
          icon="logout"
          @click="logOut"
        >
          Log out
        </Button>
      </div>

      <!-- App Info -->
      <div class="text-center text-xs sm:text-sm text-text-muted py-4">
        <p>{{ APP_CONFIG.name }} v{{ APP_CONFIG.version }}</p>
      </div>
    </div>


    <Modal
      :is-open="dbAuth.open"
      :title="backupDialog?.title"
      @close="cancelBackup"
    >
      <p class="mb-4 text-sm text-text-muted">{{ backupDialog?.hint }}</p>
      <div v-if="dbAuth.mode === 'export-scoped'" class="mb-4">
        <p v-if="providersLoading" role="status" class="text-sm text-text-muted">Loading providers…</p>
        <div v-else-if="providersError" role="alert" class="text-sm">
          {{ providersError }}
          <Button variant="ghost" @click="loadExportableProviders">Retry</Button>
        </div>
        <p v-else-if="exportableProviders.length === 0" class="text-sm text-text-muted">
          No provider has an API key stored yet.
        </p>
        <fieldset v-else>
          <legend class="mb-1.5 text-sm font-medium text-text-main">Providers to include</legend>
          <div class="overflow-hidden rounded-[10px] border border-border">
            <label class="flex cursor-pointer items-center gap-3 border-b border-border bg-surface-2 px-3 py-2.5 text-sm">
              <input
                v-model="allProvidersSelected"
                type="checkbox"
                class="size-4 shrink-0"
                :indeterminate.prop="exportSelection.length > 0 && !allProvidersSelected"
              />
              <span class="flex-1 font-medium text-text-main">Select all</span>
              <span role="status" class="text-xs text-text-muted">{{ exportSelection.length }} of {{ exportableProviders.length }} selected</span>
            </label>
            <ul class="max-h-[min(20rem,40dvh)] divide-y divide-border-subtle overflow-y-auto overscroll-contain">
              <li v-for="p in exportableProviders" :key="p.id">
                <label class="flex cursor-pointer items-start gap-3 px-3 py-2.5 hover:bg-surface-2">
                  <input v-model="exportSelection" type="checkbox" :value="p.id" class="mt-0.5 size-4 shrink-0" />
                  <span class="min-w-0 flex-1 wrap-anywhere">
                    <span class="block text-sm text-text-main">{{ p.name }}</span>
                    <span class="mt-0.5 flex flex-wrap gap-x-3 text-xs text-text-muted">
                      <span v-if="p.prefix" class="font-mono">{{ p.prefix }}</span>
                      <span>{{ p.count }} key{{ p.count === 1 ? "" : "s" }}</span>
                    </span>
                  </span>
                </label>
              </li>
            </ul>
          </div>
        </fieldset>
      </div>
      <Input
        type="password"
        label="Dashboard password"
        autocomplete="current-password"
        :model-value="dbAuth.password"
        @update:model-value="dbAuth = { ...dbAuth, password: $event }"
        @keydown.enter.prevent="handleDbAuthConfirm"
      />
      <template #footer>
        <Button
          variant="ghost"
          :disabled="dbLoading"
          @click="cancelBackup"
        >
          Cancel
        </Button>
        <Button
          variant="primary"
          :loading="dbLoading"
          :disabled="!canConfirmBackup"
          @click="handleDbAuthConfirm"
        >
          {{ backupDialog?.action }}
        </Button>
      </template>
    </Modal>
  </div>
</template>
