import { Circle } from "@lib/index";

export class Store {
  private shapes: Circle[] = [];
  private newest: Circle = new Circle(1);

  keep(shape: Circle): void {
    this.shapes.push(shape);
    this.newest = shape;
  }

  report(): string {
    return this.newest.show();
  }
}
