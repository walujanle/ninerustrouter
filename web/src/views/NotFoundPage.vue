<script setup lang="ts">
import { RouterLink } from "vue-router";

import Card from "@/components/ui/UiCard.vue";
</script>

<template>
  <main class="min-h-dvh flex items-center justify-center bg-bg p-6">
    <Card class-name="max-w-md w-full text-center">
      <p class="text-5xl font-semibold text-text-main mb-2">404</p>
      <h1 class="text-xl font-semibold text-text-main mb-2">Page not found</h1>
      <p class="text-text-muted mb-6">The page you are looking for does not exist.</p>
      <RouterLink to="/dashboard" class="inline-flex items-center gap-2 rounded-lg bg-brand-700 px-4 py-2 text-sm font-medium text-white hover:bg-brand-800">
        <AppIcon name="arrow_back" class="text-lg" /> Back to dashboard
      </RouterLink>
    </Card>
  </main>
</template>
