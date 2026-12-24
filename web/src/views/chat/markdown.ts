import { lexer, type Token, type Tokens } from "marked";
import { type Component, h, type VNodeChild } from "vue";

const ENTITIES: Record<string, string> = {
	amp: "&",
	lt: "<",
	gt: ">",
	quot: '"',
	apos: "'",
	nbsp: "\u00a0",
	copy: "\u00a9",
	reg: "\u00ae",
	trade: "\u2122",
	hellip: "\u2026",
	ndash: "\u2013",
	mdash: "\u2014",
	lsquo: "\u2018",
	rsquo: "\u2019",
	ldquo: "\u201c",
	rdquo: "\u201d",
	bull: "\u2022",
	middot: "\u00b7",
	times: "\u00d7",
	deg: "\u00b0",
	plusmn: "\u00b1",
	rarr: "\u2192",
	larr: "\u2190",
	euro: "\u20ac",
	pound: "\u00a3",
};

/** The lexer leaves entities for a browser to resolve, but Vue escapes text. */
export function decodeEntities(text: string): string {
	return text.replace(
		/&(?:#(\d{1,7})|#x([\da-f]{1,6})|([a-z]{2,6}));/gi,
		(entity, decimal, hex, name) => {
			if (name) return ENTITIES[name] ?? entity;
			const code = decimal ? Number(decimal) : Number.parseInt(hex, 16);
			return code > 0 && code <= 0x10ffff ? String.fromCodePoint(code) : entity;
		},
	);
}

/** Only a web or mail address becomes a link. `javascript:` stays text. */
export function safeHref(href: string): string | null {
	return /^(https?:\/\/|mailto:)/i.test(href) && URL.canParse(href)
		? href
		: null;
}

function link(href: string, content: VNodeChild[], title?: string | null) {
	const address = safeHref(href);
	if (!address) return h("span", content);
	return h(
		"a",
		{
			href: address,
			title: title ? decodeEntities(title) : undefined,
			target: "_blank",
			rel: "noopener noreferrer",
		},
		content,
	);
}

/**
 * Turn a reply into Vue nodes. Nothing in it is used as HTML, so a reply
 * cannot add markup or scripts to the dashboard.
 */
export function renderMarkdown(
	source: string,
	codeBlock: Component | string,
): VNodeChild[] {
	const all = (tokens: Token[] = []): VNodeChild[] => tokens.map(render);

	const cell = (tag: "th" | "td", { tokens, align }: Tokens.TableCell) =>
		h(tag, { style: align ? { textAlign: align } : undefined }, all(tokens));

	function render(token: Token): VNodeChild {
		switch (token.type) {
			case "space":
			case "def":
				return null;
			case "paragraph":
				return h("p", all(token.tokens));
			case "heading": {
				// The page already has an h1, and a dialog title is an h2.
				const level = Math.min(token.depth + 2, 6);
				return h(`h${level}`, { "data-depth": token.depth }, all(token.tokens));
			}
			case "strong":
			case "em":
			case "del":
			case "blockquote":
				return h(token.type, all(token.tokens));
			case "hr":
			case "br":
				return h(token.type);
			case "code":
				return h(codeBlock, {
					code: token.text,
					language: token.lang?.split(/\s/)[0] ?? "",
				});
			case "codespan":
				return h("code", token.text);
			case "checkbox":
				return h("input", {
					type: "checkbox",
					checked: token.checked,
					disabled: true,
				});
			case "list": {
				const { ordered, start, items } = token as Tokens.List;
				return h(
					ordered ? "ol" : "ul",
					ordered && start !== 1 ? { start } : {},
					items.map((item) =>
						h("li", item.task ? { class: "task" } : {}, all(item.tokens)),
					),
				);
			}
			case "table": {
				const { header, rows } = token as Tokens.Table;
				return h("div", { class: "table-scroll" }, [
					h("table", [
						h(
							"thead",
							h(
								"tr",
								header.map((item) => cell("th", item)),
							),
						),
						h(
							"tbody",
							rows.map((row) =>
								h(
									"tr",
									row.map((item) => cell("td", item)),
								),
							),
						),
					]),
				]);
			}
			case "link": {
				const { href, title, tokens, text, autolink } = token as Tokens.Link;
				return autolink
					? link(href, [text])
					: link(decodeEntities(href), all(tokens), title);
			}
			case "image":
				// Loading it would tell its site that the reply was read, and the
				// address can carry text from the chat. The user can open the link.
				return link(decodeEntities(token.href), [
					decodeEntities(token.text) || token.href,
				]);
			case "html":
				return /^<br\s*\/?>$/i.test(token.text.trim())
					? h("br")
					: token.block
						? h("p", token.text.trim())
						: token.text;
			case "escape":
				return token.text;
			case "text":
				return token.tokens ? all(token.tokens) : decodeEntities(token.text);
			default:
				return token.raw;
		}
	}

	return all(lexer(source, { gfm: true, breaks: true }));
}
