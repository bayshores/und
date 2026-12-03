package cmd

import (
	"fmt"

	"example.com/tasks/store"
	"github.com/spf13/cobra"
)

var listCmd = &cobra.Command{
	Use:  "list",
	RunE: runList,
}

func init() {
	rootCmd.AddCommand(listCmd)
}

func runList(cmd *cobra.Command, args []string) error {
	for _, task := range store.All() {
		fmt.Println(task)
	}
	return nil
}
