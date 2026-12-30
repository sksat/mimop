import { expect, it, vi } from "vitest";
import { createPressQueue } from "./presses";

const pin = (level: "low" | "release", pin = 3) => ({ kind: "gpio", pin, level }) as const;

it("holds a click for the minimum virtual time, however short it was", () => {
  const apply = vi.fn();
  const queue = createPressQueue(apply, () => 50);
  queue.push("a", pin("low"), 100);
  queue.push("a", pin("release"), 101);
  queue.poll(149);
  expect(apply.mock.calls).toEqual([[pin("low")]]);
  queue.poll(150);
  expect(apply.mock.calls).toEqual([[pin("low")], [pin("release")]]);
});

it("releases at once after a long press", () => {
  const apply = vi.fn();
  const queue = createPressQueue(apply, () => 50);
  queue.push("a", pin("low"), 100);
  queue.push("a", pin("release"), 400);
  expect(apply).toHaveBeenCalledTimes(2);
});

it("keeps quick clicks apart so that each one is an edge", () => {
  const apply = vi.fn();
  const queue = createPressQueue(apply, () => 50);
  for (const level of ["low", "release", "low", "release"] as const) queue.push("a", pin(level), 0);
  for (const now of [50, 60, 100, 150]) queue.poll(now);
  expect(apply.mock.calls.map(([action]) => action.level)).toEqual(["low", "release", "low", "release"]);
});

it("does not delay other controls, and forgets waiting input on clear", () => {
  const apply = vi.fn();
  const queue = createPressQueue(apply, () => 50);
  queue.push("a", pin("low"), 0);
  queue.push("b", pin("low", 4), 1);
  expect(apply).toHaveBeenCalledTimes(2);
  queue.push("a", pin("release"), 2);
  queue.clear();
  queue.poll(100);
  expect(apply).toHaveBeenCalledTimes(2);
});

it("applies waiting input in order when virtual time stops", () => {
  const apply = vi.fn();
  const queue = createPressQueue(apply, () => 50);
  queue.push("a", pin("low"), 0);
  queue.push("a", pin("release"), 1);
  queue.flush();
  queue.poll(100);
  expect(apply.mock.calls).toEqual([[pin("low")], [pin("release")]]);
});
