<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from "vue";

import CardSkeleton from "@/components/ui/CardSkeleton.vue";
import Badge from "@/components/ui/UiBadge.vue";
import Button from "@/components/ui/UiButton.vue";
import Card from "@/components/ui/UiCard.vue";
import Input from "@/components/ui/UiInput.vue";
import Modal from "@/components/ui/UiModal.vue";
import Toggle from "@/components/ui/UiToggle.vue";
import { useCopyToClipboard } from "@/hooks/useCopyToClipboard";
import { useSettingsStore } from "@/stores/settings";
import { del, get, post, put } from "@/utils/api";
import { attempt } from "@/utils/attempt";
import { confirmAction } from "@/utils/confirm";
import { maskKey } from "@/utils/maskKey";
import { type ApiKey, blockedReason, usageText } from "./apiKeys";
import KeyAccessModal from "./components/KeyAccessModal.vue";
import KeySettingsModal from "./components/KeySettingsModal.vue";
import SecurityWarning from "./components/SecurityWarning.vue";

/** A usage bar turns to the warning colour from here on. */
const NEARLY_USED = 0.8;

const settingsStore = useSettingsStore();
const { copied, copy } = useCopyToClipboard();

const keys = ref<ApiKey[]>([]);
const loading = ref(true);
const failed = ref(false);
const creating = ref(false);
const editing = ref<ApiKey | null>(null);
const restricting = ref<ApiKey | null>(null);
const createdKey = ref<string | null>(null);
const visibleKeys = ref(new Set<string>());

const requireApiKey = computed(() => settingsStore.settings?.requireApiKey === true);
const savingRequirement = ref(false);
const isRemoteHost = !["localhost", "127.0.0.1", "[::1]"].includes(window.location.hostname);
const baseUrl = `${window.location.origin}/v1`;
const requests = new AbortController();
const { signal } = requests;

async function fetchKeys(): Promise<ApiKey[]> {
	const data = await get("/api/keys", { signal, cache: "no-store" }) as { keys?: ApiKey[] } | null;
	if (!Array.isArray(data?.keys)) throw new Error("Invalid key list");
	return data.keys;
}

async function loadKeys(provision = false) {
	failed.value = false;
	try {
		let existing = await fetchKeys();
		// Only on a confirmed empty first load, never after a failed read.
		if (provision && existing.length === 0 && !signal.aborted) {
			await post("/api/keys", { name: "Default key" }, { signal });
			existing = await fetchKeys();
		}
		keys.value = existing;
	} catch {
		if (!signal.aborted) failed.value = true;
	} finally {
		loading.value = false;
	}
}

async function setRequireApiKey(value: boolean) {
	savingRequirement.value = true;
	await settingsStore.patchSettings({ requireApiKey: value });
	savingRequirement.value = false;
}

async function setActive(key: ApiKey, isActive: boolean) {
	if (!isActive) {
		const confirmed = await confirmAction({
			title: "Pause key",
			message: `Pause "${key.name}"? Clients that use it stop working until you turn it on again.`,
			confirmText: "Pause",
		});
		if (!confirmed) return;
	}
	await attempt("Could not update the key.", async () => {
		await put(`/api/keys/${encodeURIComponent(key.id)}`, { isActive }, { signal });
		key.isActive = isActive;
	});
}

async function removeKey(key: ApiKey) {
	const confirmed = await confirmAction({
		title: "Delete key",
		message: `Delete "${key.name}"? Clients that use it stop working. This cannot be undone.`,
		confirmText: "Delete",
	});
	if (!confirmed) return;
	await attempt("Could not delete the key.", async () => {
		await del(`/api/keys/${encodeURIComponent(key.id)}`, { signal });
		keys.value = keys.value.filter(({ id }) => id !== key.id);
	});
}

function onCreated(key: string) {
	creating.value = false;
	createdKey.value = key;
	loadKeys();
}

function onSaved() {
	editing.value = null;
	restricting.value = null;
	loadKeys();
}

function toggleVisible(id: string) {
	if (!visibleKeys.value.delete(id)) visibleKeys.value.add(id);
}

function shortDate(iso: string): string {
	return new Date(iso).toLocaleDateString(undefined, { dateStyle: "medium" });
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
          :icon="copied === 'base-url' ? 'check' : 'content_copy'"
          aria-label="Copy API base URL"
          @click="copy(baseUrl, 'base-url')"
        >
          <span class="hidden sm:inline">{{ copied === "base-url" ? "Copied" : "Copy" }}</span>
        </Button>
      </div>
    </Card>

    <Card id="require-api-key">
      <div class="flex items-center justify-between gap-2">
        <h2 class="font-semibold">API keys</h2>
        <Button icon="add" :disabled="loading || failed" @click="creating = true">Create key</Button>
      </div>
      <div class="my-4 flex items-center justify-between gap-4 border-b border-border pb-4">
        <div>
          <p class="text-sm font-medium">Require API key</p>
          <p class="mt-1 text-sm text-text-muted">Reject requests without a valid key.</p>
        </div>
        <Toggle v-if="settingsStore.settings" aria-label="Require API key" :disabled="savingRequirement" :model-value="requireApiKey" @update:model-value="setRequireApiKey" />
        <Button v-else-if="settingsStore.error" variant="outline" @click="settingsStore.fetchSettings()">Retry</Button>
      </div>
      <div v-if="settingsStore.settings && isRemoteHost && !requireApiKey" class="mb-4 -mt-2">
        <SecurityWarning message="Anyone who can reach this address can use your providers." />
      </div>

      <CardSkeleton v-if="loading" />
      <div v-else-if="failed" role="alert" class="flex flex-wrap items-center justify-between gap-3 text-sm text-danger">
        Could not load the API keys.
        <Button variant="outline" @click="loadKeys()">Retry</Button>
      </div>
      <p v-else-if="!keys.length" class="py-5 text-center text-sm text-text-muted">No API keys yet.</p>
      <ul v-else class="divide-y divide-border">
        <li
          v-for="apiKey in keys"
          :key="apiKey.id"
          class="flex flex-col gap-3 py-4 first:pt-0 last:pb-0 md:flex-row md:items-center md:justify-between md:gap-6"
        >
          <div class="min-w-0 flex-1">
            <div class="flex flex-wrap items-center gap-x-3 gap-y-1">
              <h3 class="wrap-anywhere text-sm font-semibold">{{ apiKey.name }}</h3>
              <Badge v-if="blockedReason(apiKey)" size="sm" :variant="apiKey.isActive ? 'error' : 'default'">{{ blockedReason(apiKey) }}</Badge>
              <span class="text-xs text-text-muted">
                Created {{ shortDate(apiKey.createdAt) }}<template v-if="apiKey.expiresAt && !apiKey.limitStatus?.expired">, expires {{ shortDate(apiKey.expiresAt) }}</template>
              </span>
            </div>
            <p v-if="apiKey.note" class="mt-0.5 wrap-anywhere text-sm text-text-muted">{{ apiKey.note }}</p>
            <div class="mt-1 flex items-center gap-1">
              <code class="mr-2 min-w-0 select-all wrap-anywhere text-xs text-text-muted sm:text-sm">{{ visibleKeys.has(apiKey.id) ? apiKey.key : maskKey(apiKey.key) }}</code>
              <button
                type="button"
                class="size-9 shrink-0 rounded-md text-text-muted hover:bg-surface-2"
                :aria-label="(visibleKeys.has(apiKey.id) ? 'Hide key ' : 'Show key ') + apiKey.name"
                @click="toggleVisible(apiKey.id)"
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
            <div v-if="apiKey.limitStatus?.limit" class="mt-1 max-w-sm">
              <progress
                class="key-usage"
                :class="(apiKey.limitStatus.ratio ?? 0) >= NEARLY_USED ? 'text-warning' : 'text-primary'"
                :value="Math.min(apiKey.limitStatus.ratio ?? 0, 1)"
                max="1"
                :aria-label="`Usage of ${apiKey.name}`"
              />
              <p class="text-xs text-text-muted">
                {{ usageText(apiKey.limitStatus) }}<template v-if="apiKey.limitStatus.resetsAt">, starts again {{ shortDate(apiKey.limitStatus.resetsAt) }}</template>
              </p>
            </div>
          </div>
          <div class="flex shrink-0 flex-wrap items-center gap-2">
            <Button variant="outline" size="sm" :aria-label="`Models for ${apiKey.name}`" @click="restricting = apiKey">
              {{ apiKey.access.restricted ? `Models (${apiKey.access.allow.length})` : "All models" }}
            </Button>
            <Button variant="outline" size="sm" :aria-label="`Edit ${apiKey.name}`" @click="editing = apiKey">Edit</Button>
            <Toggle
              class="ml-auto"
              :aria-label="`${apiKey.name} is active`"
              :model-value="apiKey.isActive"
              @update:model-value="setActive(apiKey, $event)"
            />
            <button
              type="button"
              :aria-label="`Delete key ${apiKey.name}`"
              title="Delete key"
              class="size-9 shrink-0 rounded-md text-text-muted hover:bg-red-500/10 hover:text-danger"
              @click="removeKey(apiKey)"
            >
              <AppIcon name="delete" class="text-lg" />
            </button>
          </div>
        </li>
      </ul>
    </Card>

    <KeySettingsModal
      v-if="creating || editing"
      :api-key="editing"
      @close="creating = false; editing = null"
      @created="onCreated"
      @saved="onSaved"
    />
    <KeyAccessModal v-if="restricting" :api-key="restricting" @close="restricting = null" @saved="onSaved" />

    <Modal :is-open="!!createdKey" title="API key created" @close="createdKey = null">
      <div class="flex flex-col gap-4">
        <p class="text-sm text-text-muted">Paste this key into your client. You can copy it again from the list at any time.</p>
        <div class="flex gap-2">
          <Input aria-label="New API key" :model-value="createdKey || ''" readonly class-name="flex-1 font-mono text-sm" />
          <Button
            variant="secondary"
            :icon="copied === 'created' ? 'check' : 'content_copy'"
            @click="copy(createdKey || '', 'created')"
          >
            {{ copied === "created" ? "Copied" : "Copy" }}
          </Button>
        </div>
        <Button full-width @click="createdKey = null">Done</Button>
      </div>
    </Modal>
  </div>
</template>

<style scoped>
.key-usage {
	display: block;
	width: 100%;
	height: 0.375rem;
	margin-bottom: 0.25rem;
	overflow: hidden;
	border: 0;
	border-radius: 999px;
	background: var(--color-surface-3);
	appearance: none;
}
.key-usage::-webkit-progress-bar {
	background: var(--color-surface-3);
}
.key-usage::-webkit-progress-value {
	background: currentColor;
}
.key-usage::-moz-progress-bar {
	background: currentColor;
}
</style>
