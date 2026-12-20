import path from "node:path";
import type { HealthState } from "../../shared/types.ts";

export interface Proc {
  pid: number;
  ppid: number;
  name: string;
  cmd: string;
  /** CPU seconds used since the process started. */
  cpu: number;
}

/** No output for this long starts the checks. */
export const QUIET_MS = 45_000;
/** No output and no CPU for this long counts as possibly stuck. */
export const STALL_MS = 4 * 60_000;
/** Less than this share of one core is treated as idle. */
const IDLE_CPU = 0.02;

// Prompts a CLI prints when it wants a person: nobody can answer them in a non-interactive run.
const PROMPT_RE =
  /\(y\/n\)|\[y\/n\]|\[Y\/n\]|\[y\/N\]|press (enter|any key|return)|continue\?|proceed\?|password:|passphrase|sign in|log ?in to|authenticate|device code|open (this|the following) (url|link)|waiting for (input|approval|confirmation)|approve\?/i;

export function promptHint(text: string): string | null {
  // A prompt is the last thing a CLI prints before it waits: older lines are output it has moved past.
  const lines = text
    .trimEnd()
    .split(/\r?\n/)
    .slice(-3)
    .filter((l) => PROMPT_RE.test(l));
  return lines.length ? lines.at(-1)!.trim().slice(0, 160) : null;
}

export function classify(i: {
  now: number;
  lastOutputAt: number;
  cpuShare: number | null;
  text: string;
}): HealthState | null {
  const quiet = i.now - i.lastOutputAt;
  if (quiet < QUIET_MS) return null;
  // A process that uses CPU is working, whatever it printed before.
  if (i.cpuShare !== null && i.cpuShare >= IDLE_CPU) return "busy";
  if (promptHint(i.text)) return "waiting";
  // Without a CPU reading, silence alone is not enough to call it stuck.
  if (i.cpuShare !== null && quiet >= STALL_MS) return "stalled";
  return "quiet";
}

/** `root` and every process below it. */
export function tree(procs: Proc[], root: number): Proc[] {
  const kids = new Map<number, Proc[]>();
  for (const p of procs) {
    if (p.pid === p.ppid) continue;
    const list = kids.get(p.ppid);
    if (list) list.push(p);
    else kids.set(p.ppid, [p]);
  }
  const out: Proc[] = [];
  const seen = new Set<number>();
  const visit = (pid: number) => {
    if (seen.has(pid)) return;
    seen.add(pid);
    const self = procs.find((p) => p.pid === pid);
    if (self) out.push(self);
    for (const k of kids.get(pid) ?? []) visit(k.pid);
  };
  visit(root);
  return out;
}

/** CPU cores used between two readings of the same tree. A process born in between counts from zero. */
export function cpuShare(before: Map<number, number>, after: Proc[], ms: number): number {
  if (ms <= 0) return 0;
  let used = 0;
  for (const p of after) used += Math.max(0, p.cpu - (before.get(p.pid) ?? 0));
  return used / (ms / 1000);
}

/** Output of the PowerShell query below: Win32_Process rows as JSON, times in 100 ns units. */
export function parseCim(json: string): Proc[] {
  const raw = JSON.parse(json || "[]");
  return (Array.isArray(raw) ? raw : [raw]).map((r: Record<string, number | string | null>) => ({
    pid: Number(r.ProcessId),
    ppid: Number(r.ParentProcessId),
    name: String(r.Name ?? ""),
    cmd: String(r.Cmd ?? ""),
    cpu: (Number(r.KernelModeTime ?? 0) + Number(r.UserModeTime ?? 0)) / 1e7,
  }));
}

/** `ps -A -o pid=,ppid=,time=,args=`. time is [[dd-]hh:]mm:ss with optional fractions. */
export function parsePs(out: string): Proc[] {
  const procs: Proc[] = [];
  for (const line of out.split("\n")) {
    const m = /^\s*(\d+)\s+(\d+)\s+(\S+)\s+(.*)$/.exec(line);
    if (!m) continue;
    const [days, clock] = m[3].includes("-") ? m[3].split("-") : ["0", m[3]];
    const cpu = clock.split(":").reduce((sum, part) => sum * 60 + Number(part), 0) + Number(days) * 86_400;
    const cmd = m[4].trim();
    procs.push({
      pid: Number(m[1]),
      ppid: Number(m[2]),
      name: path.basename(cmd.split(" ")[0]),
      cmd: cmd.slice(0, 300),
      cpu,
    });
  }
  return procs;
}

const CIM_SCRIPT =
  "Get-CimInstance Win32_Process | Select-Object ProcessId,ParentProcessId,KernelModeTime,UserModeTime,Name," +
  "@{n='Cmd';e={ if ($_.CommandLine) { $_.CommandLine.Substring(0, [Math]::Min(300, $_.CommandLine.Length)) } }} | ConvertTo-Json -Compress";

/** Every process on the machine with its CPU time. One call covers all sessions. */
export async function listProcesses(): Promise<Proc[]> {
  const win = process.platform === "win32";
  const cmd = win
    ? ["powershell.exe", "-NoProfile", "-NonInteractive", "-Command", CIM_SCRIPT]
    : ["ps", "-A", "-o", "pid=,ppid=,time=,args="];
  const child = Bun.spawn(cmd, {
    stdin: "ignore",
    stderr: "ignore",
    timeout: 20_000,
    maxBuffer: 32 * 1024 * 1024,
    windowsHide: true,
  });
  const [out] = await Promise.all([new Response(child.stdout).text(), child.exited]);
  if (child.exitCode !== 0) throw new Error(`${cmd[0]} ended with ${child.signalCode ?? child.exitCode}`);
  return win ? parseCim(out) : parsePs(out);
}
