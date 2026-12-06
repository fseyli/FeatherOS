import { api, errorMessage } from "../lib/api";
import { useEffect, useState, type ReactNode } from "react";
import { openSocket } from "../lib/socket";
import type { RunEvent, StackAction } from "../lib/types";
import { Icon } from "./icons";
import { Modal, Notice, OutputConsole } from "./ui";

export interface RunRequest {
  stack: string;
  action: StackAction;
  title: string;
}

const VERBS: Record<StackAction, string> = {
  up: "Deploying",
  start: "Starting",
  stop: "Stopping",
  restart: "Restarting",
  pull: "Pulling images for",
  update: "Updating",
  down: "Removing containers of",
};

type Status = "running" | "ok" | "failed";

/** Runs a compose action over a WebSocket and shows its live output. */
export function RunDialog({
  request,
  onClose,
  onFinished,
  doneAction,
}: {
  request: RunRequest | null;
  onClose: () => void;
  onFinished?: (ok: boolean) => void;
  doneAction?: ReactNode;
}) {
  const [lines, setLines] = useState<{ stream: string; text: string }[]>([]);
  const [status, setStatus] = useState<Status>("running");
  const [message, setMessage] = useState<string | null>(null);

  const [approved,setApproved] = useState<RunRequest|null>(null);
  const [preview,setPreview] = useState<{images:{service:string;reference:string;installed:string[];candidate:string|null}[];permissions:{label:string;detail:string}[]}|null>(null);
  const reviewing = request?.action === "update" && approved !== request;
  useEffect(() => {
    if (!reviewing || !request) return;
    let active = true;
    setPreview(null); setMessage(null);
    void api<NonNullable<typeof preview>>("/stacks/"+encodeURIComponent(request.stack)+"/image-preview").then(
      data=>{if(active)setPreview(data);}, e=>{if(active)setMessage(errorMessage(e));}
    );
    return ()=>{active=false;};
  },[request,reviewing]);
  useEffect(() => {
    if (!request || reviewing) return;
    setLines([]);
    setStatus("running");
    setMessage(null);
    let finished = false;
    const finish = (ok: boolean, text: string | null) => {
      if (finished) return;
      finished = true;
      setStatus(ok ? "ok" : "failed");
      setMessage(text);
      onFinished?.(ok);
    };

    const ws = openSocket(`/stacks/${encodeURIComponent(request.stack)}/run?action=${request.action}`);
    ws.onmessage = (e) => {
      const event = JSON.parse(e.data as string) as RunEvent;
      if (event.type === "line") {
        // docker compose reports progress on stderr; only real errors fail the run.
        setLines((prev) => [...prev, { stream: event.stream === "stderr" ? "stdout" : event.stream, text: event.text }]);
      } else if (event.type === "done") {
        finish(event.code === 0, event.code === 0 ? null : `docker compose exited with code ${event.code}`);
        ws.close();
      } else if (event.type === "error") {
        finish(false, event.message);
        ws.close();
      }
    };
    ws.onclose = () => finish(false, "The connection closed before the action finished. It may still be running on the server.");
    return () => {
      finished = true;
      ws.onclose = null;
      ws.close();
    };
    // onFinished is intentionally not a dependency: a new callback must not restart the run.
  }, [request,reviewing]);

  if (reviewing) return <Modal open onClose={onClose} width={760} title={"Review update · " + request.title} footer={<>
    <button className="btn btn-secondary" onClick={onClose}>Close</button>
    <button className="btn" disabled={!preview && !message} onClick={()=>setApproved(request)}>Pull and redeploy</button></>}>
    {message && <Notice tone="error">{message}</Notice>}
    {!message && !preview && <p>Looking up image versions…</p>}
    {preview?.images.map(i=><section className="mb-3 text-sm" key={i.service}><strong>{i.service} · {i.reference}</strong>
      <p className="break-all">Installed · {i.installed.join(", ") || "Unavailable"}</p><p className="break-all">Registry · {i.candidate ?? "Unavailable"}</p></section>)}
    <p className="text-sm">This update keeps the configured ports, mounts and permissions. An app can migrate its data on startup. Restoring a Compose revision alone cannot undo that migration.</p>
    {preview?.permissions.map((p,i)=><p key={i} className="text-xs">{p.label} · {p.detail}</p>)}
    </Modal>;
  return (
    <Modal
      open={request !== null}
      onClose={onClose}
      width={760}
      title={request ? `${status === "running" ? VERBS[request.action] : status === "ok" ? "Finished" : "Failed"} ${request.title}` : ""}
      subtitle={request ? `docker compose · ${request.stack}` : undefined}
      footer={
        <>
          {status === "ok" && doneAction}
          <button type="button" className={status === "running" ? "btn btn-secondary" : "btn"} onClick={onClose}>
            {status === "running" ? "Run in background" : "Close"}
          </button>
        </>
      }
    >
      <div className="flex flex-col gap-3">
        {status === "running" && (
          <div className="flex items-center gap-2.5 text-[13px] text-body">
            <span className="live-dot" />
            Working… this can take a few minutes while images download.
          </div>
        )}
        {status === "ok" && (
          <Notice tone="ok">
            <span className="inline-flex items-center gap-2">
              <Icon name="check" size={16} /> Done.
            </span>
          </Notice>
        )}
        {status === "failed" && message && <Notice tone="error">{message}</Notice>}
        <OutputConsole lines={lines} />
      </div>
    </Modal>
  );
}
