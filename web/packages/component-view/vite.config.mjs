import { defineConfig } from "vite";

export default defineConfig({
  plugins: [{
    name: "check-react-peers",
    generateBundle(_, bundle) {
      for (const chunk of Object.values(bundle)) {
        if (chunk.type !== "chunk") continue;
        for (const id of chunk.moduleIds) {
          if (/\/node_modules\/react(-dom)?\//.test(id)) this.error("Bundled React peer " + id);
        }
      }
    },
  }],
  build: {
    lib: { entry: "src/index.ts", formats: ["es"], fileName: () => "index.js" },
    rolldownOptions: {
      external: /^react(?:-dom)?(?:\/|$)/,
    },
  },
});
