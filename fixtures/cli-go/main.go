// The notes tool, with its commands read by cobra.
package main

import (
	"fmt"
	"os"

	"example.com/notes/store"
	"github.com/spf13/cobra"
)

var rootCmd = &cobra.Command{Use: "notes"}

var addCmd = &cobra.Command{
	Use:  "add [text]",
	RunE: runAdd,
}

func newListCmd() *cobra.Command {
	return &cobra.Command{
		Use: "list",
		Run: func(cmd *cobra.Command, args []string) {
			for _, note := range store.All() {
				fmt.Println(note)
			}
		},
	}
}

var exportCmd = &cobra.Command{
	Use:  "export",
	RunE: exportNotes,
}

// Its name is only known when the tool runs.
var extraCmd = &cobra.Command{
	Use: os.Getenv("NOTES_EXTRA"),
	Run: func(cmd *cobra.Command, args []string) {},
}

func runAdd(cmd *cobra.Command, args []string) error {
	return store.Save(args[0])
}

func main() {
	rootCmd.AddCommand(addCmd, newListCmd(), exportCmd, extraCmd)
	if err := rootCmd.Execute(); err != nil {
		os.Exit(1)
	}
}
