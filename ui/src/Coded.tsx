// Text in which names of code are written between backticks, like
// `Store.save`. The backticks are taken out and the names shown as code.

export function Coded({ text }: { text: string }) {
  return <>{text.split("`").map((part, index) => (index % 2 ? <code key={index}>{part}</code> : part))}</>;
}
