<script setup lang="ts">
import { RouterLink } from "vue-router";

import { APP_CONFIG } from "@/constants/config";
</script>

<template>
  <section class="relative pt-32 pb-20 px-6 flex flex-col items-center justify-center overflow-hidden">
    <div class="relative z-10 max-w-4xl w-full text-center flex flex-col items-center gap-8">
      <p class="text-sm font-mono text-[#f97815]">NineRustRouter v{{ APP_CONFIG.version }}</p>
      <h1 class="text-4xl sm:text-6xl font-semibold leading-[1.1] tracking-tight">
        One local endpoint for <br />
        <span class="text-[#f97815]">your AI clients</span>
      </h1>

      <p class="text-lg md:text-xl text-gray-400 max-w-2xl mx-auto">
        A local AI routing gateway in Rust, with a web dashboard. Point Claude Code, OpenAI Codex, Cursor, or any OpenAI-compatible client at one endpoint and let it route to the provider you configured.
      </p>

      <div class="flex flex-wrap items-center justify-center gap-4 w-full">
        <RouterLink
          to="/dashboard"
          class="h-12 px-8 rounded-lg bg-[#f97815] hover:bg-[#e0650a] text-[#181411] text-base font-bold transition-colors flex items-center gap-2"
        >
          Open dashboard
        </RouterLink>
        <a
          href="https://github.com/walujanle/ninerustrouter"
          target="_blank"
          rel="noopener noreferrer"
          class="h-12 px-8 rounded-lg border border-[#3a2f27] bg-[#23180f] hover:bg-[#3a2f27] text-white text-base font-bold transition-all flex items-center gap-2"
        >
          <AppIcon name="code" />
          View on GitHub
        </a>
      </div>
    </div>
  </section>
</template>
