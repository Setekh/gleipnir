import { summary, total } from "./cart.js";

const items = [
  { sku: "TEA-01", price: 450, quantity: 2 },
  { sku: "MUG-07", price: 1200, quantity: 1 },
];

console.log(summary(items), "→", total(items, { code: "SPRING", percent: 10 }));
