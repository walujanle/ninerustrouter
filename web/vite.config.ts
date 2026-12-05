import { fileURLToPath, URL } from "node:url";

import tailwindcss from "@tailwindcss/vite";
import vue from "@vitejs/plugin-vue";
import { defineConfig } from "vite";

// Imports resolve through `@/`, so the alias is load-bearing. `/api` and `/v1`
// proxy to the Rust server on 20129 during `vite dev`; the release build is
// embedded into that same server, so production needs no proxy.
export default defineConfig({
	plugins: [tailwindcss(), vue()],
	resolve: {
		alias: {
			"@": fileURLToPath(new URL("./src", import.meta.url)),
		},
	},
	server: {
		proxy: {
			"/api": "http://localhost:20129",
			"/v1": "http://localhost:20129",
		},
	},
});
