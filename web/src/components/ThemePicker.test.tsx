import { fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { ThemePicker } from "./ThemePicker";

afterEach(() => {
  delete document.documentElement.dataset.theme;
  localStorage.removeItem("mimop-theme");
  vi.unstubAllGlobals();
});

it("follows system changes only in System mode and remembers overrides", () => {
  const media = Object.assign(new EventTarget(), { matches: true });
  vi.stubGlobal("matchMedia", () => media);
  const root = document.documentElement;
  const { unmount } = render(<ThemePicker />);
  expect(root.dataset.theme).toBe("dark");
  fireEvent.click(screen.getByRole("button", { name: "Light" }));
  expect(root.dataset.theme).toBe("light");
  expect(localStorage.getItem("mimop-theme")).toBe("light");
  unmount();
  render(<ThemePicker />);
  expect(screen.getByRole("button", { name: "Light" })).toHaveAttribute("aria-pressed", "true");
  fireEvent.click(screen.getByRole("button", { name: "Dark" }));
  media.matches = false;
  media.dispatchEvent(new Event("change"));
  expect(root.dataset.theme).toBe("dark");
  fireEvent.click(screen.getByRole("button", { name: "System" }));
  expect(root.dataset.theme).toBe("light");
  media.matches = true;
  media.dispatchEvent(new Event("change"));
  expect(root.dataset.theme).toBe("dark");
});
