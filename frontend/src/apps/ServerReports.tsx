import { useEffect, useState } from "react";
import { api, errorMessage } from "../lib/api";
import { href } from "../lib/router";
import { formatBytes } from "../lib/format";
import { Sparkline } from "../components/widgets/Sparkline";
import { useAuth } from "../store/auth";

function useReport<T>(path: string, revision = 0) {
  const [state, setState] = useState<{path: string; data?: T; error?: string}>({path});
  useEffect(() => {
    let active = true;
    const load = () => api<T>(path).then(
      data => { if (active) setState({path,data}); },
      e => { if (active) setState({path,error:errorMessage(e)}); }
    );
    void load();
    const timer = window.setInterval(load, 60000);
    return () => { active = false; clearInterval(timer); };
  }, [path,revision]);
  return state.path === path ? state : {path};
}

type Forecast = {mount:string; device:string; free:number; threshold:number; history:[number,number][]; days:number|null};

function collecting(v: Forecast): boolean {
  return v.history.length < 24 || v.history.at(-1)![0] - v.history[0]![0] < 86400;
}

/** One-card summary for Monitor: the soonest volume to reach its threshold. */
function ForecastSummary({rows, error}: {rows?: Forecast[]; error?: string}) {
  const trending = (rows ?? []).filter(v => v.days !== null).sort((a, b) => a.days! - b.days!);
  const soonest = trending[0];
  const steady = (rows ?? []).filter(v => v.days === null && !collecting(v));
  const waiting = (rows ?? []).filter(v => v.days === null && collecting(v));
  return <section className="card col-span-12 flex animate-enter flex-col gap-3 [animation-delay:.31s] xl:col-span-4">
    <h2 className="font-display text-base font-bold">Volume forecast</h2>
    {!rows ? <p className="text-sm text-muted" role="status">{error ?? "Reading volume history…"}</p>
    : soonest ? <>
      <p className="text-xs text-muted">At the current rate, <span className="font-mono">{soonest.mount}</span> reaches {soonest.threshold}% in about</p>
      <p className="flex items-baseline"><span className="font-display text-[44px] font-extrabold leading-none tabular-nums">{Math.ceil(soonest.days!)}</span><span className="ml-1.5 text-sm font-medium text-muted">{Math.ceil(soonest.days!) === 1 ? "day" : "days"}</span></p>
    </> : <>
      <p className="text-xs text-muted">{waiting.length === rows.length ? "Collecting at least 24 hours of history before forecasting" : "No volume is trending toward full"}</p>
      <p className="font-display text-2xl font-extrabold">{waiting.length === rows.length ? "Learning" : "Steady"}</p>
    </>}
    {rows && rows.length > 0 && <div className="flex flex-wrap gap-1.5">
      {rows.map(v => <a key={v.mount} href={href("storage",v.mount)} className={`rounded-full px-3 py-1 font-mono text-xs transition-colors hover:bg-line-soft ${v === soonest ? "bg-ink text-surface hover:bg-ink" : "bg-subtle text-body"}`}>{v.mount}</a>)}
    </div>}
    {steady[0] && <p className="mt-auto text-xs text-muted"><span className="font-mono">{steady[0].mount}</span> · {formatBytes(steady[0].free)} free, no declining trend</p>}
  </section>;
}
export function VolumeForecasts({mount, compact}: {mount?: string; compact?: boolean}) {
  const [revision, refresh] = useState(0);
  const [error, setError] = useState("");
  const isAdmin = useAuth(s => s.user?.role === "admin");
  const report = useReport<Forecast[]>("/pulse/volumes",revision);
  const rows = report.data?.filter(v => !mount || v.mount === mount);
  if (compact) return <ForecastSummary rows={rows} error={report.error} />;
  return <section className="card col-span-12">
    <h2 className="font-display text-base font-bold">Volume growth forecasts</h2>
    {(!rows || !rows.length) && <p role="status">{report.error ?? (rows ? "No matching mounted volumes." : "Reading volume history…")}</p>}
    {rows?.map(v => <article key={v.mount} className="flex flex-wrap items-center justify-between gap-3 border-b border-line-soft py-3 text-sm">
      <div><a className="font-semibold text-teal" href={href("storage",v.mount)}>{v.mount}</a> · {formatBytes(v.free)} free
        <p>{v.days === 0 ? "Threshold reached" : v.days !== null ? "Estimated " + Math.ceil(v.days) + " days to threshold" :
          v.history.length < 24 || v.history.at(-1)![0] - v.history[0]![0] < 86400 ? "Collecting at least 24 hours of history" : "No declining free-space trend"} · {v.threshold}% used</p></div>
      <Sparkline series={[{values:v.history.map(p=>p[1]),color:"var(--color-teal)"}]} width={140} height={34} label="Hourly free space"/>
      {mount && isAdmin && <form className="flex items-center gap-2" onSubmit={async e=>{
        e.preventDefault(); const percent = Number(new FormData(e.currentTarget).get("percent"));
        try { await api("/pulse/volumes",{method:"PUT",body:{mount,percent}}); setError(""); refresh(n=>n+1); }
        catch(err) {setError(errorMessage(err));}
      }}><label>Threshold (%) <input className="w-20" key={v.threshold} type="number" name="percent" min="1" max="99" required defaultValue={v.threshold}/></label><button className="btn btn-secondary btn-sm">Save</button></form>}
    </article>)}
    {error && <p role="alert">{error}</p>}
  </section>;
}

type Hardware = { hardware:{cpu:{virtualization:string|null};gpus:{name:string;driver:string|null}[];notes:{title:string;detail:string}[]};
  kvmDevice:boolean;smartAvailable:boolean;power:{measured:boolean;watts:number|null;detail:string}|null };
export function HardwareReport() {
  const {data,error} = useReport<Hardware>("/system/compatibility");
  return <section className="card"><h2 className="font-display text-base font-bold">Hardware compatibility</h2>
    {!data ? <p role="status">{error ?? "Probing hardware…"}</p> : <dl className="mt-3 grid gap-2 text-sm">
      <div><dt className="font-semibold">Storage health</dt><dd>{data.smartAvailable ? "SMART tooling detected. See Storage for measured drive health." : "SMART tooling unavailable."}</dd></div>
      <div><dt className="font-semibold">Virtualization</dt><dd>{data.kvmDevice ? "KVM device detected" : "KVM device unavailable"} · {data.hardware.cpu.virtualization ?? "CPU virtualization flags unavailable"}</dd></div>
      <div><dt className="font-semibold">Graphics</dt><dd>{data.hardware.gpus.map(g=>g.name + " · " + (g.driver ?? "driver unknown")).join(", ") || "No GPU detected"}</dd></div>
      <div><dt className="font-semibold">Power monitoring</dt><dd>{data.power?.measured ? "Measured " + data.power.watts + " W" : data.power?.detail ?? "No power measurement available"}</dd></div>
      {data.hardware.notes.map(n=><div key={n.title}><dt>{n.title}</dt><dd className="text-muted">{n.detail}</dd></div>)}
    </dl>}
  </section>;
}

export function RecoveryCoverage({stack}:{stack:string}) {
  const {data,error} = useReport<{folders:{mount:string;jobs:string[];lastDrill:number|null}[]}>("/stacks/"+encodeURIComponent(stack)+"/coverage");
  return <section><h3 className="font-semibold">Recovery coverage</h3>
    {!data ? <p role="status">{error ?? "Reading container mounts…"}</p> : !data.folders.length ? <p>No persistent folders found in deployed containers.</p> :
      <ul className="divide-y divide-line-soft">{data.folders.map(f=><li className="py-2 text-sm" key={f.mount}><strong>{f.mount}</strong>
        <div>{f.jobs.length ? "Included in " + f.jobs.join(", ") : "Missing from enabled backup jobs"}</div>
        <div>Last verified restore · {f.lastDrill ? new Date(f.lastDrill*1000).toLocaleString() : "No recorded drill"}</div></li>)}</ul>}
  </section>;
}

type Changes = {changes:{field:string;before:string|null;after:string|null}[];persistent:boolean};
export function UpgradePreview({stack,draft}:{stack:string;draft:string}) {
  const [result,setResult] = useState<Changes|null>(null);
  const [error,setError] = useState("");
  useEffect(()=>{
    let active=true; setResult(null); setError("");
    const timer=window.setTimeout(()=>{void api<Changes>("/stacks/"+encodeURIComponent(stack)+"/preview",{body:{compose:draft}}).then(
      r=>{if(active)setResult(r);},e=>{if(active)setError(errorMessage(e));}
    );},300);
    return ()=>{active=false;clearTimeout(timer);};
  },[stack,draft]);
  return <section className="rounded-xl bg-subtle p-3 text-sm"><h3 className="font-semibold">Upgrade preview</h3>
    {!result ? <p role="status">{error || "Comparing with the installed configuration…"}</p> : <>
      {result.changes.length ? result.changes.map(c=><div className="border-b border-line-soft py-2" key={c.field}><strong>{c.field}</strong>
        <div className="grid grid-cols-2 gap-2"><pre className="whitespace-pre-wrap break-all">Before · {c.before ?? "Absent"}</pre><pre className="whitespace-pre-wrap break-all">After · {c.after ?? "Removed"}</pre></div></div>) : <p>Image references, ports, mounts and permissions are unchanged.</p>}
      {result.persistent && <p className="mt-2">An updated app can modify its stored data. A Compose revision restores configuration only. Check the latest verified backup before redeploying.</p>}
    </>}
  </section>;
}
