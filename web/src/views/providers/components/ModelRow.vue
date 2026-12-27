<script setup lang="ts">
import { computed } from "vue";

import CapacityBadges from "@/components/ui/CapacityBadges.vue";
import Badge from "@/components/ui/UiBadge.vue";
import IconButton from "@/components/ui/UiIconButton.vue";

const props = withDefaults(
	defineProps<{
		model: Record<string, any>;
		fullModel: string;
		copied?: string | null;
		testStatus?: "ok" | "error";
		isCustom?: boolean;
		isFree?: boolean;
		isTesting?: boolean;
		hasDisable?: boolean;
		caps?: Record<string, any> | null;
		thinkingSuffix?: string | null;
	}>(),
	{
		copied: null,
		isCustom: false,
		isFree: false,
		isTesting: false,
		hasDisable: false,
		caps: null,
		thinkingSuffix: null,
	},
);

const emit = defineEmits<{
	copy: [text: string, id: string];
	remove: [];
	test: [];
	disable: [];
}>();

// `(level)` suffix is appended to the copied/labelled name when a thinking
// level is picked.
const displayModel = computed(() =>
	props.thinkingSuffix ? `${props.fullModel}(${props.thinkingSuffix})` : props.fullModel,
);

const borderColor = computed(() =>
	props.testStatus === "ok"
		? "border-green-500/40"
		: props.testStatus === "error"
			? "border-red-500/40"
			: "border-border",
);

const iconColor = computed(() =>
	props.testStatus === "ok" ? "#22c55e" : props.testStatus === "error" ? "#ef4444" : undefined,
);

const iconName = computed(() =>
	props.testStatus === "ok" ? "check_circle" : props.testStatus === "error" ? "cancel" : "smart_toy",
);

const copyId = computed(() => `model-${props.model.id}`);
</script>

<template>
  <div :class="`flex min-w-0 items-center gap-3 rounded-lg border px-3 py-3 sm:px-4 ${borderColor}`">
    <AppIcon :name="iconName" class="shrink-0 text-base text-text-muted" :class="{ 'max-sm:hidden': !props.testStatus }" :style="iconColor ? { color: iconColor } : undefined" />
    <div class="flex min-w-0 flex-1 flex-col gap-1">
      <code class="font-mono text-xs text-text-main max-sm:wrap-anywhere sm:truncate" :title="displayModel">{{ displayModel }}</code>
      <span class="flex min-w-0 items-center gap-2">
        <span v-if="props.model.name" class="truncate text-xs text-text-muted">{{ props.model.name }}</span>
        <CapacityBadges :caps="props.caps" color-override="text-text-muted" :size="14" />
        <Badge v-if="props.isFree" variant="success" size="sm">Free</Badge>
      </span>
    </div>
    <div class="flex shrink-0 items-center gap-2">
      <IconButton
        icon="science"
        size="sm"
        :label="props.isTesting ? 'Testing model' : `Test ${props.model.name || props.model.id}`"
        :loading="props.isTesting"
        @click="emit('test')"
      />
      <IconButton
        :icon="props.copied === copyId ? 'check' : 'content_copy'"
        size="sm"
        :label="props.copied === copyId ? 'Copied' : 'Copy model id'"
        @click="emit('copy', displayModel, copyId)"
      />
      <IconButton v-if="props.isCustom" icon="close" size="sm" variant="danger" :label="`Remove ${props.model.id}`" @click="emit('remove')" />
      <IconButton v-else-if="props.hasDisable" icon="block" size="sm" variant="danger" :label="`Disable ${props.model.id}`" @click="emit('disable')" />
    </div>
  </div>
</template>
