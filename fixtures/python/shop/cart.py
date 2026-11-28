from .pay import Card
from . import pay


class Base:
    def describe(self):
        return self.total()

    def total(self):
        return 0


class Cart(Base):
    """Things somebody wants to buy."""

    def __init__(self):
        self.card = Card()

    def total(self):
        return 5

    def checkout(self):
        self.card.charge(self.total())
        self.describe()
        pay.refund(1)
