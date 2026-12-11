import { defineConfig } from "vite";

// `base: "./"` keeps every asset path relative so `dist/` works from
// GitHub Pages, any static host, or `npx vite preview`.
export default defineConfig({
  base: "./",
  build: {
    rollupOptions: { input: ["index.html", "explorer.html"] },
    target: "es2022",
    chunkSizeWarningLimit: 4096,
  },
  optimizeDeps: { exclude: ["@relate/relate-wasm"] },
});
