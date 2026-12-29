import { render } from "@testing-library/react";
import { expect, it } from "vitest";
import { BOARDS } from "../../boards";
import { BoardArea } from "../../workbench/BoardArea";

// Regenerate with pnpm exec vitest run thumbnails -u after editing the artwork.
it.each(BOARDS.filter(({ id }) => id.startsWith("nucleo-") || id === "arduino-uno"))(
  "keeps the $id thumbnail in sync with the unpowered board", async ({ id }) => {
    const { container } = render(<BoardArea board={id} specs={[]} devices={[]} ledOn={false} ledRgb={undefined} gpio={undefined} />);
    const svg = container.querySelector<SVGSVGElement>(".pico-board-svg svg, .uno-board-art svg")!;
    svg.querySelector(".pico-board-labels")?.remove();
    svg.removeAttribute("width");
    const source = new XMLSerializer().serializeToString(svg);
    await expect(source).toMatchFileSnapshot(`../../assets/thumbnails/${id}.svg`);
  },
);
