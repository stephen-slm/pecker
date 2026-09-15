import ReactMarkdown from "react-markdown"
import remarkGfm from "remark-gfm"

export default function ThreadMarkdown({ text, compact = false }: { text: string; compact?: boolean }) {
  return (
    <div className={`thread-markdown ${compact ? "compact" : ""}`}>
      <ReactMarkdown
        remarkPlugins={[remarkGfm]}
        skipHtml
        components={{
          a: ({ href, children }) => <a href={href} target="_blank" rel="noreferrer">{children}</a>,
          img: ({ alt }) => <span>{alt ? `[Image: ${alt}]` : "[Image]"}</span>,
        }}
      >
        {text}
      </ReactMarkdown>
    </div>
  )
}
