package main

import (
	"fmt"

	"example.com/notes/store"
	"github.com/spf13/cobra"
)

// exportNotes prints every note, one per line.
func exportNotes(cmd *cobra.Command, args []string) error {
	for _, note := range store.All() {
		fmt.Println(note)
	}
	return nil
}
