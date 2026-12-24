import {
  Children,
  isValidElement,
  memo,
  useMemo,
  useEffect,
  useRef,
  type ReactNode,
} from "react";
import ReactMarkdown, { type Components } from "react-markdown";
import remarkGfm from "remark-gfm";
import rehypeHighlight from "rehype-highlight";
import { safeExternalUrl } from "./lib/agent";
import { ChatArtifact, artifactId } from "./ChatArtifact";
import { ChatPathReference } from "./ChatPathReference";
import { useChatReferences } from "./ChatReferences";
import { parseChatReference } from "./lib/chatReferences";
import { hostPathHref, markdownPath, pathFromHref } from "./lib/chatMentionLinks";
import { markdownBlocks } from "./lib/markdownBlocks";
import { Icon, type IconName } from "./icons";
import { Button } from "./ui";
import { StreamingContext, StreamingSpan, rehypeStreamingText } from "./StreamingText";
import "./chat-markdown.css";

function nodeText(node: ReactNode): string {
  return Children.toArray(node)
    .map((child) =>
      typeof child === "string" || typeof child === "number"
        ? String(child)
        : isValidElement<{ children?: ReactNode }>(child)
        ? nodeText(child.props.children)
        : ""
    )
    .join("");
}

/** A stable renderer keeps streamed labels and an open preview mounted on updates. */
function ChatMarkdownLink({children, href}: {children?: ReactNode; href?: string}) {
  const references = useChatReferences();
  const owned = artifactId(href);
  if (owned) return <ChatArtifact id={owned} fileName={typeof children === "string" ? children : "Attachment"} />;
  const path = href && pathFromHref(href);
  if (path) return references.remote ? <span>{children}</span> : <ChatPathReference path={path}>{children}</ChatPathReference>;
  const destination = href && parseChatReference(href);
  if (destination) {
    if (references.remote || references.targets.length === 0) return <span>{children}</span>;
    const target = references.targets.find(item => item.href === href);
    const icon: IconName = target?.icon || ({page:"grid", skill:"layers", plugin:"plug", model:"model", chat:"message", project:"folder"} as const)[destination.kind];
    return <button type="button" className="chat-inline-reference" onClick={() => references.open(href!)}><Icon name={icon}/><span>{children}</span></button>;
  }
  const safe = href && safeExternalUrl(href);
  return safe ? <a className="chat-inline-reference" href={safe} target="_blank" rel="noopener noreferrer"><Icon name="globe"/><span>{children}</span></a> : <span>{children}</span>;
}

function transformUrl(value: string) {
  if (artifactId(value) || parseChatReference(value) || pathFromHref(value)) return value;
  const path = markdownPath(value);
  return path ? hostPathHref(path) : safeExternalUrl(value) || "";
}

const remarkPlugins = [remarkGfm];
// react-markdown sets its plugins up again on every render. Share one
// highlighter, or each render registers and compiles every grammar again.
const highlight = rehypeHighlight({ detect: false });
const settledPlugins = [() => highlight];
const streamedPlugins = [() => highlight, rehypeStreamingText];

const MarkdownBlock = memo(function MarkdownBlock({ text, streamed, components }: { text: string; streamed: boolean; components: Components }) {
  return <ReactMarkdown remarkPlugins={remarkPlugins} rehypePlugins={streamed ? streamedPlugins : settledPlugins}
    urlTransform={transformUrl} components={components}>{text}</ReactMarkdown>;
});
// Link definitions and footnotes, which apply to the whole message even from
// inside a quote or a list.
const REFERENCES = /^[ \t>*+\-\d.)]*\[[^[\]]+\]:/m;

/** CommonMark/GFM rendered as React nodes; model HTML never becomes DOM. */
export const ChatMarkdown = memo(function ChatMarkdown({
  text,
  onCopy,
  streaming = false,
  animateInitial = false,
}: {
  text: string;
  onCopy: (text: string) => void;
  streaming?: boolean;
  animateInitial?: boolean;
}) {
  const mounted = useRef(false);
  const copy = useRef(onCopy);
  copy.current = onCopy;
  const hasStreamed = useRef(streaming);
  if (streaming) hasStreamed.current = true;
  useEffect(() => { mounted.current = true; }, []);
  const components = useMemo<Components>(() => ({
    span: StreamingSpan,
    a: ChatMarkdownLink,
    // Loading an image is a network request. Keep model-supplied images
    // as explicit links, rather than making requests during rendering.
    img: ({ alt, src }) => {
      const owned=typeof src==="string" && artifactId(src);
      if(owned)return <ChatArtifact id={owned} alt={alt}/>;
      const safe = typeof src === "string" && safeExternalUrl(src);
      const label = alt ? `Image: ${alt}` : "Image";
      return safe ? (
        <a className="chat-inline-reference" href={safe} target="_blank" rel="noopener noreferrer">
          <Icon name="image"/><span>{label}</span>
        </a>
      ) : (
        <span>{label}</span>
      );
    },
    pre: ({ children }) => {
      const child = Children.toArray(children)[0];
      const className = isValidElement<{ className?: string }>(child)
        ? child.props.className
        : undefined;
      const language = className?.match(/language-([a-z\d_+#.-]+)/i)?.[1];
      const code = nodeText(children);
      return (
        <div className="agent-code surface-inset">
          <div>
            <span>{language || "Code"}</span>
            <Button
              small
              icon="copy"
              ariaLabel="Copy code"
              title="Copy code"
              onClick={() => copy.current(code)}
            />
          </div>
          <pre>{children}</pre>
        </div>
      );
    },
    table: ({ children, ...props }) => {
      // Do not pass the parser's `node` object to a DOM element.
      const { node: _node, ...attributes } = props;
      return (
        <div className="chat-markdown-table">
          <table {...attributes}>{children}</table>
        </div>
      );
    },
  }), []);
  // Only the last block of a streamed message can still change. References
  // stay literal while streaming and resolve once the message is complete.
  const whole = !hasStreamed.current || (!streaming && REFERENCES.test(text));
  const blocks = useRef<string[]>([]);
  blocks.current = whole ? [text] : markdownBlocks(text, blocks.current);
  const animateNewNodes = mounted.current || animateInitial;
  const context = useMemo(() => ({ live: streaming, animateNewNodes }), [streaming, animateNewNodes]);
  return (
    <StreamingContext.Provider value={context}>
      <div className="agent-markdown chat-markdown">
        {blocks.current.map((block, index) => <MarkdownBlock key={index} text={block} streamed={hasStreamed.current} components={components} />)}
      </div>
    </StreamingContext.Provider>
  );
});
