import { describe, expect, it } from "vitest";
import { isEditableTarget, resolveGoSequence } from "./shortcutEngine";

describe("shortcutEngine", () => {
  it("resolves two-key g navigation shortcuts", () => {
    expect(resolveGoSequence("t")).toBe("triage");
    expect(resolveGoSequence("i")).toBe("issues");
    expect(resolveGoSequence("r")).toBe("runs");
    expect(resolveGoSequence("s")).toBe("studio");
    expect(resolveGoSequence("a")).toBe("approvals");
    expect(resolveGoSequence("z")).toBeNull();
  });

  it("ignores editable form targets", () => {
    expect(isEditableTarget({ tagName: "INPUT" } as unknown as EventTarget)).toBe(true);
    expect(isEditableTarget({ tagName: "textarea" } as unknown as EventTarget)).toBe(true);
    expect(isEditableTarget({ tagName: "DIV", isContentEditable: true } as unknown as EventTarget)).toBe(true);
    expect(isEditableTarget({ tagName: "BUTTON" } as unknown as EventTarget)).toBe(false);
  });
});
