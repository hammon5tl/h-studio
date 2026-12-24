import { fromMarkdown } from "mdast-util-from-markdown";
interface MarkdownNode {type: string; url?: string; identifier?: string; alt?: string | null; value?: string; children?: MarkdownNode[]; position?: {start: {offset?: number}; end: {offset?: number}}}
export interface MessageArtifactReference {id: string; fileName?: string; alt?: string}
const ownArtifact = /^hstudio-artifact:([0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12})$/i;
/** Move only actual Markdown artifact nodes, preserving literal/code examples. */
export function messageArtifacts(text: string) {
  if (!/hstudio-artifact:/i.test(text)) return {content: text.trim(), artifacts: []};
  const artifacts = new Map<string, MessageArtifactReference>();
  const removals: [number, number][] = [];
  const definitions = new Map<string, string>();
  const root = fromMarkdown(text);
  const indexDefinitions = (node: MarkdownNode) => {
    if (node.type === "definition" && node.identifier && node.url && !definitions.has(node.identifier)) definitions.set(node.identifier, node.url);
    node.children?.forEach(indexDefinitions);
  };
  indexDefinitions(root);
  const label = (node: MarkdownNode): string => node.value || node.children?.map(label).join("") || "";
  function visit(node: MarkdownNode) {
    const reference = node.type === "linkReference" || node.type === "imageReference";
    const url = reference && node.identifier ? definitions.get(node.identifier) : node.url;
    const id = (node.type === "link" || node.type === "image" || reference) && url?.match(ownArtifact)?.[1];
    const start = node.position?.start.offset, end = node.position?.end.offset;
    if (id && start !== undefined && end !== undefined) {
      artifacts.set(id, node.type === "image" || node.type === "imageReference" ? {id, alt: node.alt || undefined} : {id, fileName: label(node) || undefined});
      removals.push([start, end]);
    } else node.children?.forEach(visit);
  }
  visit(root);
  let content = text;
  for (const [start, end] of removals.sort((a, b) => b[0] - a[0])) content = content.slice(0, start) + content.slice(end);
  return {content: content.trim(), artifacts: [...artifacts.values()]};
}
