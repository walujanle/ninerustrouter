<script setup lang="ts">
import { useRouter } from "vue-router";
import GetStarted from "./landing/components/GetStarted.vue";
import HeroSection from "./landing/components/HeroSection.vue";
import HowItWorks from "./landing/components/HowItWorks.vue";
import Features from "./landing/components/LandingFeatures.vue";
import LandingFooter from "./landing/components/LandingFooter.vue";
import Navigation from "./landing/components/LandingNavigation.vue";

const router = useRouter();

function goDashboard() {
	router.push("/dashboard");
}

function openDocs() {
	window.open("https://github.com/walujanle/ninerustrouter#readme", "_blank", "noopener,noreferrer");
}
</script>

<template>
  <div class="bg-[#181411] text-white font-sans antialiased">
    <div>
      <Navigation />

      <main>
        <HeroSection />
        <GetStarted />
        <HowItWorks />
        <Features />

        <section class="py-32 px-6 relative overflow-hidden">
          <div class="absolute inset-0 bg-linear-to-t from-[#f97815]/5 to-transparent pointer-events-none"></div>
          <div class="max-w-4xl mx-auto text-center relative z-10">
            <h2 class="text-4xl md:text-5xl font-black mb-6">Point your client at one endpoint</h2>
            <p class="text-xl text-gray-400 mb-10 max-w-2xl mx-auto">
              NineRustRouter runs locally on port 20129, keeps your credentials in a SQLite file you own, and routes to the providers you configure. Open source, MIT licensed.
            </p>
            <div class="flex flex-col sm:flex-row items-center justify-center gap-4">
              <button
                type="button"
                class="w-full sm:w-auto h-14 px-10 rounded-lg bg-[#f97815] hover:bg-[#e0650a] text-[#181411] text-lg font-bold transition-all shadow-[0_0_20px_rgba(249,120,21,0.5)]"
                @click="goDashboard"
              >
                Open the dashboard
              </button>
              <button
                type="button"
                class="w-full sm:w-auto h-14 px-10 rounded-lg border border-[#3a2f27] hover:bg-[#23180f] text-white text-lg font-bold transition-all"
                @click="openDocs"
              >
                Read Documentation
              </button>
            </div>
          </div>
        </section>
      </main>

      <LandingFooter />
    </div>
  </div>
</template>
