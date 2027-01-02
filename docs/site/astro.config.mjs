import starlight from "@astrojs/starlight";
import { defineConfig } from "astro/config";
import { repositoryLinks } from "./src/repository.mjs";

const ja = (label, translation) => ({ label, translations: { ja: translation } });

/** A list page with the pages of a folder behind it. A series comes before its members. */
const folder = (label, translation, name, pages) => ({
  ...ja(label, translation),
  collapsed: true,
  items: [{ ...ja("Overview", "一覧"), slug: name }, ...pages.map((page) => `${name}/${page}`)],
});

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
        {
          ...ja("Reference", "リファレンス"),
          items: [
            folder("Boards", "ボード", "boards", [
              "arduino", "arduino-uno", "arduino-nano",
              "raspberry-pi", "pico", "pico2",
              "xiao", "xiao-rp2040", "xiao-rp2350", "xiao-ch32x035", "xiao-nrf52840",
              "blue-pill",
              "nucleo-64", "nucleo-g071rb", "nucleo-f411re", "nucleo-f446re", "nucleo-l476rg",
              "nucleo-144", "nucleo-h743zi2", "nucleo-h753zi",
              "nrf52840-dk", "nrf52840-dongle",
              "custom",
            ]),
            folder("MCUs", "MCU", "mcu", [
              "atmega328p",
              "raspberry-pi", "rp2040", "rp2350",
              "stm32", "stm32g071", "stm32f103", "stm32f411", "stm32f446", "stm32l476", "stm32h743",
              "ch32x035",
              "nrf52840",
            ]),
          ],
        },
        { ...ja("AI coding agents", "AI コーディングエージェント"), slug: "agents" },
      ],
    }),
  ],
});
