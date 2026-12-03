package cmd

import "github.com/spf13/cobra"

// remoteCmd only holds the commands for other copies of the list.
var remoteCmd = &cobra.Command{
	Use:   "remote",
	Short: "Other copies of the list.",
}

func init() {
	rootCmd.AddCommand(remoteCmd)
}
