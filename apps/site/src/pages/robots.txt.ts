import { homeUrl } from "../data/site";
import type { APIRoute } from "astro";

const AI_CRAWLERS = [
  "OAI-SearchBot",
  "ChatGPT-User",
  "GPTBot",
  "PerplexityBot",
  "Claude-SearchBot",
  "ClaudeBot",
  "Google-Extended",
  "Applebot-Extended",
  "CCBot",
];

const DISALLOW = ["/otel/", "/api/", "/_ch/", "/_replays/"];

const block = (agent: string) => [`User-agent: ${agent}`, "Allow: /", ...DISALLOW.map((path) => `Disallow: ${path}`)].join("\n");

export const GET: APIRoute = ({ site }) => {
  const body = [
    block("*"),
    ...AI_CRAWLERS.map(block),
    `Sitemap: ${new URL("sitemap.xml", homeUrl(site))}`,
    `Sitemap: ${new URL("docs/sitemap.xml", homeUrl(site))}`,
  ].join("\n\n");
  return new Response(`${body}\n`, {
    headers: { "Content-Type": "text/plain; charset=utf-8" },
  });
};
