import { describe, expect, it } from "vitest";
import {
  accountKindLabel,
  formatDayOfMonth,
  formatSignedYen,
  formatYen,
} from "./format";

describe("format helpers", () => {
  it("formats yen amounts with signs and commas", () => {
    expect(formatYen(123456)).toBe("¥123,456");
    expect(formatYen(-20000)).toBe("-¥20,000");
    expect(formatSignedYen(5000)).toBe("+¥5,000");
    expect(formatSignedYen(-5000)).toBe("-¥5,000");
    expect(formatSignedYen(0)).toBe("¥0");
  });

  it("formats labels and month-end days", () => {
    expect(accountKindLabel("bank")).toBe("銀行");
    expect(accountKindLabel("credit_card")).toBe("クレカ");
    expect(accountKindLabel("securities")).toBe("証券");
    expect(formatDayOfMonth(31)).toBe("月末");
    expect(formatDayOfMonth(27)).toBe("27日");
  });
});
