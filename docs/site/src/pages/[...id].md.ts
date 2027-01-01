import type { APIRoute, GetStaticPaths } from "astro";
import { getCollection } from "astro:content";
import { markdown } from "../repository.mjs";

export const getStaticPaths = (async () =>
  (await getCollection("docs")).map((entry) => ({ params: { id: entry.id }, props: { entry } }))) satisfies GetStaticPaths;

export const GET: APIRoute = ({ props }) => new Response(markdown(props.entry));
