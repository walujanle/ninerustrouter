<script setup lang="ts">
import { computed, nextTick, ref, watch } from "vue";

import Button from "@/components/ui/UiButton.vue";
import { popOverlay, pushOverlay } from "@/utils/overlayStack";
import { getRelativeTime } from "@/utils/relativeTime";
import { type ChatSession, findSessions } from "./chatSessions";

const props = defineProps<{
	/** Newest first. */
	sessions: ChatSession[];
	activeId: string;
	/** The chat that a running reply belongs to. */
	replyingId: string;
}>();
const emit = defineEmits<{ select: [id: string]; create: []; remove: [session: ChatSession] }>();
/** Below 80rem the list is a drawer. */
const open = defineModel<boolean>("open", { required: true });

const drawer = ref<HTMLElement | null>(null);
const query = ref("");
const found = computed(() => findSessions(props.sessions, query.value));

function close() {
	open.value = false;
}

watch(open, (isOpen, _, onCleanup) => {
	if (!isOpen) return;
	const trigger = document.activeElement;
	const wide = window.matchMedia("(min-width: 80rem)");
	const token = pushOverlay({ container: () => drawer.value, onEscape: close });
	wide.addEventListener("change", close);
	onCleanup(() => {
		wide.removeEventListener("change", close);
		popOverlay(token);
		if (trigger instanceof HTMLElement) trigger.focus();
	});
	void nextTick().then(() => drawer.value?.focus());
});
</script>

<template>
  <button
    v-if="open"
    type="button"
    class="fixed inset-0 z-40 bg-black/50 xl:hidden"
    tabindex="-1"
    aria-hidden="true"
    @click="close"
  />
  <aside
    ref="drawer"
    :role="open ? 'dialog' : undefined"
    :aria-modal="open || undefined"
    aria-label="Chats"
    tabindex="-1"
    class="fixed inset-y-0 left-0 z-50 w-[min(20rem,88vw)] shrink-0 flex-col border-r border-border bg-surface outline-none xl:static xl:z-auto xl:flex xl:w-64 xl:bg-transparent"
    :class="open ? 'flex' : 'hidden'"
  >
    <div class="flex flex-col gap-2 p-3">
      <div class="flex items-center justify-between xl:hidden">
        <h2 class="text-base font-semibold">Chats</h2>
        <button
          type="button"
          aria-label="Close"
          class="grid size-10 place-items-center rounded-lg text-text-muted hover:bg-surface-2 hover:text-text-main"
          @click="close"
        >
          <AppIcon name="close" class="text-[20px]" />
        </button>
      </div>
      <Button variant="outline" icon="add" full-width class-name="min-h-10" @click="emit('create')">New chat</Button>
      <div v-if="props.sessions.length" class="relative">
        <AppIcon name="search" class="pointer-events-none absolute top-1/2 left-3 -translate-y-1/2 text-[16px] text-text-muted" />
        <input
          v-model="query"
          type="search"
          aria-label="Search chats"
          placeholder="Search chats"
          class="h-10 w-full rounded-lg border border-border bg-surface pr-2 pl-9 text-base sm:text-sm"
        />
      </div>
    </div>

    <p v-if="!found.length" role="status" class="px-4 py-2 text-sm text-text-muted">
      {{ props.sessions.length ? "No chat contains this text." : "Your chats appear here. They stay in this browser." }}
    </p>
    <ul v-else class="min-h-0 flex-1 space-y-0.5 overflow-y-auto overscroll-contain px-3 pb-3">
      <li
        v-for="item in found"
        :key="item.id"
        class="group relative rounded-lg"
        :class="item.id === props.activeId ? 'bg-surface-3' : 'hover:bg-surface-3/60'"
      >
        <button
          type="button"
          :aria-current="item.id === props.activeId || undefined"
          class="block w-full rounded-lg py-2 pr-11 pl-3 text-left"
          @click="emit('select', item.id)"
        >
          <span class="line-clamp-2 text-sm wrap-anywhere text-text-main" :class="{ 'font-semibold': item.id === props.activeId }">{{ item.title }}</span>
          <span class="mt-0.5 block text-xs text-text-muted">{{ item.id === props.replyingId ? "Replying…" : getRelativeTime(item.updatedAt) }}</span>
        </button>
        <button
          v-if="item.id !== props.replyingId"
          type="button"
          :aria-label="`Delete ${item.title}`"
          title="Delete"
          class="absolute top-1 right-1 grid size-9 place-items-center rounded-lg text-text-muted hover:bg-bg hover:text-danger focus-visible:opacity-100 [@media(hover:hover)]:opacity-0 group-hover:opacity-100 group-focus-within:opacity-100"
          @click="emit('remove', item)"
        >
          <AppIcon name="delete" class="text-[16px]" />
        </button>
      </li>
    </ul>
  </aside>
</template>
