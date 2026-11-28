package store

func (s *Store) flush() {}

type Logger struct{}

func (l *Logger) Write(text string) {}
