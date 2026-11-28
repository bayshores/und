from shop import Cart
from shop.pay import *
import shop.pay as payments


def run():
    cart = Cart()
    cart.checkout()
    refund(2)
    payments.refund(3)
    print("done")
