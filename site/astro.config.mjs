// folio's project page. The build is one self-contained index.html (CSS inlined,
// scripts inline, system fonts, inline SVG), so it works under any base path:
// https://flecart.github.io/folio/ and local previews alike. Next to it, public/og.png
// (rendered from og/og.svg) is the link-preview image the og:image tags point to.
import { defineConfig } from "astro/config";

export default defineConfig({
  site: "https://flecart.github.io",
  base: "/folio",
  build: { inlineStylesheets: "always", format: "file" },
  devToolbar: { enabled: false },
  vite: { build: { assetsInlineLimit: 1024 * 1024 } },
});
