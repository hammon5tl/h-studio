import { createElement, useState } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { ChatMarkdown } from "./ChatMarkdown";

const render = (text: string) =>
  renderToStaticMarkup(createElement(ChatMarkdown, { text, onCopy: () => {} }));

describe("chat Markdown", () => {
  it("parses headings and nested formatting without requiring blank lines", () => {
    const html = render(
      "# Heading\n## Subheading\nA **bold and *emphasized*** sentence with `inline code`.\n\n> A quotation\n\n---"
    );
    expect(html).toContain("<h1>Heading</h1>");
    expect(html).toContain("<h2>Subheading</h2>");
    expect(html).toContain("<strong>bold and <em>emphasized</em></strong>");
    expect(html).toContain("<code>inline code</code>");
    expect(html).toContain("<blockquote>");
    expect(html).toContain("<hr/>");
  });

  it("supports GFM tables, nested lists, task lists and strikethrough", () => {
    const html = render(
      "| Name | Value |\n| --- | ---: |\n| One | 1 |\n\n1. First\n   - Nested\n2. Second\n\n- [x] Complete\n- [ ] Pending\n\n~~Removed~~"
    );
    expect(html).toContain('class="chat-markdown-table"');
    expect(html).toContain("<table>");
    expect(html).toContain("<th>Name</th>");
    expect(html).toContain('<td style="text-align:right">1</td>');
    expect(html).toContain("<ol>");
    expect(html).toContain("<ul>");
    expect(html).toContain("Nested");
    expect(html).toContain('type="checkbox"');
    expect(html).toContain('disabled=""');
    expect(html).toContain("<del>Removed</del>");
  });

  it("keeps fenced and unfinished streaming code literal, with a copy action", () => {
    for (const ending of ["\n```", ""]) {
      const html = render(
        "```html\n<script>unsafe()</script>\n**literal**" + ending
      );
      expect(html).toMatch(/class="agent-code(?: [^"]*)?"/);
      expect(html).toContain("language-html");
      expect(html).toContain('aria-label="Copy code"');
      expect(html.replace(/<[^>]*>/g, "")).toContain(
        "&lt;script&gt;unsafe()&lt;/script&gt;"
      );
      expect(html).toContain("**literal**");
      expect(html).not.toContain("<script>");
      expect(html).not.toContain("<strong>");
    }
  });

  it("never interprets model HTML or executable, local and credentialed links", () => {
    const html = render(
      "<img src=x onerror=alert(1)>\n\n<script>bad()</script>\n\n[JS](javascript:alert%281%29) [Data](data:text/html,bad) [Local](file:///etc/passwd) [Credentials](https://user:password@example.com) [Source](https://example.com/docs)"
    );
    expect(html).toContain("&lt;img");
    expect(html).toContain("&lt;script&gt;");
    expect(html).not.toContain("<img");
    expect(html).not.toContain("<script>");
    expect(html).not.toContain('href="javascript:');
    expect(html).not.toContain('href="data:');
    expect(html).not.toContain('href="file:');
    expect(html).not.toContain("user:password");
    expect(html).toContain('href="https://example.com/docs"');
    expect(html).toContain('target="_blank" rel="noopener noreferrer"');
  });

  it("does not fetch images while displaying model output", () => {
    const html = render(
      "![Diagram](https://example.com/image.png) ![Unsafe](data:image/png;base64,a)"
    );
    expect(html).not.toContain("<img");
    expect(html).not.toContain("<link");
    expect(html).toContain('href="https://example.com/image.png"');
    expect(html).toContain("Image: Diagram");
    expect(html).not.toContain('href="data:');
  });
});

describe("syntax colors", () => {
  it("highlights fenced code without changing copy text or parsing HTML", () => {
    const html = renderToStaticMarkup(
      createElement(ChatMarkdown, {
        text: "```typescript\nconst count: number = 42;\n```",
        onCopy: () => {},
      })
    );
    expect(html).toContain("hljs-keyword");
    expect(html).toContain("hljs-number");
    expect(html).toContain("language-typescript");
  });
});

describe("streamed Markdown rendering", () => {
  it("resolves links and footnotes when a reply completes, also from inside quotes and lists", () => {
    // Static rendering cannot change props, so run the component behind memo twice with the same state.
    const { type: chatMarkdown } = ChatMarkdown as unknown as { type: typeof ChatMarkdown };
    const Completed = ({ text }: { text: string }) => {
      const [streaming, setStreaming] = useState(true);
      if (streaming) setStreaming(false);
      return chatMarkdown({ text, streaming, onCopy: () => {} });
    };
    for (const text of [
      "See [docs].\n\n[docs]: https://example.com",
      "See [docs].\n\n> [docs]: https://example.com",
      "See [docs].\n\n- [docs]: https://example.com",
      "See [docs].\n\n> 12) [docs]: https://example.com",
      "See [two words].\n\n> [two\n> words]: https://example.com",
      "See this[^1].\n\n> [^1]: A note",
    ]) expect(renderToStaticMarkup(createElement(Completed, { text })), text).not.toContain("[");
  });

  it("preserves literal text and safe syntax rendering inside fade leaves", () => {
    const html = renderToStaticMarkup(createElement(ChatMarkdown, {
      text: "A **bold** answer.\n\n```ts\nconst count = 42;\n```\n\n<script>unsafe()</script>",
      streaming: true, animateInitial: true, onCopy: () => {},
    }));
    expect(html).toContain("stream-text-fade");
    expect(html).toContain("hljs-keyword");
    expect(html).toContain('aria-label="Copy code"');
    expect(html.replace(/<[^>]*>/g, "")).toContain("const count = 42;");
    expect(html).not.toContain("<script>");
  });
  it("does not animate existing history when an active chat is opened", () => {
    const html = renderToStaticMarkup(createElement(ChatMarkdown, {text:"Already here", streaming:true, onCopy:()=>{}}));
    expect(html).not.toContain("stream-text-fade");
  });
});
