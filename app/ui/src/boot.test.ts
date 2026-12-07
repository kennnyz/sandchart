import { describe, expect, it } from "vitest";
import { BOOT_KEY, readBoot, writeBoot } from "./boot";

function storage(init: Record<string, string> = {}) {
  const data = new Map(Object.entries(init));
  return { data, getItem: (k: string) => data.get(k) ?? null, setItem: (k: string, v: string) => void data.set(k, v) };
}

describe("the first-frame cache", () => {
  it("gives the defaults without storage or with nothing stored", () => {
    expect(readBoot(null)).toEqual({ theme: "dark", language: "auto" });
    expect(readBoot(storage())).toEqual({ theme: "dark", language: "auto" });
  });

  it("reads back what was written", () => {
    const s = storage();
    writeBoot(s, { theme: "light", language: "ru" });
    expect(readBoot(s)).toEqual({ theme: "light", language: "ru" });
  });

  it("reads the old keys of 0.7 once, while there is no cache", () => {
    const s = storage({ "sandchart.theme": "light", "sandchart.lang": "ru" });
    expect(readBoot(s)).toEqual({ theme: "light", language: "ru" });
    writeBoot(s, { theme: "dark", language: "auto" });
    expect(readBoot(s)).toEqual({ theme: "dark", language: "auto" });
  });

  it("ignores a cache that is not what it wrote", () => {
    expect(readBoot(storage({ [BOOT_KEY]: "{broken" }))).toEqual({ theme: "dark", language: "auto" });
    expect(readBoot(storage({ [BOOT_KEY]: '{"theme":"blue","language":"de"}' }))).toEqual({ theme: "dark", language: "auto" });
    expect(readBoot(storage({ [BOOT_KEY]: '"light"', "sandchart.lang": "en" }))).toEqual({ theme: "dark", language: "en" });
  });

  it("survives a storage that throws", () => {
    const throwing = {
      getItem: (): string | null => {
        throw new Error("blocked");
      },
      setItem: () => {
        throw new Error("blocked");
      },
    };
    expect(readBoot(throwing)).toEqual({ theme: "dark", language: "auto" });
    expect(() => writeBoot(throwing, { theme: "light", language: "en" })).not.toThrow();
  });
});
