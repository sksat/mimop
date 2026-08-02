import { test, expect, type Page } from "@playwright/test";

/**
 * UI-9: the Pico 2 used to render the Pico 1 art. These checks pin the
 * two things that must differ (silkscreen board name, chip marking) and
 * the things that must NOT differ (40-pin header, GPIO25 LED glow).
 */

/** Geometry of one silkscreen `<text>`, measured as the browser laid it out. */
interface SilkMetrics {
  content: string;
  /** `getComputedTextLength()` in SVG user units — 0 when no glyphs shaped. */
  advance: number;
  /** Rendered size as a fraction of the board's own rendered size. */
  widthFrac: number;
  heightFrac: number;
  /** Pixels by which the text escapes the board on each side (<=0 = inside). */
  overflow: { left: number; right: number; top: number; bottom: number };
}

async function silkMetrics(page: Page): Promise<SilkMetrics[]> {
  return page.locator(".pico-board-svg svg").evaluate((node) => {
    const svg = node as SVGSVGElement;
    const board = svg.getBoundingClientRect();
    return [...svg.querySelectorAll("text")].map((el) => {
      const text = el as SVGTextElement;
      const r = text.getBoundingClientRect();
      return {
        content: (text.textContent ?? "").trim(),
        advance: text.getComputedTextLength(),
        widthFrac: r.width / board.width,
        heightFrac: r.height / board.height,
        overflow: {
          left: board.left - r.left,
          right: r.right - board.right,
          top: board.top - r.top,
          bottom: r.bottom - board.bottom,
        },
      };
    });
  });
}

test.describe("Pico2Board Component", () => {
  test.beforeEach(async ({ page }) => {
    await page.goto("/component-test/board-rp-pico2/");
    await expect(page.getByText("Pico2Board")).toBeVisible();
  });

  test("renders board SVG", async ({ page }) => {
    await expect(page.locator(".pico-board-svg svg")).toBeVisible();
  });

  test("is tagged as the Pico 2 art, not the Pico 1 art", async ({ page }) => {
    await expect(page.locator('[data-board-art="rp-pico2"]')).toBeVisible();
    await expect(page.locator('[data-board-art="rp-pico"]')).toHaveCount(0);
  });

  test("silkscreen reads Raspberry Pi Pico 2", async ({ page }) => {
    await expect(
      page.locator(".pico-board-svg").getByText("Raspberry Pi Pico 2"),
    ).toBeAttached();
  });

  test("chip is marked RP2350", async ({ page }) => {
    await expect(
      page.locator(".pico-board-svg").getByText("RP2350"),
    ).toBeAttached();
    await expect(
      page.locator(".pico-board-svg").getByText("RP2040"),
    ).toHaveCount(0);
  });

  test("silkscreen renders as real glyphs that fit on the board", async ({
    page,
  }) => {
    // WF-A. The two checks above prove the strings are in the DOM, which
    // is not the same as proving they were drawn. The silkscreen is
    // `<text>` now, not glyph outlines, and it asks for `Helvetica,
    // Arial, sans-serif` — none of which is guaranteed to exist. Whatever
    // the platform substitutes decides the metrics, so the board name (set
    // vertically, ~40% of the board's length) is the element most likely
    // to run off the end of the PCB on a machine with a different font
    // stack. `toBeAttached()` would still pass with the text half off the
    // board, or shaped to zero width by a failed font lookup.
    //
    // The bounds below are deliberately loose: they are sized to survive
    // normal substitution (Liberation Sans on the CI runner, FreeSans or
    // DejaVu elsewhere — all roughly Arial-metric) and to fail on the
    // things that actually break the art, i.e. nothing rendered at all or
    // a substitute so far off-metric that the silkscreen leaves the board.
    //
    // A `toHaveScreenshot()` baseline was considered here and rejected:
    // Playwright keys snapshots by browser and OS ("linux"), not by font
    // stack, so one committed PNG has to satisfy both the CI runner and
    // every developer machine. It cannot — `playwright install
    // --with-deps` gives the runner Liberation Sans for Arial, while a
    // machine without it substitutes FreeSans or DejaVu, and the glyph
    // outlines differ even where the metrics agree. The baseline would
    // fail for whichever side did not generate it. Revisit if the board
    // art ever ships its own webfont, which would make the rendering
    // reproducible enough for a pixel baseline to mean something.
    const metrics = await silkMetrics(page);
    const name = metrics.find((m) => m.content === "Raspberry Pi Pico 2");
    const chip = metrics.find((m) => m.content === "RP2350");

    expect(name, "board name <text> present").toBeDefined();
    expect(chip, "chip marking <text> present").toBeDefined();

    for (const m of [name!, chip!]) {
      // Zero advance = the string shaped to nothing: empty text node, a
      // font that resolved to no glyphs, or display:none.
      expect(m.advance, `${m.content} has glyph advance`).toBeGreaterThan(0);

      // Sub-pixel slack: rounding, not real overflow.
      for (const [side, px] of Object.entries(m.overflow)) {
        expect(px, `${m.content} overflows board ${side}`).toBeLessThanOrEqual(
          0.5,
        );
      }
    }

    // Board name runs lengthwise, so its extent shows up as height.
    // Measured ~0.41 of the board length.
    expect(name!.heightFrac).toBeGreaterThan(0.25);
    expect(name!.heightFrac).toBeLessThan(0.6);

    // Chip marking runs across the package. Measured ~0.14 of the width.
    expect(chip!.widthFrac).toBeGreaterThan(0.08);
    expect(chip!.widthFrac).toBeLessThan(0.25);
  });

  test("keeps the Pico 40-pin header labels", async ({ page }) => {
    const labels = page.locator(".pico-board-labels");
    await expect(labels).toBeVisible();
    await expect(labels.getByText("GP0", { exact: true })).toBeVisible();
    await expect(labels.getByText("GP28", { exact: true })).toBeVisible();
    await expect(labels.getByText("VBUS", { exact: true })).toBeVisible();
    await expect(labels.getByText("SWCLK", { exact: true })).toBeVisible();
  });

  test("hide/show pinout toggle works", async ({ page }) => {
    await page.getByRole("button", { name: /hide pin labels/i }).click();
    await expect(page.locator(".pico-board-labels")).not.toBeVisible();
    await page.getByRole("button", { name: /show pin labels/i }).click();
    await expect(page.locator(".pico-board-labels")).toBeVisible();
  });

  test("LED status labels the GPIO25 LED", async ({ page }) => {
    await page.getByRole("button", { name: "OFF" }).click();
    await expect(page.locator(".led-status-text")).toContainText("GPIO25 LED");
    await expect(page.locator(".led-status-text")).toContainText("OFF");
  });

  test("LED ON adds the glow, OFF removes it", async ({ page }) => {
    await page.getByRole("button", { name: "ON" }).click();
    const led = page.locator(".pico-board-svg .cls-20");
    await expect(led).toHaveAttribute("style", /drop-shadow/);

    await page.getByRole("button", { name: "OFF" }).click();
    await expect(page.locator(".pico-board-svg .cls-20")).not.toHaveAttribute(
      "style",
      /drop-shadow/,
    );
  });
});
