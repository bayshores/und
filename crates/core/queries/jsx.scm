; Extra patterns for files that can contain JSX (.tsx, .jsx, .js).
; <Button /> counts as a use of `Button`. The Rust code drops lowercase
; names such as <div>, because those are HTML tags, not components.

(jsx_opening_element name: (identifier) @name) @ref.jsx
(jsx_self_closing_element name: (identifier) @name) @ref.jsx
