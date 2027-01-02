import { readFileSync } from "node:fs";
import { parse_project } from "../bindings/pkg-node/mimop_wasm";

/** The samples with one board. network.spec.ts runs the others. */
export function catalogue(file: string) {
  const entries: {id:string;file:string;size:number;projects:string[]}[] = JSON.parse(readFileSync(file,"utf8")).samples;
  return entries.flatMap(entry => entry.projects.flatMap(path => {
    const text = readFileSync(new URL("../samples/"+path,import.meta.url),"utf8");
    const project: {boards:string[];title:string;network?:unknown} = JSON.parse(parse_project(text));
    return project.network ? [] : {...entry,...project};
  }));
}
