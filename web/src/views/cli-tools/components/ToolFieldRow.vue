<script setup lang="ts">
defineProps<{ label: string }>();
</script>

<template>
  <div class="grid gap-1.5 sm:grid-cols-[10rem_minmax(0,1fr)] sm:items-center sm:gap-4">
    <span class="text-sm font-medium text-text-main">{{ label }}</span>
    <div class="flex min-w-0 flex-wrap items-center gap-2">
      <slot />
    </div>
  </div>
</template>
