import { describe, expect, it } from "vitest";
import { TIMEFRAME_CODES } from "./backend/types";
import { setLanguage } from "./i18n";
import { timeframeWords } from "./labels";
import { parseInterval } from "./timeframes";

const parse = (text: string) => parseInterval(text, TIMEFRAME_CODES);

describe("parseInterval", () => {
  it("reads a bare number as minutes", () => {
    expect(["1", "5", "15", "30"].map(parse)).toEqual(["1m", "5m", "15m", "30m"]);
  });

  it("turns whole hours and days of minutes into their code", () => {
    expect(["60", "240", "720", "1440"].map(parse)).toEqual(["1h", "4h", "12h", "1d"]);
  });

  it("takes h, d and w in either case", () => {
    expect(["4h", "4H", "1d", "1D", "3d", "1w", "1W"].map(parse)).toEqual(["4h", "4h", "1d", "1d", "3d", "1w", "1w"]);
  });

  it("tells a minute from a month by the case of m", () => {
    expect(parse("1m")).toBe("1m");
    expect(parse("1M")).toBe("1M");
    expect(parse("3M")).toBeNull();
  });

  it("names nothing it does not have", () => {
    for (const text of ["45", "7h", "2d", "0", "00", "015", "", "h", "1.5", "1 h", "1hh", "-1", "9999999"]) expect(parse(text)).toBeNull();
  });

  it("reads only the list it is given", () => {
    expect(parseInterval("15", ["1m", "1h"])).toBeNull();
    expect(parseInterval("60", ["60m" as never, "1h"])).toBe("60m");
  });
});

describe("timeframeWords", () => {
  it("says what was understood in both languages", () => {
    setLanguage("en");
    expect(["1m", "15m", "1h", "1d", "1w", "1M"].map((c) => timeframeWords(c as never))).toEqual([
      "1 minute",
      "15 minutes",
      "1 hour",
      "1 day",
      "1 week",
      "1 month",
    ]);
    setLanguage("ru");
    expect(["1m", "3m", "15m", "2h", "12h", "1d", "3d", "1w", "1M"].map((c) => timeframeWords(c as never))).toEqual([
      "1 минута",
      "3 минуты",
      "15 минут",
      "2 часа",
      "12 часов",
      "1 день",
      "3 дня",
      "1 неделя",
      "1 месяц",
    ]);
    setLanguage("en");
  });
});
