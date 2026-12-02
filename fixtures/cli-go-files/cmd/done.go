package cmd

import (
	"example.com/tasks/store"
	"github.com/spf13/cobra"
)

var doneCmd = &cobra.Command{
	Use: "done [number]",
	RunE: func(cmd *cobra.Command, args []string) error {
		return store.Done(args[0])
	},
}

func init() {
	rootCmd.AddCommand(doneCmd)
}
