import { defineConfig } from "vite";
import vue from "@vitejs/plugin-vue";
import tailwind from "@tailwindcss/vite";
export default defineConfig({
  plugins: [vue(), tailwind()],
  server: {
    proxy: { "/api": process.env.RELAY_URL || "http://127.0.0.1:8787" },
  },
});
