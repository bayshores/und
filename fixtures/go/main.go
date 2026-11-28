package main

import (
	"fmt"

	st "example.com/shop/internal/pay"
	"example.com/shop/store"
)

func main() {
	s := store.New("x")
	s.Save()
	card := st.Card{}
	card.Charge(5)
	fmt.Println(helper())
}
