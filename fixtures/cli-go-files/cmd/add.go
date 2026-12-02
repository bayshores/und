package cmd

import (
	"example.com/tasks/store"
	"github.com/spf13/cobra"
)

var addCmd = &cobra.Command{
	Use:  "add [text]",
	RunE: runAdd,
}

func init() {
	rootCmd.AddCommand(addCmd)
}

func runAdd(cmd *cobra.Command, args []string) error {
	return store.Add(args[0])
}
