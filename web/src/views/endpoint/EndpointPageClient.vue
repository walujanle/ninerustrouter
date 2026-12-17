<script setup lang="ts">
import { computed, defineAsyncComponent, onBeforeUnmount, onMounted, ref } from "vue";
import CardSkeleton from "@/components/ui/CardSkeleton.vue";
import ConfirmModal from "@/components/ui/ConfirmModal.vue";
import Button from "@/components/ui/UiButton.vue";
import Card from "@/components/ui/UiCard.vue";
import Input from "@/components/ui/UiInput.vue";
import Modal from "@/components/ui/UiModal.vue";
import Toggle from "@/components/ui/UiToggle.vue";
import { useCopyToClipboard } from "@/hooks/useCopyToClipboard";
import { useNotificationStore } from "@/stores/notification";
import { useSettingsStore } from "@/stores/settings";
import { del, get, post, put } from "@/utils/api";
import SecurityWarning from "./components/SecurityWarning.vue";

interface KeyAccess {
	restricted: boolean;
	allow: string[];
}

interface ApiKey {
	id: string;
	name: string;
	key: string;
	createdAt: string;
	isActive?: boolean;
	machineId?: string;
	access?: KeyAccess;
}

interface ConfirmState {
	title: string;
	message: string;
	onConfirm: () => void;
}

const ModelSelectModal = defineAsyncComponent(() => import("@/components/ModelSelectModal.vue"));
const notify = useNotificationStore();
const settingsStore = useSettingsStore();
const { copied, copy } = useCopyToClipboard();

const keys = ref<ApiKey[]>([]);
const loading = ref(true);
const showAddModal = ref(false);
const newKeyName = ref("");
const createdKey = ref<string | null>(null);
const confirmState = ref<ConfirmState | null>(null);

const accessKeyId = ref<string | null>(null);
const accessAllow = ref<string[]>([]);
const showAccessPicker = ref(false);

const requireApiKey = computed(() => settingsStore.settings?.requireApiKey === true);
const updatingSettings = ref(false);
const creating = ref(false);
const failed = ref(false);
const visibleKeys = ref(new Set<string>());
const isRemoteHost = !["localhost", "127.0.0.1", "[::1]"].includes(window.location.hostname);
const baseUrl = `${window.location.origin}/v1`;
const requests = new AbortController();
const { signal } = requests;

async function fetchKeys() {
	const data = await get("/api/keys", { signal, cache: "no-store" }) as { keys?: ApiKey[] } | null;
	if (!Array.isArray(data?.keys)) throw new Error("Invalid key list");
	return data.keys;
}

async function loadKeys(provision = false) {
	failed.value = false;
	loading.value = true;
	try {
		const existing = await fetchKeys();
		// Provision only on a confirmed empty first load, never on a failed read or retry.
		if (provision && existing.length === 0 && !signal.aborted) {
			await post("/api/keys", { name: "Default Key" }, { signal });
			keys.value = await fetchKeys();
		} else {
			keys.value = existing;
		}
	} catch {
		if (!signal.aborted) failed.value = true;
	} finally {
		loading.value = false;
	}
}

async function handleRequireApiKey(value: boolean) {
	updatingSettings.value = true;
	const updated = await settingsStore.patchSettings({ requireApiKey: value });
	updatingSettings.value = false;
	if (!updated) notify.error("Could not change the API key requirement.");
}

async function handleCreateKey() {
	const name = newKeyName.value.trim();
	if (!name || creating.value) return;
	creating.value = true;
	try {
		const data = await post("/api/keys", { name }, { signal }) as { key: string };
		closeAddModal();
		createdKey.value = data.key;
		await loadKeys();
	} catch {
		if (!signal.aborted) notify.error("Could not create the key. Check the key list before retrying.");
	} finally {
		creating.value = false;
	}
}

function handleDeleteKey(id: string) {
	confirmState.value = {
		title: "Delete API Key",
		message: "Delete this API key?",
		onConfirm: async () => {
			confirmState.value = null;
			try {
				await del(`/api/keys/${encodeURIComponent(id)}`, { signal });
				keys.value = keys.value.filter((k) => k.id !== id);
				visibleKeys.value.delete(id);
			} catch {
				if (!signal.aborted) notify.error("Could not delete the API key.");
			}
		},
	};
}

async function handleToggleKey(id: string, isActive: boolean) {
	try {
		await put(`/api/keys/${encodeURIComponent(id)}`, { isActive }, { signal });
		const key = keys.value.find((k) => k.id === id);
		if (key) key.isActive = isActive;
	} catch {
		if (!signal.aborted) notify.error("Could not update the API key.");
	}
}

function handleKeyToggle(key: ApiKey, checked: boolean) {
	if (key.isActive !== false && !checked) {
		confirmState.value = {
			title: "Pause API Key",
			message: `Pause API key "${key.name}"?\n\nThis key will stop working immediately but can be resumed later.`,
			onConfirm: async () => {
				confirmState.value = null;
				handleToggleKey(key.id, checked);
			},
		};
	} else {
		handleToggleKey(key.id, checked);
	}
}

function openAccessModal(key: ApiKey) {
	accessKeyId.value = key.id;
	accessAllow.value = [...(key.access?.allow ?? [])];
	showAccessPicker.value = false;
}

function closeAccessModal() {
	accessKeyId.value = null;
	accessAllow.value = [];
	showAccessPicker.value = false;
}

function accessModelValue(model: any): string {
	return String(model?.value ?? model?.id ?? model ?? "");
}

async function saveAccess(restricted: boolean) {
	const id = accessKeyId.value;
	if (!id) return;
	const access: KeyAccess = {
		restricted,
		allow: restricted ? accessAllow.value : [],
	};
	try {
		const data = await put(`/api/keys/${encodeURIComponent(id)}`, { access }, { signal }) as { key: ApiKey };
		const key = keys.value.find((k) => k.id === id);
		if (key) key.access = data.key.access ?? access;
		closeAccessModal();
	} catch {
		if (!signal.aborted) notify.error("Could not save the access restrictions.");
	}
}

function handleAccessSelect(model: any) {
	const value = accessModelValue(model);
	if (value && !accessAllow.value.includes(value)) {
		accessAllow.value = [...accessAllow.value, value];
	}
}

function handleAccessDeselect(model: any) {
	const value = accessModelValue(model);
	accessAllow.value = accessAllow.value.filter((entry) => entry !== value);
}

function handleAccessSelectBatch(models: any[]) {
	const next = [...accessAllow.value];
	for (const model of models) {
		const value = accessModelValue(model);
		if (value && !next.includes(value)) next.push(value);
	}
	accessAllow.value = next;
}

function handleAccessDeselectBatch(models: any[]) {
	const removed = new Set(models.map(accessModelValue));
	accessAllow.value = accessAllow.value.filter((entry) => !removed.has(entry));
}

function maskKey(key: string): string {
	return key.length > 10 ? `${key.slice(0, 3)}••••••••${key.slice(-4)}` : "••••••••";
}

function toggleKeyVisibility(keyId: string) {
	if (!visibleKeys.value.delete(keyId)) visibleKeys.value.add(keyId);
}

function closeAddModal() {
	showAddModal.value = false;
	newKeyName.value = "";
}

function copyCreatedKey() {
	if (createdKey.value) copy(createdKey.value, "created_key");
}

function handleConfirm() {
	confirmState.value?.onConfirm();
}

onMounted(() => {
	loadKeys(true);
	settingsStore.fetchSettings();
});
onBeforeUnmount(() => requests.abort());
</script>

<template>
  <div class="mx-auto flex max-w-5xl flex-col gap-5">
    <Card>
      <h2 class="mb-3 font-semibold">API base URL</h2>
      <div class="flex items-center gap-2 rounded-lg border border-border bg-bg py-1 pl-3 pr-1">
        <code class="min-w-0 flex-1 select-all wrap-anywhere text-xs sm:text-sm">{{ baseUrl }}</code>
        <Button
          variant="ghost"
          class-name="shrink-0 px-2!"
          :icon="copied === 'local_url' ? 'check' : 'content_copy'"
          aria-label="Copy API base URL"
          @click="copy(baseUrl, 'local_url')"
        >
          <span class="hidden sm:inline">{{ copied === 'local_url' ? 'Copied' : 'Copy' }}</span>
        </Button>
      </div>
    </Card>

    <Card id="require-api-key">
      <div class="flex items-center justify-between gap-2">
        <h2 class="font-semibold">API keys</h2>
        <Button icon="add" :disabled="loading || failed" @click="showAddModal = true">Create key</Button>
      </div>
      <div class="my-4 flex items-center justify-between gap-4 border-b border-border pb-4">
        <div>
          <p class="text-sm font-medium">Require API key</p>
          <p class="mt-1 text-sm text-text-muted">Reject requests without a valid key.</p>
        </div>
        <Toggle v-if="settingsStore.settings" aria-label="Require API key" :disabled="updatingSettings" :model-value="requireApiKey" @update:model-value="handleRequireApiKey" />
        <Button v-else-if="settingsStore.error" variant="outline" @click="settingsStore.fetchSettings()">Retry settings</Button>
      </div>
      <div v-if="settingsStore.settings && isRemoteHost && !requireApiKey" class="mb-4 -mt-2">
        <SecurityWarning message="Endpoint is exposed without an API key." />
      </div>

      <CardSkeleton v-if="loading" />
      <div v-else-if="failed" role="alert" class="flex flex-wrap items-center justify-between gap-3 text-sm text-danger">
        Could not load API keys.
        <Button variant="outline" @click="loadKeys()">Retry</Button>
      </div>
      <p v-else-if="!keys.length" class="py-5 text-center text-sm text-text-muted">No API keys yet.</p>
      <div v-else class="divide-y divide-border">
        <div
          v-for="apiKey in keys"
          :key="apiKey.id"
          class="flex flex-col gap-3 py-4 first:pt-0 last:pb-0 md:flex-row md:items-center md:justify-between"
        >
          <div class="min-w-0">
            <div class="flex flex-wrap items-baseline gap-x-3 gap-y-1">
              <h3 class="wrap-anywhere text-sm font-semibold">{{ apiKey.name }}</h3>
              <span class="text-xs text-text-muted">Created {{ new Date(apiKey.createdAt).toLocaleDateString() }}</span>
              <span v-if="apiKey.isActive === false" class="text-xs font-medium text-text-muted">Paused</span>
            </div>
            <div class="mt-1 flex items-center gap-1">
              <code class="mr-2 min-w-0 select-all wrap-anywhere text-xs sm:text-sm text-text-muted">{{ visibleKeys.has(apiKey.id) ? apiKey.key : maskKey(apiKey.key) }}</code>
              <button
                type="button"
                class="size-9 shrink-0 rounded-md text-text-muted hover:bg-surface-2"
                :aria-label="(visibleKeys.has(apiKey.id) ? 'Hide key ' : 'Show key ') + apiKey.name"
                @click="toggleKeyVisibility(apiKey.id)"
              >
                <AppIcon :name="visibleKeys.has(apiKey.id) ? 'visibility_off' : 'visibility'" class="text-base" />
              </button>
              <button
                type="button"
                :aria-label="copied === apiKey.id ? 'Copied' : `Copy key ${apiKey.name}`"
                class="size-9 shrink-0 rounded-md text-text-muted hover:bg-surface-2"
                @click="copy(apiKey.key, apiKey.id)"
              >
                <AppIcon :name="copied === apiKey.id ? 'check' : 'content_copy'" class="text-base" />
              </button>
            </div>
          </div>
          <div class="flex shrink-0 items-center gap-3 sm:gap-5">
            <Button variant="outline" size="sm" class-name="mr-auto" @click="openAccessModal(apiKey)">
              {{ apiKey.access?.restricted ? `Edit access (${apiKey.access.allow.length})` : 'Restrict access' }}
            </Button>
            <Toggle
              :aria-label="`Active key ${apiKey.name}`"
              :model-value="apiKey.isActive ?? true"
              @update:model-value="handleKeyToggle(apiKey, $event)"
            />
            <button
              type="button"
              :aria-label="`Delete key ${apiKey.name}`"
              title="Delete API key"
              class="size-9 shrink-0 rounded-md text-text-muted hover:bg-red-500/10 hover:text-danger"
              @click="handleDeleteKey(apiKey.id)"
            >
              <AppIcon name="delete" class="text-lg" />
            </button>
          </div>
        </div>
      </div>
    </Card>

    <ModelSelectModal
      v-if="showAccessPicker"
      :is-open="showAccessPicker"
      title="Allowed models and combos"
      :active-providers="[]"
      :added-model-values="accessAllow"
      :close-on-select="false"
      size="lg"
      @close="showAccessPicker = false"
      @select="handleAccessSelect"
      @deselect="handleAccessDeselect"
      @select-batch="handleAccessSelectBatch"
      @deselect-batch="handleAccessDeselectBatch"
    />

    <Modal
      :is-open="accessKeyId !== null"
      title="Restrict API key access"
      @close="closeAccessModal"
    >
      <div class="flex flex-col gap-3">
        <p class="text-xs text-text-muted">
          A restricted key may call only the {{ accessAllow.length }} selected model(s) and
          combo(s). Matching is exact on the resolved target. An allowed combo grants access to its
          members when reached through that combo.
        </p>
        <div v-if="accessAllow.length === 0" class="rounded border border-border p-2 text-xs text-text-muted">
          Nothing selected. A restricted key with an empty list can call nothing.
        </div>
        <div class="flex flex-wrap gap-1.5">
          <span
            v-for="entry in accessAllow"
            :key="entry"
            class="flex min-w-0 wrap-anywhere items-center gap-1 rounded bg-surface border border-border px-2 py-0.5 text-xs"
          >
            {{ entry }}
            <button
              type="button"
              :aria-label="`Remove ${entry}`"
              class="text-text-muted hover:text-red-500"
              @click="accessAllow = accessAllow.filter((e) => e !== entry)"
            >
              <AppIcon name="close" class="text-[12px]" />
            </button>
          </span>
        </div>
        <Button variant="secondary" full-width @click="showAccessPicker = true">
          Choose models and combos
        </Button>
        <div class="flex flex-col gap-2 sm:flex-row">
          <Button full-width @click="saveAccess(true)">Save restriction</Button>
          <Button variant="ghost" full-width @click="saveAccess(false)">Remove restriction</Button>
        </div>
      </div>
    </Modal>

    <!-- Add Key Modal -->
    <Modal :is-open="showAddModal" title="Create API Key" @close="closeAddModal">
      <form class="flex flex-col gap-4" @submit.prevent="handleCreateKey">
        <Input v-model="newKeyName" label="Key Name" placeholder="Production Key" />
        <div class="flex gap-2">
          <Button :loading="creating" :disabled="!newKeyName.trim()" full-width type="submit">Create</Button>
          <Button variant="ghost" full-width @click="closeAddModal">Cancel</Button>
        </div>
      </form>
    </Modal>

    <!-- Created Key Modal -->
    <Modal :is-open="!!createdKey" title="API Key Created" @close="createdKey = null">
      <div class="flex flex-col gap-4">
        <div class="bg-yellow-50 dark:bg-yellow-900/20 border border-yellow-200 dark:border-yellow-800 rounded-lg p-4">
          <p class="text-sm text-yellow-800 dark:text-yellow-200 mb-2 font-medium">Save this key now!</p>
          <p class="text-sm text-yellow-700 dark:text-yellow-300">
            Store it securely and only share it with trusted clients.
          </p>
        </div>
        <div class="flex gap-2">
          <Input aria-label="Created API key" :model-value="createdKey || ''" readonly class-name="flex-1 font-mono text-sm" />
          <Button
            variant="secondary"
            :icon="copied === 'created_key' ? 'check' : 'content_copy'"
            @click="copyCreatedKey"
          >
            {{ copied === "created_key" ? "Copied!" : "Copy" }}
          </Button>
        </div>
        <Button full-width @click="createdKey = null">Done</Button>
      </div>
    </Modal>

    <!-- Confirm Modal -->
    <ConfirmModal
      :is-open="!!confirmState"
      :title="confirmState?.title || 'Confirm'"
      :message="confirmState?.message"
      variant="danger"
      @close="confirmState = null"
      @confirm="handleConfirm"
    />
  </div>
</template>
