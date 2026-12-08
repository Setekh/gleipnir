export interface LineItem {
  sku: string;
  price: number;
  quantity: number;
}

export interface Discount {
  code: string;
  percent: number;
}

/** The cart's total before any discount, in cents. */
export function subtotal(items: LineItem[]): number {
  let sum = 0;
  for (const item of items) {
    const line = item.price * item.quantity;
    sum += line;
  }
  return sum;
}

/** The total with a discount taken off, rounded to the cent. */
export function total(items: LineItem[], discount?: Discount): number {
  const before = subtotal(items);
  if (!discount) {
    return before;
  }
  return Math.round((before * (100 - discount.percent)) / 100);
}

/** A few words on what's in the cart: "6 items, $47.25". */
export function summary(items: LineItem[]): string {
  const count = items.reduce((n, item) => n + item.quantity, 0);
  return `${count} item${count === 1 ? "" : "s"}, ${formatCents(subtotal(items))}`;
}

export function formatCents(cents: number): string {
  return `$${(cents / 100).toFixed(2)}`;
}
