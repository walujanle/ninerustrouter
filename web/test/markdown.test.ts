import assert from "node:assert/strict";
import test from "node:test";
import { createSSRApp, h } from "vue";
import { renderToString } from "vue/server-renderer";

import { renderMarkdown } from "../src/views/chat/markdown.ts";

const html = async (source: string) =>
	(
		await renderToString(
			createSSRApp({ render: () => h("div", renderMarkdown(source, "pre")) }),
		)
	)
		.replace(/<!--.*?-->/g, "")
		.replace(/^<div>|<\/div>$/g, "");

test("a table renders with its alignment and inline text", async () => {
	assert.equal(
		await html("| # | Price |\n|:-|-:|\n| 1 | **$2** or \\| |"),
		'<div class="table-scroll"><table><thead><tr>' +
			'<th style="text-align:left;">#</th><th style="text-align:right;">Price</th>' +
			"</tr></thead><tbody><tr>" +
			'<td style="text-align:left;">1</td>' +
			'<td style="text-align:right;"><strong>$2</strong> or |</td>' +
			"</tr></tbody></table></div>",
	);
});

test("markup in a reply stays text", async () => {
	const shown = await html(
		"<img src=x onerror=alert(1)>\n\nhi <script>alert(1)</script> &lt;b&gt;",
	);
	assert.doesNotMatch(shown, /<(img|script|b)\b/);
	assert.match(shown, /&lt;img src=x onerror=alert\(1\)&gt;/);
	assert.match(shown, /&lt;b&gt;/);
	assert.doesNotMatch(shown, /&amp;lt;/);
});

test("only web and mail addresses become links", async () => {
	assert.equal(
		await html(
			"[a](javascript:alert(1)) [b](/dashboard) [c](data:text/html,x)",
		),
		"<p><span>a</span> <span>b</span> <span>c</span></p>",
	);
	assert.equal(
		await html("[q](https://a.com/?x=1&amp;y=2)"),
		'<p><a href="https://a.com/?x=1&amp;y=2" target="_blank" rel="noopener noreferrer">q</a></p>',
	);
	// The scheme can be hidden behind entities.
	assert.doesNotMatch(await html("[a](java&#115;cript:alert(1))"), /<a /);
});

test("an image is a link, so nothing loads by itself", async () => {
	const shown = await html("![chart](https://x.com/a.png?q=secret)");
	assert.doesNotMatch(shown, /<img/);
	assert.match(
		shown,
		/<a href="https:\/\/x\.com\/a\.png\?q=secret".*>chart<\/a>/,
	);
});

test("entities are decoded in text and kept in code", async () => {
	assert.equal(
		await html("A &amp; B &#8364; &unknown; `&amp;`"),
		"<p>A &amp; B € &amp;unknown; <code>&amp;amp;</code></p>",
	);
});

test("line breaks, lists and tasks keep their shape", async () => {
	assert.equal(await html("a\nb"), "<p>a<br>b</p>");
	assert.equal(await html("a<br>b"), "<p>a<br>b</p>");
	assert.equal(
		await html("3. x\n4. y"),
		'<ol start="3"><li>x</li><li>y</li></ol>',
	);
	assert.match(
		await html("- [x] done"),
		/<li class="task"><input type="checkbox" checked disabled>done<\/li>/,
	);
});

test("a code block that is still arriving is already code", async () => {
	assert.equal(
		await html("```ts title\nconst a = 1;"),
		'<pre code="const a = 1;" language="ts"></pre>',
	);
});

test("a heading in a reply ranks below the page title", async () => {
	assert.equal(await html("# Top"), '<h3 data-depth="1">Top</h3>');
});
