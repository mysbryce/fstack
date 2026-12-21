// A shopping cart: lines, a discount and the total.
export interface CartLine {
  sku: string;
  price: number;
  quantity: number;
}

export type Discount = { code: string; percent: number };

const MAX_LINES = 50;

/** The sum of every line, before the discount. */
export function subtotal(lines: CartLine[]): number {
  let sum = 0;
  for (const line of lines) {
    sum += line.price * line.quantity;
  }
  return sum;
}

export class Cart {
  private lines: CartLine[] = [];
  private discount?: Discount;

  add(line: CartLine): void {
    if (this.lines.length >= MAX_LINES) {
      throw new Error("The cart is full");
    }
    this.lines.push(line);
  }

  total(): number {
    const base = subtotal(this.lines);
    const percent = this.discount?.percent ?? 0;
    return Math.round(base * (100 - percent)) / 100;
  }
}

const cart = new Cart();
cart.add({ sku: "tea", price: 4.5, quantity: 2 });
console.log(`Total: ${cart.total()}`);
