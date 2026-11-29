import { describe, expect, it } from "vitest";
import { followNotes, newestNotes, NOTES_PAGE } from "./ReplayStats";

const notes = (n: number) => Array.from({ length: n }, (_, i) => ({ time: i, text: `note ${i + 1}` }));

describe("the notes list", () => {
  it("is a journal: oldest first, the newest NOTES_PAGE when there are more", () => {
    expect(newestNotes(notes(3), NOTES_PAGE).map((n) => n.text)).toEqual(["note 1", "note 2", "note 3"]);
    const many = newestNotes(notes(2000), NOTES_PAGE);
    expect(many).toHaveLength(200);
    expect(many[0]!.text).toBe("note 1801");
    expect(many.at(-1)!.text).toBe("note 2000");
    // "Older" adds a page above.
    expect(newestNotes(notes(2000), 2 * NOTES_PAGE)[0]!.text).toBe("note 1601");
  });

  it("follows new notes at its end, and stays put with a hint when scrolled back", () => {
    expect(followNotes(true, true)).toEqual({ scrollToEnd: true, unseen: false });
    expect(followNotes(false, true)).toEqual({ scrollToEnd: false, unseen: true });
    expect(followNotes(false, false)).toEqual({ scrollToEnd: false, unseen: false });
  });
});

describe("the marks tooltip", () => {
  it("goes below its point, above it when it would cross the bottom, never off the top", async () => {
    const { tipTop, notesThatFit } = await import("./ChartView");
    expect(tipTop(100, 200, 900)).toBe(112);
    expect(tipTop(800, 200, 900)).toBe(588);
    expect(tipTop(100, 800, 600)).toBe(4);
    // Notes that fit with a "more" line left, out of 4 of 150 px in 400 px.
    expect(notesThatFit([150, 150, 150, 150], 400, 22)).toBe(2);
    expect(notesThatFit([100, 100], 400, 22)).toBe(2);
    expect(notesThatFit([500], 400, 22)).toBe(0);
  });
});
