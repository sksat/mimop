import { describe, it, expect } from "vitest";
import { computeNextBatch } from "./speed-control";
import type { SpeedTarget } from "./protocol";

describe("computeNextBatch", () => {
  const sysClkHz = 125_000_000;
  const currentBatchSize = 500_000;

  describe("unlimited mode", () => {
    it("adapts batch to fill ~50ms wall time for maximum throughput", () => {
      // 500K ticks in 10ms → 50K steps/ms → target batch = 50K * 50 = 2.5M
      const result = computeNextBatch({
        wallElapsedMs: 10,
        ticksExecuted: 500_000,
        sysClkHz,
        targetSpeed: "unlimited",
        currentBatchSize,
      });

      expect(result.batchSize).toBe(2_500_000);
      expect(result.sleepMs).toBe(0);
    });

    it("clamps batch size to max 10M", () => {
      const result = computeNextBatch({
        wallElapsedMs: 10,
        ticksExecuted: 10_000_000,
        sysClkHz,
        targetSpeed: "unlimited",
        currentBatchSize: 9_500_000,
      });

      expect(result.batchSize).toBe(10_000_000);
    });

    it("clamps batch size to min 10K", () => {
      // Very slow execution: 100 ticks in 10ms → 10 steps/ms → 10*50=500 → clamped to 10K
      const result = computeNextBatch({
        wallElapsedMs: 10,
        ticksExecuted: 100,
        sysClkHz,
        targetSpeed: "unlimited",
        currentBatchSize: 5_000,
      });

      expect(result.batchSize).toBe(10_000);
    });

    it("falls back to growth factor when no execution data available", () => {
      const result = computeNextBatch({
        wallElapsedMs: 0,
        ticksExecuted: 0,
        sysClkHz,
        targetSpeed: "unlimited",
        currentBatchSize,
      });

      expect(result.batchSize).toBe(Math.round(currentBatchSize * 1.5));
      expect(result.sleepMs).toBe(0);
    });
  });

  describe("1x realtime", () => {
    it("sleeps to match realtime pace", () => {
      // 500K ticks at 125MHz = 4ms virtual time
      // At 1x, we want 4ms wall time
      // If execution took 1ms, sleep 3ms
      const result = computeNextBatch({
        wallElapsedMs: 1,
        ticksExecuted: 500_000,
        sysClkHz,
        targetSpeed: 1.0,
        currentBatchSize,
      });

      expect(result.sleepMs).toBeCloseTo(3, 0);
    });

    it("adapts batch size to target ~16ms wall execution", () => {
      // 500K ticks in 10ms → 50K steps/ms → target batch = 50K * 16 = 800K
      const result = computeNextBatch({
        wallElapsedMs: 10,
        ticksExecuted: 500_000,
        sysClkHz,
        targetSpeed: 1.0,
        currentBatchSize,
      });

      expect(result.batchSize).toBe(800_000);
    });

    it("does not sleep if execution already took longer than target", () => {
      // 500K ticks at 125MHz = 4ms virtual. At 1x, target wall = 4ms.
      // If execution took 10ms, no sleep needed (already behind).
      const result = computeNextBatch({
        wallElapsedMs: 10,
        ticksExecuted: 500_000,
        sysClkHz,
        targetSpeed: 1.0,
        currentBatchSize,
      });

      expect(result.sleepMs).toBe(0);
    });
  });

  describe("0.5x speed (half realtime)", () => {
    it("sleeps longer to halve the speed", () => {
      // 500K ticks at 125MHz = 4ms virtual
      // At 0.5x, target wall = 4ms / 0.5 = 8ms
      // If execution took 1ms, sleep 7ms
      const result = computeNextBatch({
        wallElapsedMs: 1,
        ticksExecuted: 500_000,
        sysClkHz,
        targetSpeed: 0.5,
        currentBatchSize,
      });

      expect(result.sleepMs).toBeCloseTo(7, 0);
    });
  });

  describe("2x speed (double realtime)", () => {
    it("sleeps less to double the speed", () => {
      // 500K ticks at 125MHz = 4ms virtual
      // At 2x, target wall = 4ms / 2 = 2ms
      // If execution took 1ms, sleep 1ms
      const result = computeNextBatch({
        wallElapsedMs: 1,
        ticksExecuted: 500_000,
        sysClkHz,
        targetSpeed: 2.0,
        currentBatchSize,
      });

      expect(result.sleepMs).toBeCloseTo(1, 0);
    });
  });

  describe("edge cases", () => {
    it("handles zero wall time gracefully", () => {
      const result = computeNextBatch({
        wallElapsedMs: 0,
        ticksExecuted: 500_000,
        sysClkHz,
        targetSpeed: 1.0,
        currentBatchSize,
      });

      // Should not crash, batch size stays same
      expect(result.batchSize).toBe(currentBatchSize);
      expect(result.sleepMs).toBe(0);
    });

    it("handles zero ticks executed", () => {
      const result = computeNextBatch({
        wallElapsedMs: 10,
        ticksExecuted: 0,
        sysClkHz,
        targetSpeed: 1.0,
        currentBatchSize,
      });

      expect(result.batchSize).toBe(currentBatchSize);
      expect(result.sleepMs).toBe(0);
    });
  });
});
