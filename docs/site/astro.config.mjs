import starlight from "@astrojs/starlight";
import { defineConfig } from "astro/config";
import { repositoryLinks } from "./src/repository.mjs";

const ja = (label, translation) => ({ label, translations: { ja: translation } });

export default defineConfig({
  site: "https://mimop.dev",
  base: "/docs",
  outDir: "./dist/docs",
  markdown: { remarkPlugins: [repositoryLinks] },
  integrations: [
    starlight({
      title: "mimop",
      logo: {
        light: "../../assets/logo/mimop-logo-light.svg",
        dark: "../../assets/logo/mimop-logo-dark.svg",
        replacesTitle: true,
      },
      favicon: "/assets/logo/mimop-icon-s.svg",
      locales: {
        root: { label: "English", lang: "en" },
        ja: { label: "日本語", lang: "ja" },
      },
      social: [{ icon: "github", label: "GitHub", href: "https://github.com/sksat/mimop" }],
      head: [{ tag: "link", attrs: { rel: "license", href: "/docs/THIRD-PARTY-LICENSES.txt" } }],
      routeMiddleware: "./src/markdown-link.ts",
      components: { PageTitle: "./src/components/PageTitle.astro" },
      customCss: ["./src/styles/theme.css"],
      sidebar: [
        { ...ja("Introduction", "はじめに"), slug: "index" },
        { ...ja("Run in the browser", "ブラウザで実行"), link: "https://mimop.dev" },
        {
          ...ja("Guides", "使い方"),
          items: ["browser", "debugging", "connecting", "testing", "projects", "running-applications"],
        },
        { ...ja("Reference", "リファレンス"), items: ["boards", "mcu"] },
        { ...ja("AI coding agents", "AI コーディングエージェント"), slug: "agents" },
      ],
    }),
  ],
});
