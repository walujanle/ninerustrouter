<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import CardSkeleton from "@/components/ui/CardSkeleton.vue";
import Badge from "@/components/ui/UiBadge.vue";
import Button from "@/components/ui/UiButton.vue";
import Card from "@/components/ui/UiCard.vue";
import Input from "@/components/ui/UiInput.vue";
import Modal from "@/components/ui/UiModal.vue";
import Toggle from "@/components/ui/UiToggle.vue";
import { useNotificationStore } from "@/stores/notification";
import { del, get, post, put } from "@/utils/api";
import { attempt } from "@/utils/attempt";
import { confirmAction } from "@/utils/confirm";
import {
	filterProxyPools,
	getVisibleProxyPoolSelection,
	updateProxyPoolSelection,
} from "@/utils/proxyPoolSelection";
import RelayDeployModal from "./proxy-pools/RelayDeployModal.vue";
import { RELAYS, type Relay } from "./proxy-pools/relays";

const HEALTH_CHECK_CONCURRENCY = 10;
const PROXY_TEST_TIMEOUT_MS = 60_000;

interface ProxyPool {
	id: string | number;
	name?: string;
	proxyUrl?: string;
	noProxy?: string;
	isActive?: boolean;
	strictProxy?: boolean;
	testStatus?: string;
	lastTestedAt?: string | null;
	lastError?: string | null;
	type?: string;
	boundConnectionCount?: number;
}

interface ProxyPoolForm {
	name: string;
	proxyUrl: string;
	noProxy: string;
	isActive: boolean;
	strictProxy: boolean;
}

function getStatusVariant(status?: string): "success" | "error" | "default" {
	if (status === "active") return "success";
	if (status === "error") return "error";
	return "default";
}

function formatDateTime(value?: string | null): string {
	if (!value) return "Never";
	const date = new Date(value);
	if (Number.isNaN(date.getTime())) return "Never";
	return date.toLocaleString();
}

function normalizeFormData(data: Partial<ProxyPool> = {}): ProxyPoolForm {
	return {
		name: data.name || "",
		proxyUrl: data.proxyUrl || "",
		noProxy: data.noProxy || "",
		isActive: data.isActive !== false,
		strictProxy: data.strictProxy === true,
	};
}

const proxyPools = ref<ProxyPool[]>([]);
const loading = ref(true);
const showFormModal = ref(false);
const showBatchImportModal = ref(false);
const deployingRelay = ref<Relay | null>(null);
const showRelayMenu = ref(false);
const editingProxyPool = ref<ProxyPool | null>(null);
const formData = ref<ProxyPoolForm>(normalizeFormData());
const batchImportText = ref("");
const saving = ref(false);
const importing = ref(false);
const testingId = ref<string | number | null>(null);
const selectedIds = ref<Array<string | number>>([]);
const statusFilter = ref<"all" | "enabled" | "disabled">("all");
const selectionAnchor = ref<string | number | null>(null);
const healthChecking = ref(false);
const healthProgress = ref({ current: 0, total: 0 });
const bulkBusy = ref(false);
const relayMenuRef = ref<HTMLElement | null>(null);
const notify = useNotificationStore();

function handleClickOutside(e: MouseEvent) {
	if (relayMenuRef.value && !relayMenuRef.value.contains(e.target as Node)) {
		showRelayMenu.value = false;
	}
}

watch(showRelayMenu, (open) => {
	document.removeEventListener("mousedown", handleClickOutside);
	if (open) document.addEventListener("mousedown", handleClickOutside);
});

onBeforeUnmount(() => {
	document.removeEventListener("mousedown", handleClickOutside);
});

async function fetchProxyPools() {
	await attempt("Could not load the proxy pools.", async () => {
		const data = (await get("/api/proxy-pools?includeUsage=true", { cache: "no-store" })) as {
			proxyPools?: ProxyPool[];
		};
		proxyPools.value = data.proxyPools || [];
	});
	loading.value = false;
}

onMounted(() => {
	fetchProxyPools();
});

function resetForm() {
	editingProxyPool.value = null;
	formData.value = normalizeFormData();
}

function openCreateModal() {
	resetForm();
	showFormModal.value = true;
}

function openEditModal(proxyPool: ProxyPool) {
	editingProxyPool.value = proxyPool;
	formData.value = normalizeFormData(proxyPool);
	showFormModal.value = true;
}

function closeFormModal() {
	showFormModal.value = false;
	resetForm();
}

async function handleSave() {
	const payload = {
		name: formData.value.name.trim(),
		proxyUrl: formData.value.proxyUrl.trim(),
		noProxy: formData.value.noProxy.trim(),
		isActive: formData.value.isActive === true,
		strictProxy: formData.value.strictProxy === true,
	};

	if (!payload.name || !payload.proxyUrl) return;

	saving.value = true;
	const id = editingProxyPool.value?.id;
	const saved = await attempt("Could not save the proxy pool.", () =>
		id ? put(`/api/proxy-pools/${id}`, payload) : post("/api/proxy-pools", payload),
	);
	saving.value = false;
	if (!saved) return;
	closeFormModal();
	await fetchProxyPools();
	notify.success(id ? "Proxy pool updated." : "Proxy pool created.");
}

function boundCount(error: unknown): number | null {
	const { status, data } = error as { status?: number; data?: { boundConnectionCount?: number } };
	return status === 409 ? data?.boundConnectionCount || 1 : null;
}

async function handleDelete(proxyPool: ProxyPool) {
	const confirmed = await confirmAction({
		title: "Delete proxy pool",
		message: `Delete proxy pool "${proxyPool.name}"?`,
		confirmText: "Delete",
	});
	if (!confirmed) return;
	try {
		await del(`/api/proxy-pools/${proxyPool.id}`);
		proxyPools.value = proxyPools.value.filter((item) => item.id !== proxyPool.id);
		notify.success("Proxy pool deleted.");
	} catch (error) {
		const bound = boundCount(error);
		if (bound) notify.warning(`${bound} ${bound === 1 ? "connection still uses" : "connections still use"} this pool.`);
		else notify.error(`Could not delete the proxy pool. ${(error as Error).message}`);
	}
}

async function handleTest(proxyPoolId: string | number) {
	testingId.value = proxyPoolId;
	await attempt("Could not test the proxy.", async () => {
		const result = (await post(`/api/proxy-pools/${proxyPoolId}/test`, {}, { timeoutMs: PROXY_TEST_TIMEOUT_MS })) as {
			ok?: boolean;
			error?: string;
		};
		if (result.ok) notify.success("The proxy works.");
		else notify.error(`The proxy did not respond. ${result.error ?? ""}`.trim());
	});
	testingId.value = null;
	await fetchProxyPools();
}

async function handleToggleActive(pool: ProxyPool) {
	const isActive = !pool.isActive;
	const saved = await attempt("Could not update the proxy pool.", () =>
		put(`/api/proxy-pools/${pool.id}`, { isActive }),
	);
	if (saved)
		proxyPools.value = proxyPools.value.map((p) => (p.id === pool.id ? { ...p, isActive } : p));
}

/** Send one change per pool. Returns the pools that failed, with their errors. */
async function changeEach(ids: Array<string | number>, change: (id: string | number) => Promise<unknown>) {
	bulkBusy.value = true;
	const failures: unknown[] = [];
	for (const id of ids) {
		try {
			await change(id);
		} catch (error) {
			failures.push(error);
		}
	}
	await fetchProxyPools();
	bulkBusy.value = false;
	return failures;
}

function reportEach(verb: string, total: number, failures: unknown[]) {
	const bound = failures.filter((error) => boundCount(error)).length;
	const failed = failures.length - bound;
	const parts = [`${verb} ${total - failures.length} of ${total} proxy pools.`];
	if (bound) parts.push(`${bound} still in use.`);
	if (failed) parts.push(`${failed} failed.`);
	if (failures.length) notify.warning(parts.join(" "));
	else notify.success(parts.join(" "));
}

const visiblePools = computed(() =>
	filterProxyPools(proxyPools.value, statusFilter.value),
);

// Selection is reconciled against the visible rows, so a hidden pool is never
// a bulk target and a stale id left over from a delete drops out on its own.
const selectedVisibleIds = computed(() =>
	getVisibleProxyPoolSelection(visiblePools.value, selectedIds.value),
);

const allSelected = computed(
	() =>
		visiblePools.value.length > 0 &&
		selectedVisibleIds.value.length === visiblePools.value.length,
);

function toggleSelect(id: string | number, checked: boolean, shiftKey: boolean) {
	selectedIds.value = updateProxyPoolSelection(visiblePools.value, selectedIds.value, {
		id,
		anchorId: selectionAnchor.value,
		checked,
		shiftKey,
	});
	selectionAnchor.value = id;
}

function toggleSelectAll() {
	selectedIds.value = allSelected.value
		? []
		: visiblePools.value.map((p) => p.id);
	selectionAnchor.value = null;
}

function clearSelection() {
	selectedIds.value = [];
	selectionAnchor.value = null;
}

function setStatusFilter(next: "all" | "enabled" | "disabled") {
	statusFilter.value = next;
	clearSelection();
}

async function bulkSetActive(isActive: boolean, ids = selectedVisibleIds.value) {
	if (ids.length === 0) return;
	const failures = await changeEach(ids, (id) => put(`/api/proxy-pools/${id}`, { isActive }));
	reportEach(isActive ? "Enabled" : "Disabled", ids.length, failures);
}

async function bulkDelete() {
	if (selectedVisibleIds.value.length === 0) return;
	const confirmed = await confirmAction({
		title: "Delete proxy pools",
		message: `Delete ${selectedVisibleIds.value.length} proxy pools?`,
		confirmText: "Delete",
	});
	if (!confirmed) return;
	// Read again after the dialog: the list can change while it is open.
	const ids = getVisibleProxyPoolSelection(visiblePools.value, selectedIds.value);
	const failures = await changeEach(ids, (id) => del(`/api/proxy-pools/${id}`));
	clearSelection();
	reportEach("Deleted", ids.length, failures);
}

async function handleHealthCheck() {
	const targets =
		selectedVisibleIds.value.length > 0
			? visiblePools.value.filter((p) => selectedVisibleIds.value.includes(p.id))
			: visiblePools.value;
	if (targets.length === 0) return;
	healthChecking.value = true;
	healthProgress.value = { current: 0, total: targets.length };
	let alive = 0;
	const deadIds: Array<string | number> = [];
	let done = 0;
	const queue = [...targets];

	const worker = async () => {
		while (queue.length > 0) {
			const pool = queue.shift();
			if (!pool) break;
			try {
				const result = (await post(`/api/proxy-pools/${pool.id}/test`, {}, { timeoutMs: PROXY_TEST_TIMEOUT_MS })) as { ok?: boolean };
				if (result.ok) alive += 1;
				else deadIds.push(pool.id);
			} catch {
				deadIds.push(pool.id);
			} finally {
				done += 1;
				healthProgress.value = { current: done, total: targets.length };
			}
		}
	};

	await Promise.all(
		Array.from({ length: Math.min(HEALTH_CHECK_CONCURRENCY, targets.length) }, worker),
	);
	await fetchProxyPools();
	healthChecking.value = false;
	healthProgress.value = { current: 0, total: 0 };

	if (deadIds.length === 0) {
		notify.success(`All ${alive} proxies responded.`);
		return;
	}
	const confirmed = await confirmAction({
		title: "Disable proxies",
		message: `${alive} responded and ${deadIds.length} did not. Disable the ${deadIds.length} that did not?`,
		confirmText: "Disable",
	});
	if (confirmed) await bulkSetActive(false, deadIds);
}

// Cleanup selectedIds when pools change
watch(proxyPools, () => {
	selectedIds.value = selectedIds.value.filter((id) =>
		proxyPools.value.some((p) => p.id === id),
	);
});

function openBatchImportModal() {
	batchImportText.value = "";
	showBatchImportModal.value = true;
}

function closeBatchImportModal() {
	if (importing.value) return;
	showBatchImportModal.value = false;
}

function openRelay(relay: Relay) {
	showRelayMenu.value = false;
	deployingRelay.value = relay;
}

function handleRelayDeployed() {
	deployingRelay.value = null;
	void fetchProxyPools();
}

function parseProxyLine(line: string): { proxyUrl: string; name: string } | null {
	const trimmed = line.trim();
	if (!trimmed) return null;

	if (trimmed.includes("://")) {
		const parsed = new URL(trimmed);
		const hostLabel = parsed.port
			? `${parsed.hostname}:${parsed.port}`
			: parsed.hostname;
		return {
			proxyUrl: parsed.toString(),
			name: `Imported ${hostLabel}`,
		};
	}

	const parts = trimmed.split(":");
	if (parts.length === 4) {
		const [host, port, username, password] = parts;
		if (!host || !port || !username || !password) {
			throw new Error("Invalid host:port:user:pass format");
		}

		const proxyUrl = `http://${encodeURIComponent(username)}:${encodeURIComponent(password)}@${host}:${port}`;
		const parsed = new URL(proxyUrl);
		return {
			proxyUrl: parsed.toString(),
			name: `Imported ${host}:${port}`,
		};
	}

	throw new Error("Unsupported format");
}

async function handleBatchImport() {
	const lines = batchImportText.value
		.split(/\r?\n/)
		.map((line) => line.trim())
		.filter(Boolean);

	if (lines.length === 0) {
		notify.warning("Paste at least one proxy.");
		return;
	}

	const parsedEntries: Array<{
		proxyUrl: string;
		name: string;
		lineNumber: number;
	}> = [];
	const invalidLines: string[] = [];

	lines.forEach((line, index) => {
		try {
			const parsed = parseProxyLine(line);
			if (parsed) {
				parsedEntries.push({
					...parsed,
					lineNumber: index + 1,
				});
			}
		} catch (error) {
			invalidLines.push(`Line ${index + 1}: ${(error as Error).message}`);
		}
	});

	if (invalidLines.length > 0) {
		notify.error(`These lines are not valid:\n${invalidLines.join("\n")}`);
		return;
	}

	importing.value = true;
	try {
		const existingKeys = new Set(
			proxyPools.value.map(
				(pool) =>
					`${(pool.proxyUrl || "").trim()}|||${(pool.noProxy || "").trim()}`,
			),
		);

		let created = 0;
		let skipped = 0;
		let failed = 0;

		for (const entry of parsedEntries) {
			const dedupeKey = `${entry.proxyUrl}|||`;
			if (existingKeys.has(dedupeKey)) {
				skipped += 1;
				continue;
			}

			try {
				await post("/api/proxy-pools", {
					name: entry.name,
					proxyUrl: entry.proxyUrl,
					noProxy: "",
					isActive: true,
				});
				created += 1;
				existingKeys.add(dedupeKey);
			} catch {
				failed += 1;
			}
		}

		await fetchProxyPools();
		showBatchImportModal.value = false;
		const summary = `Added ${created}, skipped ${skipped} already listed, ${failed} failed.`;
		if (failed) notify.warning(summary);
		else notify.success(summary);
	} finally {
		importing.value = false;
	}
}

const activeCount = computed(
	() => proxyPools.value.filter((pool) => pool.isActive === true).length,
);

</script>

<template>
  <div
    v-if="loading"
    class="mx-auto flex w-full max-w-5xl flex-col gap-4 px-1 sm:gap-6 sm:px-0"
  >
    <CardSkeleton />
    <CardSkeleton />
  </div>

  <div
    v-else
    class="mx-auto flex w-full max-w-5xl flex-col gap-4 px-1 sm:gap-6 sm:px-0"
  >
    <div class="flex justify-end">
      <div class="grid w-full grid-cols-1 gap-2 sm:flex sm:w-auto sm:items-center">
        <div ref="relayMenuRef" class="relative">
          <Button
            size="sm"
            variant="secondary"
            icon="rocket_launch"
            :aria-expanded="showRelayMenu"
            @click="showRelayMenu = !showRelayMenu"
          >
            Deploy Relay
            <AppIcon :name="showRelayMenu ? 'expand_less' : 'expand_more'" class="ml-1 text-[18px]" />
          </Button>

          <div
            v-if="showRelayMenu"
            class="absolute left-0 top-full z-50 mt-1 w-48 rounded-xl border border-black/10 bg-white p-1 shadow-xl dark:border-white/10 dark:bg-zinc-900 sm:left-auto sm:right-0"
          >
            <button
              v-for="relay in RELAYS"
              :key="relay.id"
              type="button"
              class="flex w-full items-center gap-2 rounded-lg px-3 py-2 text-sm text-text-main transition-colors hover:bg-black/5 dark:hover:bg-white/5"
              @click="openRelay(relay)"
            >
              <AppIcon :name="relay.icon" :class="['text-[20px]', relay.iconClass]" />
              {{ relay.name }}
            </button>
          </div>
        </div>

        <Button size="sm" variant="secondary" icon="upload" @click="openBatchImportModal">
          Batch Import
        </Button>
        <Button size="sm" icon="add" @click="openCreateModal">Add Proxy Pool</Button>
      </div>
    </div>

    <Card>
      <div class="mb-4 flex flex-wrap items-center gap-2">
        <label class="flex items-center gap-2 text-xs text-text-muted">
          Status
          <select
            id="proxy-pool-status-filter"
            :value="statusFilter"
            :disabled="bulkBusy || healthChecking"
            class="rounded-lg border border-border bg-surface px-2 py-1.5 text-sm text-text-main"
            @change="setStatusFilter(($event.target as HTMLSelectElement).value as 'all' | 'enabled' | 'disabled')"
          >
            <option value="all">All</option>
            <option value="enabled">Enabled</option>
            <option value="disabled">Disabled</option>
          </select>
        </label>
        <label
          v-if="visiblePools.length > 0"
          class="flex items-center gap-1.5 text-xs text-text-muted cursor-pointer"
        >
          <input
            type="checkbox"
            :checked="allSelected"
            :disabled="bulkBusy || healthChecking"
            class="size-4 rounded border-black/20 dark:border-white/20"
            @change="toggleSelectAll"
          />
          {{ allSelected ? "Unselect visible" : "Select all visible" }}
        </label>
        <Badge variant="default">Total: {{ proxyPools.length }}</Badge>
        <Badge variant="success">Active: {{ activeCount }}</Badge>
        <span class="text-xs text-text-muted">Showing {{ visiblePools.length }} · Shift+click to select a range</span>
      </div>

      <div
        v-if="selectedVisibleIds.length > 0 || healthChecking"
        class="mb-4 flex flex-wrap items-center gap-2 rounded-lg border border-primary/30 bg-primary/5 px-3 py-2"
      >
        <AppIcon name="checklist" class="text-[18px] text-primary" />
        <span class="text-xs font-medium text-primary">
          {{ selectedVisibleIds.length > 0 ? `${selectedVisibleIds.length} selected` : "Visible pools" }}
        </span>
        <div class="ml-auto flex flex-wrap items-center gap-2">
          <Button
            size="sm"
            :icon="healthChecking ? 'progress_activity' : 'health_and_safety'"
            :disabled="healthChecking || bulkBusy || visiblePools.length === 0"
            @click="handleHealthCheck"
          >
            {{ healthChecking ? `Checking ${healthProgress.current}/${healthProgress.total}` : "Health Check" }}
          </Button>
          <template v-if="selectedVisibleIds.length > 0">
            <Button
              size="sm"
              variant="secondary"
              icon="toggle_on"
              :disabled="bulkBusy || healthChecking"
              @click="bulkSetActive(true)"
            >
              Activate
            </Button>
            <Button
              size="sm"
              variant="secondary"
              icon="toggle_off"
              :disabled="bulkBusy || healthChecking"
              @click="bulkSetActive(false)"
            >
              Deactivate
            </Button>
            <Button
              size="sm"
              variant="secondary"
              icon="delete"
              :disabled="bulkBusy || healthChecking"
              @click="bulkDelete"
            >
              Delete
            </Button>
            <Button
              size="sm"
              variant="ghost"
              :disabled="bulkBusy || healthChecking"
              @click="clearSelection"
            >
              Clear
            </Button>
          </template>
        </div>
      </div>

      <div v-if="proxyPools.length === 0" class="text-center py-10">
        <p class="text-text-main font-medium mb-1">No proxy pool entries yet</p>
        <p class="text-sm text-text-muted mb-4">
          Create a proxy pool entry, then assign it to connections.
        </p>
        <Button icon="add" @click="openCreateModal">Add Proxy Pool</Button>
      </div>
      <div v-else-if="visiblePools.length === 0" class="text-center py-10">
        <p class="text-sm text-text-muted">No proxy pools match this status.</p>
      </div>
      <div v-else class="flex flex-col divide-y divide-black/4 dark:divide-white/5">
        <div
          v-for="pool in visiblePools"
          :key="pool.id"
          class="flex flex-col gap-3 py-3 sm:flex-row sm:items-center sm:justify-between"
        >
          <div class="flex items-start gap-3 min-w-0 flex-1">
            <input
              type="checkbox"
              :checked="selectedIds.includes(pool.id)"
              :aria-label="`Select ${pool.name}`"
              :disabled="bulkBusy || healthChecking"
              class="mt-1 size-4 shrink-0 rounded border-black/20 dark:border-white/20"
              @click="toggleSelect(pool.id, ($event.target as HTMLInputElement).checked, $event.shiftKey)"
            />
            <div class="min-w-0 flex-1">
              <div class="flex items-center gap-2 flex-wrap">
                <p class="min-w-0 max-w-full truncate text-sm font-medium sm:max-w-[18rem]">{{ pool.name }}</p>
                <Badge :variant="getStatusVariant(pool.testStatus)" size="sm" dot>
                  {{ pool.testStatus || "unknown" }}
                </Badge>
                <Badge :variant="pool.isActive ? 'success' : 'default'" size="sm">
                  {{ pool.isActive ? "active" : "inactive" }}
                </Badge>
                <Badge v-if="RELAYS.some((relay) => relay.id === pool.type)" variant="default" size="sm">{{ pool.type }} relay</Badge>
                <Badge variant="default" size="sm">
                  {{ pool.boundConnectionCount || 0 }} bound
                </Badge>
              </div>
              <p class="text-xs text-text-muted truncate mt-1">{{ pool.proxyUrl }}</p>
              <p v-if="pool.noProxy" class="text-xs text-text-muted truncate">
                No proxy: {{ pool.noProxy }}
              </p>
              <p class="text-[11px] text-text-muted mt-1">
                Last tested: {{ formatDateTime(pool.lastTestedAt) }}
                {{ pool.lastError ? ` · ${pool.lastError}` : "" }}
              </p>
            </div>
          </div>

          <div class="flex items-center justify-end gap-1">
            <Toggle :aria-label="`Use ${pool.name}`"
              size="sm"
              :model-value="pool.isActive === true"
              :title="pool.isActive ? 'Disable' : 'Enable'"
              @update:model-value="handleToggleActive(pool)"
            />
            <button
              type="button"
              class="p-2 rounded hover:bg-black/5 dark:hover:bg-white/5 text-text-muted hover:text-primary"
              :aria-label="`Test ${pool.name}`"
              title="Test proxy"
              :disabled="testingId === pool.id"
              @click="handleTest(pool.id)"
            >
              <AppIcon
                :name="testingId === pool.id ? 'progress_activity' : 'science'"
                class="text-[18px]"
                :style="testingId === pool.id ? { animation: 'spin 1s linear infinite' } : undefined"
              />
            </button>
            <button
              type="button"
              class="p-2 rounded hover:bg-black/5 dark:hover:bg-white/5 text-text-muted hover:text-primary"
              :aria-label="`Edit ${pool.name}`"
              title="Edit"
              @click="openEditModal(pool)"
            >
              <AppIcon name="edit" class="text-[18px]" />
            </button>
            <button
              type="button"
              class="p-2 rounded hover:bg-red-500/10 text-red-500"
              :aria-label="`Delete ${pool.name}`"
              title="Delete"
              @click="handleDelete(pool)"
            >
              <AppIcon name="delete" class="text-[18px]" />
            </button>
          </div>
        </div>
      </div>
    </Card>

    <Modal
      :is-open="showBatchImportModal"
      title="Batch Import Proxies"
      @close="closeBatchImportModal"
    >
      <div class="flex flex-col gap-4">
        <div>
          <label for="batch-import-text" class="text-sm font-medium text-text-main mb-1 block">Paste Proxy List (One per line)</label>
          <textarea
            id="batch-import-text"
            :value="batchImportText"
            placeholder="http://user:pass@127.0.0.1:7897
127.0.0.1:7897:user:pass"
            class="w-full min-h-45 py-2 px-3 text-sm text-text-main bg-white dark:bg-white/5 border border-black/10 dark:border-white/10 rounded-md focus:ring-1 focus:ring-primary/30 focus:border-primary/50 focus:outline-none transition-all"
            @input="batchImportText = ($event.target as HTMLTextAreaElement).value"
          />
          <p class="text-xs text-text-muted mt-1">
            Supported formats: protocol://user:pass@host:port, host:port:user:pass
          </p>
        </div>

        <div class="grid grid-cols-1 gap-2 sm:grid-cols-2">
          <Button full-width :disabled="!batchImportText.trim() || importing" @click="handleBatchImport">
            {{ importing ? "Importing..." : "Import" }}
          </Button>
          <Button full-width variant="ghost" :disabled="importing" @click="closeBatchImportModal">
            Cancel
          </Button>
        </div>
      </div>
    </Modal>

    <RelayDeployModal
      v-if="deployingRelay"
      :key="deployingRelay.id"
      :relay="deployingRelay"
      @close="deployingRelay = null"
      @deployed="handleRelayDeployed"
    />

    <Modal
      :is-open="showFormModal"
      :title="editingProxyPool ? 'Edit Proxy Pool' : 'Add Proxy Pool'"
      @close="closeFormModal"
    >
      <div class="flex flex-col gap-4">
        <Input
          v-model="formData.name"
          label="Name"
          placeholder="Office Proxy"
        />
        <Input
          v-model="formData.proxyUrl"
          label="Proxy URL"
          placeholder="http://127.0.0.1:7897"
        />
        <Input
          v-model="formData.noProxy"
          label="No Proxy"
          placeholder="localhost,127.0.0.1,.internal"
          hint="Comma-separated hosts/domains to bypass proxy"
        />

        <div class="flex flex-col gap-3 rounded-lg border border-border/50 p-3 sm:flex-row sm:items-center sm:justify-between">
          <div>
            <p class="font-medium text-sm">Active</p>
            <p class="text-xs text-text-muted">Inactive pools are never used.</p>
          </div>
          <Toggle aria-label="Active" v-model="formData.isActive" :disabled="saving" />
        </div>

        <div class="flex flex-col gap-3 rounded-lg border border-border/50 p-3 sm:flex-row sm:items-center sm:justify-between">
          <div>
            <p class="font-medium text-sm">Strict Proxy</p>
            <p class="text-xs text-text-muted">Fail the request when the proxy is unreachable, instead of connecting directly.</p>
          </div>
          <Toggle aria-label="Strict proxy" v-model="formData.strictProxy" :disabled="saving" />
        </div>

        <div class="grid grid-cols-1 gap-2 sm:grid-cols-2">
          <Button
            full-width
            :disabled="!formData.name.trim() || !formData.proxyUrl.trim() || saving"
            @click="handleSave"
          >
            {{ saving ? "Saving..." : "Save" }}
          </Button>
          <Button full-width variant="ghost" :disabled="saving" @click="closeFormModal">
            Cancel
          </Button>
        </div>
      </div>
    </Modal>

  </div>
</template>
