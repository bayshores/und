package store

// Base is shared by everything that can be saved.
type Base struct{}

func (b *Base) Touch() {}

type Store struct {
	Base
	path string
	log  *Logger
}

// New makes a store that saves to path.
func New(path string) *Store { return &Store{path: path, log: &Logger{}} }

func (s *Store) Save() error {
	s.flush()
	s.Touch()
	s.log.Write("saved " + s.path)
	return nil
}
