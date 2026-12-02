// Package store reads and writes the tasks kept in a file.
package store

// All gives every task.
func All() []string {
	return nil
}

// Add writes one task.
func Add(text string) error {
	return nil
}

// Done marks one task as done.
func Done(number string) error {
	return nil
}

// AddRemote remembers another copy of the list.
func AddRemote(url string) error {
	return nil
}
