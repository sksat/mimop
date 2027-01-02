import { memo, useRef, useState } from "react";
import { drawingFor } from "../nativeBoard";
import { getBoardInfo } from "../boards";
import { BoardPicture } from "@sksat/mimop-component-view";
import { ComponentIcon } from "../components/ComponentIcon";
import { Icon } from "../components/Icon";
import { componentTitle, kindOf } from "../connected/components";
import type { Sample } from "../samples";

const ProjectDetails = memo(function ProjectDetails({sample}: {sample: Sample}) {
  const boards = sample.network?.boards.map(({ board }) => board) ?? [sample.boards[0]];
  const names = [...new Set(boards)].map(board => {
    const count = boards.filter(other => other === board).length;
    return (count > 1 ? `${count} × ` : "") + getBoardInfo(board).displayName;
  });
  const drawing = drawingFor(boards[0]);
  return <>
    <span className="project-heading">{drawing && <BoardPicture {...drawing}/>}
      <span><span className="elf-sample-title">{sample.title}</span><br/>{names.join(", ")}</span>
    </span>
    <span className="elf-sample-description">{sample.description}</span>
    <span className="project-parts">{sample.components?.map(spec=>
      <span key={spec}><ComponentIcon id={kindOf(spec)?.id}/>{componentTitle(spec)}</span>)}</span>
  </>;
});

export function ProjectPicker({title, current, dirty, projects, disabled, denied, save, choose, create, open}: {
  title: string;
  current?: string;
  dirty: boolean;
  projects: Sample[];
  disabled: boolean;
  denied?: string;
  /** False when the user cancels. */
  save?: () => Promise<boolean>;
  choose: (sample: Sample) => void;
  create: () => void;
  open: (file: File) => void;
}) {
  const input = useRef<HTMLInputElement>(null);
  const menu = useRef<HTMLDivElement>(null);
  const [error,setError] = useState("");
  const close = () => menu.current?.hidePopover?.();
  return <>
    <button id="project-select" className="firmware-picker" popoverTarget="project-menu"
      aria-label={`Project: ${title}${dirty ? ", unsaved changes" : ""}`} disabled={!!denied} aria-description={denied}>
      <Icon name="folder"/><small>Project</small><span>{title}</span><Icon name="down"/>
      {dirty && <b aria-hidden="true">*</b>}
    </button>
    <div className="popup" id="project-menu" popover="auto" ref={menu}>
      <div className="elf-actions">
        <button disabled={disabled} onClick={()=>input.current?.click()}>Open…</button>
        <input hidden type="file" accept=".zip,.toml" aria-label="Project file" ref={input}
          disabled={disabled} onChange={event=>{
            const file = event.target.files?.[0];
            event.target.value = "";
            if (file) { close(); open(file); }
          }}/>
        <button disabled={!save || disabled} onClick={()=>{
          setError("");
          void save?.().then(saved=>{ if (saved) close(); }, e=>setError(String(e)));
        }}>Save…</button>
        <button disabled={disabled} onClick={()=>{ close(); create(); }}>New</button>
      </div>
      {error && <p role="alert">{error}</p>}
      {projects.length > 0 && <section className="elf-samples" aria-label="Sample projects">
        <h2>Sample projects</h2>
        {projects.map(sample=><button key={sample.id} className="elf-sample-row"
          data-sample-id={sample.id} aria-current={current===sample.id} aria-disabled={disabled}
          onClick={()=>{ if (!disabled) { close(); choose(sample); } }}>
          <ProjectDetails sample={sample}/>
        </button>)}
      </section>}
    </div>
  </>;
}

export function Unsaved({save, finish}: {save?:()=>Promise<boolean>; finish:(proceed:boolean)=>void}) {
  const [error,setError] = useState("");
  const [busy,setBusy] = useState(false);
  return <dialog ref={node=>{if (node && !node.open) node.showModal();}} aria-labelledby="unsaved-title"
    onCancel={event=>{event.preventDefault(); if (!busy) finish(false);}}>
    <h2 id="unsaved-title">Save changes to this project?</h2>
    {error && <p role="alert">{error}</p>}
    <div className="elf-actions">
      <button disabled={busy} onClick={()=>{
        if (!save) return setError("Load firmware before saving a project.");
        setBusy(true);
        void save().then(saved=>{ setBusy(false); if (saved) finish(true); },e=>{setBusy(false);setError(String(e));});
      }}>Save…</button>
      <button disabled={busy} onClick={()=>finish(true)}>Discard</button>
      <button disabled={busy} onClick={()=>finish(false)}>Cancel</button>
    </div>
  </dialog>;
}
