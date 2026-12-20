import { memo, useRef, useState, type ComponentProps } from "react";
import Markdown, { type Components } from "react-markdown";
import rehypeHighlight from "rehype-highlight";
import remarkGfm from "remark-gfm";
import { all } from "lowlight";
import { Check, Copy } from "lucide-react";
import { useT } from "@/lib/prefs";
import { cn } from "@/lib/utils";

const remarkPlugins = [remarkGfm];
// Only fenced blocks with a language are highlighted: guessing across 190 grammars on every live draft is too slow.
const rehypePlugins: ComponentProps<typeof Markdown>["rehypePlugins"] = [
  [rehypeHighlight, { languages: all, detect: false }],
];

function CodeBlock({ node, children }: ComponentProps<"pre"> & { node?: { children: unknown[] } }) {
  const t = useT();
  const ref = useRef<HTMLPreElement>(null);
  const [copied, setCopied] = useState(false);
  const code = node?.children[0] as { properties?: { className?: string[] } } | undefined;
  const lang = code?.properties?.className?.find((c) => c.startsWith("language-"))?.slice(9);

  return (
    <figure className="code-block">
      <figcaption>
        <span>{lang ?? "text"}</span>
        <button
          type="button"
          onClick={() => {
            void navigator.clipboard.writeText(ref.current?.innerText ?? "").then(() => {
              setCopied(true);
              setTimeout(() => setCopied(false), 1500);
            });
          }}
        >
          {copied ? <Check /> : <Copy />}
          {copied ? t("md.copied") : t("md.copy")}
        </button>
      </figcaption>
      <pre ref={ref}>{children}</pre>
    </figure>
  );
}

const components: Components = {
  pre: CodeBlock,
  a: ({ node: _, ...props }) => <a {...props} target="_blank" rel="noreferrer" />,
  table: ({ node: _, ...props }) => (
    <div className="table-wrap">
      <table {...props} />
    </div>
  ),
};

/** Agent output: GitHub-flavored Markdown with highlighted code. Memoized because the feed re-renders on every stream event. */
export const Md = memo(function Md({ text, className }: { text: string; className?: string }) {
  return (
    <div className={cn("md", className)}>
      <Markdown remarkPlugins={remarkPlugins} rehypePlugins={rehypePlugins} components={components}>
        {text}
      </Markdown>
    </div>
  );
});
