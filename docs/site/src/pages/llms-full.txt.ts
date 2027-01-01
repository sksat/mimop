import type { APIRoute } from "astro";
import { getCollection } from "astro:content";
import { markdown } from "../repository.mjs";

export const GET: APIRoute = async () => {
  const entries = (await getCollection("docs")).filter((entry) => entry.id !== "ja");
  entries.sort((a, b) => Number(b.id === "index") - Number(a.id === "index") || a.id.localeCompare(b.id));
  return new Response(entries.map(markdown).join("\n\n"));
};
