import { render, screen, fireEvent, waitFor } from "@testing-library/react";
import { describe, it, expect } from "vitest";
import { App } from "../App";
import { demoSnapshot } from "../demo/snapshot";
import { parseWorkspace } from "./Workspace";
import { createSessionSnapshot, flushSessionSnapshot, stageSessionSnapshot } from "../shell/session-snapshot";
describe("workspace persistence",()=>{
 it("rejects external routes, invalid geometry and duplicate folder memberships",()=>{
  const w={version:1,windows:[{location:"/app/files",rect:{x:20,y:30,width:600,height:400},placement:"left",minimized:false}],folders:[]};
  expect(parseWorkspace(w).windows[0]?.placement).toBe("left");
  expect(()=>parseWorkspace({...w,windows:[{...w.windows[0],location:"//evil.test"}]})).toThrow();
  expect(()=>parseWorkspace({...w,windows:[{...w.windows[0],rect:{x:NaN,y:0,width:1,height:1}}]})).toThrow();
  expect(()=>parseWorkspace({...w,folders:[{id:"one",name:"One",apps:["files"]},{id:"two",name:"Two",apps:["files"]}]})).toThrow();
 });
 it("defaults the dock clearance off and parses it explicitly",()=>{
  const base={version:1,windows:[],folders:[]};
  expect(parseWorkspace(base).fullscreenChrome.dockClearance).toBe(false);
  expect(parseWorkspace({...base,fullscreenChrome:{hideTopbar:true,hideDock:false,dockClearance:true}}).fullscreenChrome)
    .toEqual({hideTopbar:true,hideDock:false,dockClearance:true,streamWindowButton:"menu"});
 });
 it("restores a saved window while preserving an explicit deep link",async()=>{
  localStorage.setItem("rumahl.demo.workspace",JSON.stringify({version:1,windows:[{location:"/app/files",rect:{x:20,y:30,width:600,height:400},placement:"left",minimized:false}],folders:[]}));
  render(<App snapshot={demoSnapshot} initialLocation="/app/store"/>);
  expect(await screen.findByRole("region",{name:"Files"})).toBeInTheDocument();
  expect(screen.getByRole("region",{name:"Store"})).toBeInTheDocument();
 });
 it("creates a folder from the launcher and retains it across a reload",async()=>{
  localStorage.setItem("rumahl.demo.shell-mode","launcher");
  const rendered=render(<App snapshot={demoSnapshot} initialLocation="/"/>);
  fireEvent.contextMenu(await waitFor(()=>{const element=document.querySelector<HTMLElement>(".launcher-board");expect(element).not.toBeNull();return element!;}));
  fireEvent.click(await screen.findByRole("menuitem",{name:"New folder"}));
  await waitFor(()=>expect(JSON.parse(localStorage.getItem("rumahl.demo.workspace")!).folders[0].name).toBe("New folder"));
  rendered.unmount();
  render(<App snapshot={demoSnapshot} initialLocation="/"/>);
  expect(await screen.findByRole("button",{name:"New folder"})).toBeInTheDocument();
  localStorage.removeItem("rumahl.demo.shell-mode");
 });
});

 it("restores encrypted live windows in addition to the saved workspace",async()=>{
  const win={id:"app:files",title:"Files",subtitle:"",location:"/app/files",minimized:false,rect:{x:20,y:30,width:600,height:400},placement:"floating" as const};
  stageSessionSnapshot(createSessionSnapshot(demoSnapshot.user.displayName,[win],"app:files","/app/files"));
  await flushSessionSnapshot();
  render(<App snapshot={demoSnapshot} initialLocation="/"/>);
  expect(await screen.findByRole("region",{name:"Files"})).toBeInTheDocument();
 });
