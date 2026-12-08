import { describe, expect, it } from "vitest";
import fixture from "../../../../crates/core/tests/fixtures/alerts.json";
import { type MockLevel, type MockUpdate, mockFires, mockLevelAt, mockValidateAlert, mockWatchFires, mockWatchOf } from "./mockAlerts";
import type { Watch } from "../alertLevel";
import type { AlertDirection, AlertKind, DrawingBody } from "./types";

describe("mock alerts (TEST-ONLY copy of sandchart_core::alert)", () => {
  it("puts every fixture level where Rust does", () => {
    expect(fixture.levels.length).toBeGreaterThanOrEqual(15);
    for (const c of fixture.levels) expect(mockLevelAt(c.level as MockLevel, c.t), c.name).toBe(c.value);
  });

  it("fires on every fixture case like Rust", () => {
    expect(fixture.fires.length).toBeGreaterThanOrEqual(25);
    for (const c of fixture.fires) {
      const got = mockFires(c.direction as AlertDirection, c.level as MockLevel, c.prev as MockUpdate, c.cur as MockUpdate, c.sameStream);
      expect(got, c.name).toBe(c.fired);
    }
  });

  it("watches what Rust watches and fires on the same edges", () => {
    expect(fixture.watches.length).toBeGreaterThanOrEqual(8);
    for (const c of fixture.watches) expect(mockWatchOf(c.body as DrawingBody), c.name).toEqual(c.watch);
    expect(fixture.watchFires.length).toBeGreaterThanOrEqual(7);
    for (const c of fixture.watchFires) {
      const w = mockWatchOf(c.body as DrawingBody)!;
      expect(mockWatchFires(c.direction as AlertDirection, w, c.prev as MockUpdate, c.cur as MockUpdate, c.sameStream), c.name).toBe(c.fired);
    }
  });

  // Math.log and Math.exp against the engine's libm: one tick apart at most, and no level exactly where Rust has none.
  it("puts log lines within one tick of Rust", () => {
    const near = (got: number | null, want: number | null, name: string) => {
      if (want === null || got === null) expect(got, name).toBe(want);
      else expect(Math.abs(got - want), `${name}: ${got} vs ${want}`).toBeLessThanOrEqual(1);
    };
    expect(fixture.logLevels.length).toBeGreaterThanOrEqual(15);
    for (const c of fixture.logLevels) near(mockLevelAt(c.level as MockLevel, c.t), c.value, c.name);
    expect(fixture.logWatches.length).toBeGreaterThanOrEqual(3);
    const lines = (w: Watch | null): MockLevel[] => (w === null ? [] : "one" in w ? [w.one] : [w.edges.lower, w.edges.upper]);
    for (const c of fixture.logWatches) {
      const [got, want] = [lines(mockWatchOf(c.body as DrawingBody)), lines(c.watch as Watch)];
      expect(got.length, c.name).toBe(want.length);
      got.forEach((g, i) => {
        const w = want[i];
        if (g.kind !== "line" || w?.kind !== "line") {
          expect(g, c.name).toEqual(w);
          return;
        }
        expect({ ...g, a: g.a.t, b: g.b.t }, c.name).toEqual({ ...w, a: w.a.t, b: w.b.t });
        near(g.a.p, w.a.p, c.name);
        near(g.b.p, w.b.p, c.name);
      });
    }
  });

  it("validates like Rust", () => {
    for (const c of fixture.invalid) expect(mockValidateAlert({ id: c.alert.id, kind: c.alert.kind as AlertKind }), c.name).toBe(c.error);
    for (const c of fixture.valid) expect(mockValidateAlert({ id: c.alert.id, kind: c.alert.kind as AlertKind }), c.name).toBeNull();
  });
});
