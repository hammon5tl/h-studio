import { fromMarkdown } from "mdast-util-from-markdown";

/**
 * Split growing Markdown into top-level blocks, so a renderer can skip the
 * finished ones. Appending can only change the last block; `previous` lets the
 * next call parse from there instead of from the start of the message.
 */
export function markdownBlocks(text: string, previous: string[] = []): string[] {
  // A number alone can still become the next item of the list before it.
  const finished = previous.slice(0, /^ {0,3}\d+$/.test(previous.at(-1) ?? "") ? -2 : -1);
  const prefix = finished.join("");
  if (!text.startsWith(prefix)) return markdownBlocks(text);
  const tail = text.slice(prefix.length);
  // Cut at line starts: a block's own offset skips the indentation it may need.
  const starts = fromMarkdown(tail).children.slice(1)
    .map(node => tail.lastIndexOf("\n", node.position!.start.offset! - 1) + 1);
  return [...finished, ...[0, ...starts].map((start, index) => tail.slice(start, starts[index]))];
}
