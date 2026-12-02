package cmd

import (
	"example.com/tasks/store"
	"github.com/spf13/cobra"
)

var remoteAddCmd = &cobra.Command{
	Use:  "add [url]",
	RunE: addRemote,
}

func init() {
	remoteCmd.AddCommand(remoteAddCmd)
}

func addRemote(cmd *cobra.Command, args []string) error {
	return store.AddRemote(args[0])
}
