interface RelayField {
	key: string;
	label: string;
	placeholder: string;
	hint: string;
	link?: string;
	secret?: boolean;
	required?: boolean;
	initial?: string;
}

export interface Relay {
	id: string;
	name: string;
	icon: string;
	iconClass: string;
	/** What to know before choosing this host. */
	facts: string[];
	tokenSteps?: string[];
	fields: RelayField[];
}

/** Hosts a relay can be deployed to. `fields` keys are the API's body keys. */
export const RELAYS: Relay[] = [
	{
		id: "cloudflare",
		name: "Cloudflare",
		icon: "cloud",
		iconClass: "text-orange-500",
		facts: [
			"Runs as a Cloudflare Worker.",
			"Free tier: 100,000 requests a day.",
		],
		tokenSteps: [
			"Open My Profile, API Tokens, Create Token.",
			"Under Custom Token, choose Get started.",
			"Permissions: Account, Workers Scripts, Edit.",
			"Account Resources: Include, your account.",
			"Continue to summary, then Create Token.",
		],
		fields: [
			{
				key: "accountId",
				label: "Account ID",
				placeholder: "your-cloudflare-account-id",
				hint: "Shown on the Cloudflare dashboard overview page.",
				required: true,
			},
			{
				key: "apiToken",
				label: "API token",
				placeholder: "your-cloudflare-api-token",
				hint: "Needs the Workers Scripts: Edit permission. Used once, not stored.",
				link: "https://dash.cloudflare.com/profile/api-tokens",
				secret: true,
				required: true,
			},
			{
				key: "projectName",
				label: "Worker name",
				placeholder: "my-relay",
				hint: "Leave empty to generate a name.",
				initial: "cloudflare-relay",
			},
		],
	},
	{
		id: "vercel",
		name: "Vercel",
		icon: "cloud_upload",
		iconClass: "text-blue-500",
		facts: [
			"Runs as a Vercel edge function. Deploying can take a minute.",
			"Free tier: 100 GB of bandwidth a month.",
		],
		fields: [
			{
				key: "vercelToken",
				label: "API token",
				placeholder: "your-vercel-api-token",
				hint: "Used once, not stored.",
				link: "https://vercel.com/account/tokens",
				secret: true,
				required: true,
			},
			{
				key: "projectName",
				label: "Project name",
				placeholder: "my-relay",
				hint: "Leave empty to generate a name.",
				initial: "vercel-relay",
			},
		],
	},
	{
		id: "deno",
		name: "Deno",
		icon: "terminal",
		iconClass: "text-green-500",
		facts: [
			"Runs on Deno Deploy.",
			"Free tier: 1 million requests and 100 GiB of outbound traffic a month.",
		],
		tokenSteps: [
			"Open console.deno.com and pick your organization.",
			"Go to Settings, Organization Tokens.",
			"Create an organization token. It starts with ddo_.",
		],
		fields: [
			{
				key: "denoToken",
				label: "Organization token",
				placeholder: "ddo_xxxxxxxxxxxxxxxx",
				hint: "Used once, not stored.",
				link: "https://console.deno.com",
				secret: true,
				required: true,
			},
			{
				key: "orgDomain",
				label: "Organization domain",
				placeholder: "your-org.deno.net",
				hint: "The relay address becomes https://my-relay.your-org.deno.net.",
				required: true,
			},
			{
				key: "projectName",
				label: "App name",
				placeholder: "deno-relay",
				hint: "Leave empty to generate a name.",
			},
		],
	},
	{
		id: "netlify",
		name: "Netlify",
		icon: "dns",
		iconClass: "text-teal-500",
		facts: [
			"Responses are buffered, so a stream arrives in one piece.",
			"A request can run for at most 60 seconds.",
			"Free tier: 125,000 function calls and 100 GB of bandwidth a month.",
		],
		tokenSteps: [
			"Open app.netlify.com, User settings, Applications.",
			"Under Personal access tokens, create a token.",
		],
		fields: [
			{
				key: "netlifyToken",
				label: "Personal access token",
				placeholder: "your-netlify-personal-access-token",
				hint: "Used once, not stored.",
				link: "https://app.netlify.com/user/applications",
				secret: true,
				required: true,
			},
			{
				key: "projectName",
				label: "Site name",
				placeholder: "netlify-relay",
				hint: "Becomes the site's subdomain. Leave empty to generate a name.",
			},
		],
	},
];
