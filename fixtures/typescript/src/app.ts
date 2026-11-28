import { add, Circle } from "@lib/index";
import * as math from "./lib/math";
import { Store } from "./store";

export function main(): string {
  const total = add(1, 2) + math.add(3, 4);
  const circle = new Circle(total);
  const store = new Store();
  store.keep(circle);
  console.log(circle.show());
  return store.report();
}
