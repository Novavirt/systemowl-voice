import { describe, expect, it } from "vitest";
import { formatDuration, isE164, minutesToTime, timeToMinutes } from "./utils";

describe("utils", () => {
  it("formats durations", () => {
    expect(formatDuration(65)).toBe("1m 05s");
    expect(formatDuration(9)).toBe("9s");
    expect(formatDuration(null)).toBe("—");
  });
  it("converts schedule times", () => {
    expect(minutesToTime(480)).toBe("08:00");
    expect(timeToMinutes("17:30")).toBe(1050);
    expect(timeToMinutes("24:00")).toBe(1440);
    expect(timeToMinutes("25:00")).toBeNull();
    expect(timeToMinutes("8am")).toBeNull();
  });
  it("validates E.164", () => {
    expect(isE164("+15555550123")).toBe(true);
    expect(isE164("5555550123")).toBe(false);
    expect(isE164("+0123")).toBe(false);
  });
});
