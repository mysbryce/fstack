import path from "node:path";
import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";

const here = import.meta.dirname;

// The page lives in client/; shared/ holds the types and UI text the server uses too.
export default defineConfig({
  root: path.resolve(here, "client"),
  plugins: [react(), tailwindcss()],
  resolve: {
    alias: { "@": path.resolve(here, "client/src"), "@shared": path.resolve(here, "shared") },
  },
  build: { outDir: path.resolve(here, "dist"), emptyOutDir: true },
});
