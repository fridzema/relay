import { createApp } from "vue";
import { createRouter, createWebHashHistory } from "vue-router";
import { VueQueryPlugin } from "@tanstack/vue-query";
import "@vue-flow/core/dist/style.css";
import "@vue-flow/core/dist/theme-default.css";
import "@vue-flow/controls/dist/style.css";
import "@vue-flow/minimap/dist/style.css";
import "./style.css";
import App from "./App.vue";
const router = createRouter({
  history: createWebHashHistory(),
  routes: [{ path: "/:page?/:id?", component: App }],
});
createApp(App).use(router).use(VueQueryPlugin).mount("#app");
