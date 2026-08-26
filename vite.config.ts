import { defineConfig } from "vite"

// Tauri expects a fixed port and doesn't need the vite clearScreen.
export default defineConfig({
  clearScreen: false,
  server: { port: 1420, strictPort: true },
  // produce a plain static bundle Tauri loads from ../dist
  build: { target: "es2021", outDir: "dist", emptyOutDir: true },
})
