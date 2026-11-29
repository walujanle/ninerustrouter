import "./style.css";

import { createPinia } from "pinia";
import { createApp } from "vue";

import App from "./App.vue";
import AppIcon from "./components/ui/AppIcon";
import { router } from "./router";
import { useThemeStore } from "./stores/theme";

const pinia = createPinia();

useThemeStore(pinia).initTheme();

createApp(App)
	.component("AppIcon", AppIcon)
	.use(pinia)
	.use(router)
	.mount("#app");
