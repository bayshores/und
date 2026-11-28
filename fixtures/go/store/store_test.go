package store

import "testing"

func TestSave(t *testing.T) {
	s := New("p")
	if err := s.Save(); err != nil {
		t.Fatal(err)
	}
}
