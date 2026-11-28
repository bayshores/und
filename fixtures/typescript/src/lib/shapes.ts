import { add } from "./math";

export class Shape {
  area(): number {
    return 0;
  }

  describe(): string {
    return `area ${this.area()}`;
  }
}

export class Circle extends Shape {
  constructor(private radius: number) {
    super();
  }

  area(): number {
    return add(this.radius, this.radius);
  }

  show(): string {
    return this.describe();
  }
}
