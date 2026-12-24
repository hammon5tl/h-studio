import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import ReactMarkdown from "react-markdown";
import remarkGfm from "remark-gfm";
import { expect, it } from "vitest";
import { markdownBlocks } from "./markdownBlocks";

const message = `# Title

Text with **bold**, a [link](https://example.com) and ~~strike~~
on two lines.
| after | text |
| --- | :-: |
| 1 | 2 |

1. first

   its second paragraph
2. second
   - nested

10. later number

Setext
---
- item
- [x] done

* other list

**not a list**

> quote
lazy line

    indented code

    after a blank line

\`\`\`ts
const open = 1;

# not a heading
\`\`\`
<b>html</b>

***
~~~
never closed

- still code
`;
const render = (text: string) => renderToStaticMarkup(createElement(ReactMarkdown, {remarkPlugins: [remarkGfm]}, text));

it("splits a growing message like a fresh one and renders it like the whole", () => {
  let blocks: string[] = [];
  for (let end = 1; end <= message.length; end++) {
    const text = message.slice(0, end);
    blocks = markdownBlocks(text, blocks);
    expect(blocks).toEqual(markdownBlocks(text));
    if (text.endsWith("\n")) {
      expect(blocks.join("")).toBe(text);
      expect(blocks.map(render).join("\n")).toBe(render(text));
    }
  }
  expect(blocks.length).toBeGreaterThan(10);
});
