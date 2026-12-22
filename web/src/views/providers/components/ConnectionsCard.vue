<script setup lang="ts">
import { onMounted, ref, useId, watch } from "vue";
import EditConnectionModal from "@/components/EditConnectionModal.vue";
import Button from "@/components/ui/UiButton.vue";
import Card from "@/components/ui/UiCard.vue";
import Toggle from "@/components/ui/UiToggle.vue";
import { useProviderConnections } from "@/hooks/useProviderConnections";
import { confirmAction } from "@/utils/confirm";
import AddApiKeyModal from "./AddApiKeyModal.vue";
import ConnectionRow from "./ConnectionRow.vue";

const props = withDefaults(
	defineProps<{
		providerId: string;
		isOAuth?: boolean;
	}>(),
	{ isOAuth: false },
);

const {
	connections,
	proxyPools,
	loading,
	roundRobin,
	stickyLimit,
	load,
	addConnection,
	updateConnection,
	removeConnections,
	moveUp,
	setRoundRobin,
	setStickyLimit,
} = useProviderConnections(() => props.providerId);

const showAddModal = ref(false);
const addError = ref("");
const editing = ref<Record<string, any> | null>(null);
const stickyLimitId = useId();

onMounted(load);
watch(
	() => props.providerId,
	() => {
		loading.value = true;
		void load();
	},
);

function openAddModal() {
	addError.value = "";
	showAddModal.value = true;
}

async function handleAdd(data: Record<string, any>) {
	addError.value = "";
	try {
		await addConnection(data);
		showAddModal.value = false;
	} catch (error) {
		addError.value = (error as Error).message;
	}
}

async function handleDelete(id: string) {
	const confirmed = await confirmAction({
		title: "Delete connection",
		message: "Delete this connection?",
		confirmText: "Delete",
	});
	if (confirmed) await removeConnections([id]);
}

async function handleEdit(change: Record<string, any>) {
	if (editing.value && (await updateConnection(editing.value.id, change)))
		editing.value = null;
}
</script>

<template>
  <Card v-if="loading">
    <div class="h-20 animate-pulse bg-black/5 rounded-lg" />
  </Card>

  <template v-else>
    <Card>
      <div class="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between mb-4">
        <h2 class="text-lg font-semibold">Connections</h2>
        <div class="flex flex-wrap items-center gap-2">
          <span class="text-xs text-text-muted font-medium">Round Robin</span>
          <Toggle aria-label="Round-robin account selection"
            :model-value="roundRobin"
            @update:model-value="setRoundRobin"
          />
          <div
            v-if="roundRobin"
            class="flex flex-wrap items-center gap-1.5"
          >
            <label :for="stickyLimitId" class="text-xs text-text-muted">Sticky:</label>
            <input
              :id="stickyLimitId"
              type="number"
              min="1"
              :value="stickyLimit"
              class="w-16 px-2 py-1 text-xs border border-border rounded-md bg-surface focus:outline-none focus:border-primary"
              @change="setStickyLimit(($event.target as HTMLInputElement).value)"
            />
          </div>
        </div>
      </div>

      <div
        v-if="connections.length === 0"
        class="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between"
      >
        <p class="text-sm text-text-muted">No connections yet</p>
        <Button size="sm" icon="add" @click="openAddModal">Add Connection</Button>
      </div>
      <template v-else>
        <div class="flex flex-col divide-y divide-black/3 dark:divide-white/3 max-h-125 overflow-y-auto pr-1">
          <ConnectionRow
            v-for="(conn, idx) in connections"
            :key="conn.id"
            :connection="conn"
            :proxy-pools="proxyPools"
            :is-o-auth="props.isOAuth"
            :is-first="idx === 0"
            :is-last="idx === connections.length - 1"
            @move-up="moveUp(idx)"
            @move-down="moveUp(idx + 1)"
            @toggle-active="(isActive: boolean) => updateConnection(conn.id, { isActive })"
            @update-proxy="(proxyPoolId: string | null) => updateConnection(conn.id, { proxyPoolId })"
            @edit="editing = conn"
            @delete="handleDelete(conn.id)"
          />
        </div>
        <div class="mt-4 flex justify-stretch sm:justify-start">
          <Button size="sm" icon="add" @click="openAddModal">Add</Button>
        </div>
      </template>
    </Card>

    <AddApiKeyModal
      :is-open="showAddModal"
      :provider="providerId"
      :proxy-pools="proxyPools"
      :error="addError"
      :existing-names="connections.map((c) => c.name).filter(Boolean)"
      @save="handleAdd"
      @bulk-done="load"
      @close="showAddModal = false"
    />
    <EditConnectionModal
      :is-open="!!editing"
      :connection="editing"
      :proxy-pools="proxyPools"
      @save="handleEdit"
      @close="editing = null"
    />
  </template>
</template>
