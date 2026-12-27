<script setup lang="ts">
import { RouterLink } from "vue-router";

import Card from "@/components/ui/UiCard.vue";
import { CLI_TOOLS } from "@/constants/cliTools";
</script>

<template>
  <div class="mx-auto grid w-full max-w-5xl gap-4 sm:grid-cols-2 lg:grid-cols-3">
    <RouterLink v-for="tool in CLI_TOOLS" :key="tool.id" :to="`/dashboard/cli-tools/${tool.id}`" class="block rounded-xl">
      <Card padding="sm" class="h-full transition-colors hover:border-primary/50">
        <div class="flex items-center gap-4">
          <img :src="tool.image" alt="" width="32" height="32" class="size-8 shrink-0 rounded-lg object-contain" />
          <div class="min-w-0 flex-1">
            <h2 class="text-sm font-medium">{{ tool.name }}</h2>
            <p class="mt-1 text-xs text-text-muted">{{ tool.description }}</p>
          </div>
          <AppIcon name="chevron_right" class="shrink-0 text-[18px] text-text-muted" />
        </div>
      </Card>
    </RouterLink>
  </div>
</template>
