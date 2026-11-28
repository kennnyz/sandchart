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
