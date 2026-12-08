import { describe, expect, it } from "vitest";
import { subtotal, summary, total, type LineItem } from "./cart.js";

const items: LineItem[] = [
  { sku: "TEA-01", price: 450, quantity: 2 },
  { sku: "MUG-07", price: 1200, quantity: 1 },
  { sku: "HONEY", price: 875, quantity: 3 },
];

describe("cart", () => {
  it("adds up every line", () => {
    expect(subtotal(items)).toBe(4725);
  });

  it("takes a discount off", () => {
    expect(total(items, { code: "SPRING", percent: 10 })).toBe(4253);
  });

  it("says what's in it", () => {
    expect(summary(items)).toBe("6 items, $47.25");
  });
});
